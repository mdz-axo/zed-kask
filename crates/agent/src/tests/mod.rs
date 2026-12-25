use super::*;
use acp_thread::{
    AgentConnection, AgentModelGroupName, AgentModelId, AgentModelList, AgentThreadEntry,
    ClientUserMessageId, PermissionOptions, ProcessOutput, ThreadStatus,
};
use agent_client_protocol::schema::MaybeUndefined;
use agent_client_protocol::v2::schema as acp_v2;
use agent_settings::{AgentProfileId, AgentSettings, AutoCompactThreshold, COMPACTION_PROMPT};
use anyhow::Result;
use client::{Client, RefreshLlmTokenListener, UserStore};
use collections::IndexMap;
use context_server::{ContextServer, ContextServerCommand, ContextServerId};
use feature_flags::FeatureFlagAppExt as _;
use fs::{FakeFs, Fs};
use futures::{
    FutureExt as _, StreamExt,
    channel::{
        mpsc::{self, UnboundedReceiver},
        oneshot,
    },
    future::{Fuse, Shared},
};
use gpui::{
    App, AppContext, AsyncApp, Entity, Task, TestAppContext, UpdateGlobal,
    http_client::FakeHttpClient,
};
use indoc::indoc;
use language_model::{
    CompletionIntent, LanguageModelCompletionError, LanguageModelCompletionEvent, LanguageModelId,
    LanguageModelImageExt, LanguageModelName, LanguageModelProviderId, LanguageModelProviderName,
    LanguageModelRegistry, LanguageModelRequest, LanguageModelRequestMessage,
    LanguageModelToolResult, LanguageModelToolUse, MessageContent, ProviderErrorCategory, Role,
    StopReason, TokenUsage, fake_provider::FakeLanguageModelProvider,
};
use pretty_assertions::assert_eq;
use project::{
    Project, context_server_store::ContextServerStore, project_settings::ProjectSettings,
};
use prompt_store::ProjectContext;
use reqwest_client::ReqwestClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use settings::{LanguageModelProviderSetting, LanguageModelSelection, Settings, SettingsStore};
use std::{
    path::Path,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use util::path;

pub(crate) mod test_tools;
use test_tools::*;

/// Point `kask.models.classifier_model` at a test model. Compaction uses
/// the classifier model, so every test that compacts needs one.
pub(crate) fn set_classifier_model(cx: &mut App, model: &str) {
    SettingsStore::update_global(cx, |store, cx| {
        store
            .set_user_settings(
                &format!(r#"{{"kask": {{"models": {{"classifier_model": "{model}"}}}}}}"#),
                cx,
            )
            .result()
            .expect("classifier model setting should load");
    });
}

/// Returns the fake provider that serves the registry's default model.
pub(crate) fn init_test(cx: &mut TestAppContext) -> Arc<FakeLanguageModelProvider> {
    cx.update(|cx| {
        let settings_store = SettingsStore::test(cx);
        cx.set_global(settings_store);
        set_classifier_model(cx, "fake/fake");
        LanguageModelRegistry::test(cx)
    })
}

pub(crate) fn release_dropped_entities(cx: &mut TestAppContext) {
    cx.update(|_| ());
    cx.run_until_parked();
}

pub(crate) struct FakeTerminalHandle {
    killed: Arc<AtomicBool>,
    stopped_by_user: Arc<AtomicBool>,
    exit_sender: std::cell::RefCell<Option<futures::channel::oneshot::Sender<()>>>,
    wait_for_exit: Shared<Task<acp_v2::TerminalExitStatus>>,
    output: ProcessOutput,
    id: acp_v2::TerminalId,
}

impl FakeTerminalHandle {
    pub(crate) fn new_never_exits(cx: &mut App) -> Self {
        let killed = Arc::new(AtomicBool::new(false));
        let stopped_by_user = Arc::new(AtomicBool::new(false));

        let (exit_sender, exit_receiver) = futures::channel::oneshot::channel();

        let wait_for_exit = cx
            .spawn(async move |_cx| {
                // Wait for the exit signal (sent when kill() is called)
                let _ = exit_receiver.await;
                acp_v2::TerminalExitStatus::new()
            })
            .shared();

        Self {
            killed,
            stopped_by_user,
            exit_sender: std::cell::RefCell::new(Some(exit_sender)),
            wait_for_exit,
            output: ProcessOutput::new("partial output".to_string(), false),
            id: acp_v2::TerminalId::new("fake_terminal".to_string()),
        }
    }

    pub(crate) fn new_with_immediate_exit(cx: &mut App, exit_code: i64) -> Self {
        let killed = Arc::new(AtomicBool::new(false));
        let stopped_by_user = Arc::new(AtomicBool::new(false));
        let (exit_sender, _exit_receiver) = futures::channel::oneshot::channel();

        let wait_for_exit = cx
            .spawn(async move |_cx| acp_v2::TerminalExitStatus::new().exit_code(exit_code))
            .shared();

        Self {
            killed,
            stopped_by_user,
            exit_sender: std::cell::RefCell::new(Some(exit_sender)),
            wait_for_exit,
            output: ProcessOutput::new("command output".to_string(), false),
            id: acp_v2::TerminalId::new("fake_terminal".to_string()),
        }
    }

    pub(crate) fn with_output(mut self, output: ProcessOutput) -> Self {
        self.output = output;
        self
    }

    pub(crate) fn was_killed(&self) -> bool {
        self.killed.load(Ordering::SeqCst)
    }

    pub(crate) fn set_stopped_by_user(&self, stopped: bool) {
        self.stopped_by_user.store(stopped, Ordering::SeqCst);
    }

    pub(crate) fn signal_exit(&self) {
        if let Some(sender) = self.exit_sender.borrow_mut().take() {
            let _ = sender.send(());
        }
    }
}

impl crate::TerminalHandle for FakeTerminalHandle {
    fn id(&self, _cx: &AsyncApp) -> Result<acp_v2::TerminalId> {
        Ok(self.id.clone())
    }

    fn current_output(&self, _cx: &AsyncApp) -> Result<ProcessOutput> {
        Ok(self.output.clone())
    }

    fn wait_for_exit(&self, _cx: &AsyncApp) -> Result<Shared<Task<acp_v2::TerminalExitStatus>>> {
        Ok(self.wait_for_exit.clone())
    }

    fn kill(&self, _cx: &AsyncApp) -> Result<()> {
        self.killed.store(true, Ordering::SeqCst);
        self.signal_exit();
        Ok(())
    }

    fn was_stopped_by_user(&self, _cx: &AsyncApp) -> Result<bool> {
        Ok(self.stopped_by_user.load(Ordering::SeqCst))
    }
}

struct FakeSubagentHandle {
    session_id: acp_v2::SessionId,
    send_task: Shared<Task<String>>,
    sent_messages: Rc<std::cell::RefCell<Vec<String>>>,
}

impl SubagentHandle for FakeSubagentHandle {
    fn id(&self) -> acp_v2::SessionId {
        self.session_id.clone()
    }

    fn num_entries(&self, _cx: &App) -> usize {
        0
    }

    fn send(&self, message: String, cx: &AsyncApp) -> Task<Result<String>> {
        self.sent_messages.borrow_mut().push(message);
        let task = self.send_task.clone();
        cx.background_spawn(async move { Ok(task.await) })
    }
}

#[derive(Default)]
pub(crate) struct FakeThreadEnvironment {
    terminal_handle: Option<Rc<FakeTerminalHandle>>,
    subagent_handle: Option<Rc<FakeSubagentHandle>>,
    terminal_creations: Arc<AtomicUsize>,
    terminal_output_limits: std::cell::RefCell<Vec<Option<u64>>>,
    subagent_models: std::cell::RefCell<Vec<Option<AgentModelId>>>,
    approved_delegations: std::cell::RefCell<Vec<hkask_kata_kanban::ApprovedDelegation>>,
    resumed_delegations: std::cell::RefCell<Vec<hkask_kata_kanban::ApprovedDelegation>>,
    delegation_runtimes: std::cell::RefCell<Vec<crate::delegation_boundary::DelegationRuntime>>,
    cancelled_subagents: std::cell::RefCell<Vec<acp_v2::SessionId>>,
    subagent_running: std::cell::Cell<bool>,
}

impl FakeThreadEnvironment {
    pub(crate) fn with_terminal(self, terminal_handle: FakeTerminalHandle) -> Self {
        Self {
            terminal_handle: Some(terminal_handle.into()),
            ..self
        }
    }

    fn with_subagent(self, subagent_handle: FakeSubagentHandle) -> Self {
        Self {
            subagent_handle: Some(subagent_handle.into()),
            ..self
        }
    }

    fn sent_messages(subagent_handle: &FakeSubagentHandle) -> Vec<String> {
        subagent_handle.sent_messages.borrow().clone()
    }

    pub(crate) fn terminal_creation_count(&self) -> usize {
        self.terminal_creations.load(Ordering::SeqCst)
    }

    pub(crate) fn terminal_output_limits(&self) -> Vec<Option<u64>> {
        self.terminal_output_limits.borrow().clone()
    }

    fn subagent_models(&self) -> Vec<Option<AgentModelId>> {
        self.subagent_models.borrow().clone()
    }

    fn approved_delegations(&self) -> Vec<hkask_kata_kanban::ApprovedDelegation> {
        self.approved_delegations.borrow().clone()
    }

    fn resumed_delegations(&self) -> Vec<hkask_kata_kanban::ApprovedDelegation> {
        self.resumed_delegations.borrow().clone()
    }

    fn delegation_runtimes(&self) -> Vec<crate::delegation_boundary::DelegationRuntime> {
        self.delegation_runtimes.borrow().clone()
    }

    fn cancelled_subagents(&self) -> Vec<acp_v2::SessionId> {
        self.cancelled_subagents.borrow().clone()
    }
}

impl crate::ThreadEnvironment for FakeThreadEnvironment {
    fn create_terminal(
        &self,
        _command: String,
        _extra_env: Vec<(String, String)>,
        _cwd: Option<std::path::PathBuf>,
        output_byte_limit: Option<u64>,
        _sandbox_wrap: Option<acp_thread::SandboxWrap>,
        _cx: &mut AsyncApp,
    ) -> Task<Result<Rc<dyn crate::TerminalHandle>>> {
        self.terminal_creations.fetch_add(1, Ordering::SeqCst);
        self.terminal_output_limits
            .borrow_mut()
            .push(output_byte_limit);
        let handle = self
            .terminal_handle
            .clone()
            .expect("Terminal handle not available on FakeThreadEnvironment");
        Task::ready(Ok(handle as Rc<dyn crate::TerminalHandle>))
    }

    fn create_subagent(
        &self,
        _label: String,
        model: Option<AgentModelId>,
        _prompt_variant: crate::harness_profile::PromptVariant,
        _isolate_memory: bool,
        _cx: &mut App,
    ) -> Result<Rc<dyn SubagentHandle>> {
        self.subagent_models.borrow_mut().push(model);
        Ok(self
            .subagent_handle
            .clone()
            .expect("Subagent handle not available on FakeThreadEnvironment")
            as Rc<dyn SubagentHandle>)
    }

    fn create_subagent_with_delegation(
        &self,
        label: String,
        model: Option<AgentModelId>,
        prompt_variant: crate::harness_profile::PromptVariant,
        isolate_memory: bool,
        delegation: Option<hkask_kata_kanban::ApprovedDelegation>,
        runtime: Option<crate::delegation_boundary::DelegationRuntime>,
        cx: &mut App,
    ) -> Result<Rc<dyn SubagentHandle>> {
        if let Some(delegation) = delegation {
            self.approved_delegations.borrow_mut().push(delegation);
        }
        if let Some(runtime) = runtime {
            self.delegation_runtimes.borrow_mut().push(runtime);
        }
        self.create_subagent(label, model, prompt_variant, isolate_memory, cx)
    }

    fn resume_subagent(
        &self,
        _session_id: acp_v2::SessionId,
        _cx: &mut AsyncApp,
    ) -> Task<Result<Rc<dyn SubagentHandle>>> {
        Task::ready(Ok(self
            .subagent_handle
            .clone()
            .expect("Subagent handle not available on FakeThreadEnvironment")
            as Rc<dyn SubagentHandle>))
    }

    fn is_subagent_idle(
        &self,
        _session_id: acp_v2::SessionId,
        _cx: &mut AsyncApp,
    ) -> Task<Result<bool>> {
        Task::ready(Ok(!self.subagent_running.get()))
    }

    fn load_subagent_delegation(
        &self,
        _session_id: acp_v2::SessionId,
        _cx: &mut AsyncApp,
    ) -> Task<Result<Option<hkask_kata_kanban::ApprovedDelegation>>> {
        Task::ready(Ok(self.approved_delegations.borrow().first().cloned()))
    }

    fn resume_subagent_with_delegation(
        &self,
        _session_id: acp_v2::SessionId,
        delegation: hkask_kata_kanban::ApprovedDelegation,
        runtime: crate::delegation_boundary::DelegationRuntime,
        _cx: &mut AsyncApp,
    ) -> Task<Result<Rc<dyn SubagentHandle>>> {
        self.resumed_delegations.borrow_mut().push(delegation);
        self.delegation_runtimes.borrow_mut().push(runtime);
        Task::ready(Ok(self
            .subagent_handle
            .clone()
            .expect("Subagent handle not available on FakeThreadEnvironment")
            as Rc<dyn SubagentHandle>))
    }

    fn cancel_subagent(
        &self,
        session_id: acp_v2::SessionId,
        _cx: &mut AsyncApp,
    ) -> Task<Result<()>> {
        self.cancelled_subagents.borrow_mut().push(session_id);
        Task::ready(Ok(()))
    }
}

/// Environment that creates multiple independent terminal handles for testing concurrent terminals.
struct MultiTerminalEnvironment {
    handles: std::cell::RefCell<Vec<Rc<FakeTerminalHandle>>>,
}

impl MultiTerminalEnvironment {
    fn new() -> Self {
        Self {
            handles: std::cell::RefCell::new(Vec::new()),
        }
    }

    fn handles(&self) -> Vec<Rc<FakeTerminalHandle>> {
        self.handles.borrow().clone()
    }
}

impl crate::ThreadEnvironment for MultiTerminalEnvironment {
    fn create_terminal(
        &self,
        _command: String,
        _extra_env: Vec<(String, String)>,
        _cwd: Option<std::path::PathBuf>,
        _output_byte_limit: Option<u64>,
        _sandbox_wrap: Option<acp_thread::SandboxWrap>,
        cx: &mut AsyncApp,
    ) -> Task<Result<Rc<dyn crate::TerminalHandle>>> {
        let handle = Rc::new(cx.update(|cx| FakeTerminalHandle::new_never_exits(cx)));
        self.handles.borrow_mut().push(handle.clone());
        Task::ready(Ok(handle as Rc<dyn crate::TerminalHandle>))
    }

    fn create_subagent(
        &self,
        _label: String,
        _model: Option<AgentModelId>,
        _prompt_variant: crate::harness_profile::PromptVariant,
        _isolate_memory: bool,
        _cx: &mut App,
    ) -> Result<Rc<dyn SubagentHandle>> {
        unimplemented!()
    }
}

fn always_allow_tools(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.default = settings::ToolPermissionMode::Allow;
        agent_settings::AgentSettings::override_global(settings, cx);
    });
}

// zed-kask: D8 — shared with thread.rs's test module (the rescue and
// threshold pins): one helper for auto-compact settings overrides.
pub(crate) fn set_auto_compact_settings(
    cx: &mut App,
    auto_compact: agent_settings::AutoCompactSettings,
) {
    let mut settings = AgentSettings::get_global(cx).clone();
    settings.auto_compact = auto_compact;
    AgentSettings::override_global(settings, cx);
}

/// zed-kask: D100 — register a fake provider under Zed's Ollama provider id
/// and return it. A privacy-marked thread runs only models from the fixed
/// local set (`settings::PRIVATE_THREAD_LOCAL_PROVIDERS`), and no setting
/// widens it, so a test whose marked thread must actually run a turn
/// serves it from this provider. Shared with thread.rs's test module.
pub(crate) fn register_local_fake_provider(
    cx: &mut TestAppContext,
) -> Arc<FakeLanguageModelProvider> {
    let provider = Arc::new(FakeLanguageModelProvider::new(
        LanguageModelProviderId::from("ollama".to_string()),
        LanguageModelProviderName::from("Ollama".to_string()),
    ));
    cx.update(|cx| {
        LanguageModelRegistry::global(cx).update(cx, |registry, cx| {
            registry.register_provider(provider.clone(), cx);
        });
    });
    provider
}

/// Turns terminal sandboxing off so the non-sandboxed `TerminalTool` is the
/// variant exposed to the model as `terminal`. Tests that register
/// `TerminalTool` directly need this because the sandboxing feature flag is
/// enabled for all, in which case `Thread::enabled_tools` would otherwise
/// expose `SandboxedTerminalTool` under that name instead.
fn disable_sandboxing(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.sandbox_permissions.allow_unsandboxed = true;
        agent_settings::AgentSettings::override_global(settings, cx);
    });
}

#[gpui::test]
async fn test_echo(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let events = thread
        .update(cx, |thread, cx| {
            thread.send(
                ClientUserMessageId::new(),
                ["Testing: Reply with 'Hello'"],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(&model, "Hello");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);

    let events = events.collect().await;
    thread.update(cx, |thread, _cx| {
        assert_eq!(
            thread.last_received_or_pending_message().unwrap().role(),
            Role::Assistant
        );
        assert_eq!(
            thread
                .last_received_or_pending_message()
                .unwrap()
                .to_markdown(),
            "Hello\n"
        )
    });
    assert_eq!(stop_events(events), vec![acp_v2::StopReason::EndTurn]);
}

#[gpui::test]
async fn test_terminal_tool_timeout_kills_handle(cx: &mut TestAppContext) {
    init_test(cx);
    always_allow_tools(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;

    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));
    let handle = environment.terminal_handle.clone().unwrap();

    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(crate::TerminalTool::new(project, environment));
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();

    let task = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(crate::TerminalToolInput {
                command: "sleep 1000".to_string(),
                cd: ".".to_string(),
                timeout_ms: Some(5),
                ..Default::default()
            }),
            event_stream,
            cx,
        )
    });

    let update = rx.expect_update_fields().await;
    assert!(
        update.content.value().iter().any(|blocks| {
            blocks
                .iter()
                .any(|c| matches!(c, acp_v2::ToolCallContent::Terminal(_)))
        }),
        "expected tool call update to include terminal content"
    );

    let mut task_future: Pin<Box<Fuse<Task<Result<String, String>>>>> = Box::pin(task.fuse());

    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        if let Some(result) = task_future.as_mut().now_or_never() {
            let result = result.expect("terminal tool task should complete");

            assert!(
                handle.was_killed(),
                "expected terminal handle to be killed on timeout"
            );
            assert!(
                result.contains("partial output"),
                "expected result to include terminal output, got: {result}"
            );
            return;
        }

        if std::time::Instant::now() >= deadline {
            panic!("timed out waiting for terminal tool task to complete");
        }

        cx.run_until_parked();
        cx.background_executor.timer(Duration::from_millis(1)).await;
    }
}

#[gpui::test]
#[ignore]
async fn test_terminal_tool_without_timeout_does_not_kill_handle(cx: &mut TestAppContext) {
    init_test(cx);
    always_allow_tools(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;

    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));
    let handle = environment.terminal_handle.clone().unwrap();

    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(crate::TerminalTool::new(project, environment));
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();

    let _task = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(crate::TerminalToolInput {
                command: "sleep 1000".to_string(),
                cd: ".".to_string(),
                timeout_ms: None,
                ..Default::default()
            }),
            event_stream,
            cx,
        )
    });

    let update = rx.expect_update_fields().await;
    assert!(
        update.content.value().iter().any(|blocks| {
            blocks
                .iter()
                .any(|c| matches!(c, acp_v2::ToolCallContent::Terminal(_)))
        }),
        "expected tool call update to include terminal content"
    );

    cx.background_executor
        .timer(Duration::from_millis(25))
        .await;

    assert!(
        !handle.was_killed(),
        "did not expect terminal handle to be killed without a timeout"
    );
}

#[gpui::test]
async fn test_thinking(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let events = thread
        .update(cx, |thread, cx| {
            thread.send(
                ClientUserMessageId::new(),
                [indoc! {"
                    Testing:

                    Generate a thinking step where you just think the word 'Think',
                    and have your final answer be 'Hello'
                "}],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Thinking {
            text: "Think".to_string(),
            signature: None,
        },
    );
    fake.send_last_text(&model, "Hello");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);

    let events = events.collect().await;
    thread.update(cx, |thread, _cx| {
        assert_eq!(
            thread.last_received_or_pending_message().unwrap().role(),
            Role::Assistant
        );
        assert_eq!(
            thread
                .last_received_or_pending_message()
                .unwrap()
                .to_markdown(),
            indoc! {"
                <think>Think</think>
                Hello
            "}
        )
    });
    assert_eq!(stop_events(events), vec![acp_v2::StopReason::EndTurn]);
}

#[gpui::test]
async fn test_thinking_allowed_when_model_cannot_disable_thinking(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;
    fake.update_model("fake", |model| model.supports_thinking = true);

    // With thinking toggled off, a model that can disable thinking honors
    // the toggle...
    thread.update(cx, |thread, cx| {
        thread.refresh_model(&model.provider_id, cx);
        thread.set_thinking_enabled(false, cx);
        let request = thread
            .build_completion_request(CompletionIntent::UserPrompt, cx)
            .unwrap();
        assert!(!request.thinking_allowed);
    });

    // ...but a model that always thinks ignores the stale toggle state.
    // zed-kask: upstream's generic mandatory-reasoning guard (the D37 class,
    // now in the request builder) keeps thinking allowed for models that
    // cannot disable it; the D42 explicit-disable passthrough lives in the
    // wire mappers and applies to models that can honor a disable.
    fake.update_model("fake", |model| model.supports_disabling_thinking = false);
    thread.update(cx, |thread, cx| {
        thread.refresh_model(&model.provider_id, cx);
        let request = thread
            .build_completion_request(CompletionIntent::UserPrompt, cx)
            .unwrap();
        assert!(request.thinking_allowed);
    });

    // A model-level capability can be overridden by the selected effort.
    fake.update_model("fake", |model| {
        model.supported_effort_levels = [
            language_model::LanguageModelEffortLevel {
                name: "High".into(),
                value: "high".into(),
                is_default: true,
                supports_disabling_thinking: Some(true),
            },
            language_model::LanguageModelEffortLevel {
                name: "Max".into(),
                value: "max".into(),
                is_default: false,
                supports_disabling_thinking: None,
            },
        ]
        .into();
    });
    thread.update(cx, |thread, cx| {
        thread.refresh_model(&model.provider_id, cx);
        thread.set_thinking_effort(Some("high".to_string()), cx);
        let request = thread
            .build_completion_request(CompletionIntent::UserPrompt, cx)
            .unwrap();
        assert!(!request.thinking_allowed);

        thread.set_thinking_effort(Some("max".to_string()), cx);
        let request = thread
            .build_completion_request(CompletionIntent::UserPrompt, cx)
            .unwrap();
        assert!(request.thinking_allowed);
    });
}

#[gpui::test]
async fn test_system_prompt(cx: &mut TestAppContext) {
    let ThreadTest { fake, thread, .. } = setup(cx, TestModel::Fake).await;

    let shell = thread.read_with(cx, |thread, cx| {
        crate::sandboxing::terminal_shell_name(thread.project().read(cx), cx)
    });
    thread.update(cx, |thread, _| thread.add_tool(EchoTool));
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["abc"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let mut pending_completions = fake.pending_completions();
    assert_eq!(
        pending_completions.len(),
        1,
        "unexpected pending completions: {:?}",
        pending_completions
    );

    let pending_completion = pending_completions.pop().unwrap();
    assert_eq!(pending_completion.messages[0].role, Role::System);

    let system_message = &pending_completion.messages[0];
    let MessageContent::Text(system_prompt) = &system_message.content[0] else {
        panic!("Expected text content");
    };
    assert!(
        system_prompt.contains(&format!("Default Shell: {shell}")),
        "unexpected system message: {:?}",
        system_message
    );
    assert!(
        system_prompt.contains("## Fixing Diagnostics"),
        "unexpected system message: {:?}",
        system_message
    );
}

#[gpui::test]
async fn test_system_prompt_without_tools(cx: &mut TestAppContext) {
    let ThreadTest { fake, thread, .. } = setup(cx, TestModel::Fake).await;

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["abc"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let mut pending_completions = fake.pending_completions();
    assert_eq!(
        pending_completions.len(),
        1,
        "unexpected pending completions: {:?}",
        pending_completions
    );

    let pending_completion = pending_completions.pop().unwrap();
    assert_eq!(pending_completion.messages[0].role, Role::System);

    let system_message = &pending_completion.messages[0];
    let MessageContent::Text(system_prompt) = &system_message.content[0] else {
        panic!("Expected text content");
    };
    assert!(
        !system_prompt.contains("## Tool Use"),
        "unexpected system message: {:?}",
        system_message
    );
    assert!(
        !system_prompt.contains("## Fixing Diagnostics"),
        "unexpected system message: {:?}",
        system_message
    );
}

#[gpui::test]
async fn test_prompt_caching(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    // Send initial user message and verify it's cached
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Message 1"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    assert_eq!(
        completion.messages[1..],
        vec![LanguageModelRequestMessage {
            role: Role::User,
            content: vec!["Message 1".into()],
            cache: true,
            reasoning_details: None,
        }]
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Text("Response to Message 1".into()),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Send another user message and verify only the latest is cached
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Message 2"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    assert_eq!(
        completion.messages[1..],
        vec![
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec!["Message 1".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec!["Response to Message 1".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec!["Message 2".into()],
                cache: true,
                reasoning_details: None,
            }
        ]
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Text("Response to Message 2".into()),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Simulate a tool call and verify that the latest tool result is cached
    thread.update(cx, |thread, _| thread.add_tool(EchoTool));
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Use the echo tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let tool_use = LanguageModelToolUse {
        id: "tool_1".into(),
        name: EchoTool::NAME.into(),
        raw_input: json!({"text": "test"}).to_string(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "test"})),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(tool_use.clone()),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    let tool_result = LanguageModelToolResult {
        tool_use_id: "tool_1".into(),
        tool_name: EchoTool::NAME.into(),
        is_error: false,
        content: vec!["test".into()],
        output: Some("test".into()),
    };
    assert_eq!(
        completion.messages[1..],
        vec![
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec!["Message 1".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec!["Response to Message 1".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec!["Message 2".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec!["Response to Message 2".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec!["Use the echo tool".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec![MessageContent::ToolUse(tool_use)],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec![MessageContent::ToolResult(tool_result)],
                cache: true,
                reasoning_details: None,
            }
        ]
    );
}

#[gpui::test]
#[cfg_attr(not(feature = "e2e"), ignore)]
async fn test_basic_tool_calls(cx: &mut TestAppContext) {
    let ThreadTest { thread, .. } = setup(cx, TestModel::Sonnet4).await;

    // Test a tool call that's likely to complete *before* streaming stops.
    let events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(EchoTool);
            thread.send(
                ClientUserMessageId::new(),
                ["Now test the echo tool with 'Hello'. Does it work? Say 'Yes' or 'No'."],
                cx,
            )
        })
        .unwrap()
        .collect()
        .await;
    assert_eq!(stop_events(events), vec![acp_v2::StopReason::EndTurn]);

    // Test a tool calls that's likely to complete *after* streaming stops.
    let events = thread
        .update(cx, |thread, cx| {
            thread.remove_tool(&EchoTool::NAME);
            thread.add_tool(DelayTool);
            thread.send(
                ClientUserMessageId::new(),
                [
                    "Now call the delay tool with 200ms.",
                    "When the timer goes off, then you echo the output of the tool.",
                ],
                cx,
            )
        })
        .unwrap()
        .collect()
        .await;
    assert_eq!(stop_events(events), vec![acp_v2::StopReason::EndTurn]);
    thread.update(cx, |thread, _cx| {
        assert!(
            thread
                .last_received_or_pending_message()
                .unwrap()
                .as_agent_message()
                .unwrap()
                .content
                .iter()
                .any(|content| {
                    if let AgentMessageContent::Text(text) = content {
                        text.contains("Ding")
                    } else {
                        false
                    }
                }),
            "{}",
            thread.to_markdown()
        );
    });
}

#[gpui::test]
#[cfg_attr(not(feature = "e2e"), ignore)]
async fn test_streaming_tool_calls(cx: &mut TestAppContext) {
    let ThreadTest { thread, .. } = setup(cx, TestModel::Sonnet4).await;

    // Test a tool call that's likely to complete *before* streaming stops.
    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(WordListTool);
            thread.send(ClientUserMessageId::new(), ["Test the word_list tool."], cx)
        })
        .unwrap();

    let mut saw_partial_tool_use = false;
    while let Some(event) = events.next().await {
        if let Ok(ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(tool_call))) = event
            && tool_call.status == MaybeUndefined::Value(acp_v2::ToolCallStatus::Pending)
        {
            thread.update(cx, |thread, _cx| {
                // Look for a tool use in the thread's last message
                let message = thread.last_received_or_pending_message().unwrap();
                let agent_message = message.as_agent_message().unwrap();
                let last_content = agent_message.content.last().unwrap();
                if let AgentMessageContent::ToolUse(last_tool_use) = last_content {
                    assert_eq!(last_tool_use.name.as_ref(), "word_list");
                    if !last_tool_use.is_input_complete
                        && last_tool_use
                            .input
                            .as_json()
                            .and_then(|input| input.get("g"))
                            .is_none()
                    {
                        saw_partial_tool_use = true;
                    }
                } else {
                    panic!("last content should be a tool use");
                }
            });
        }
    }

    assert!(
        saw_partial_tool_use,
        "should see at least one partially streamed tool use in the history"
    );
}

#[gpui::test]
async fn test_tool_authorization(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(ToolRequiringPermission);
            thread.send(ClientUserMessageId::new(), ["abc"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_id_1".into(),
            name: ToolRequiringPermission::NAME.into(),
            raw_input: "{}".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_id_2".into(),
            name: ToolRequiringPermission::NAME.into(),
            raw_input: "{}".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_id_interrupted".into(),
            name: ToolRequiringPermission::NAME.into(),
            raw_input: "{}".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    let tool_call_auth_1 = next_tool_call_authorization(&mut events).await;
    let tool_call_auth_2 = next_tool_call_authorization(&mut events).await;
    let interrupted_tool_call_auth = next_tool_call_authorization(&mut events).await;

    // Approve the first - send "allow" option_id (UI transforms "once" to "allow")
    tool_call_auth_1
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("allow"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ))
        .unwrap();
    cx.run_until_parked();

    // Reject the second - send "deny" option_id directly since Deny is now a button
    tool_call_auth_2
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("deny"),
            acp_v2::PermissionOptionKind::RejectOnce,
        ))
        .unwrap();
    interrupted_tool_call_auth
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new(FOLLOW_UP_PERMISSION_DENIED_OPTION_ID),
            acp_v2::PermissionOptionKind::RejectOnce,
        ))
        .unwrap();
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    let message = completion.messages.last().unwrap();
    assert_eq!(
        message.content,
        vec![
            language_model::MessageContent::ToolResult(LanguageModelToolResult {
                tool_use_id: "tool_id_1".into(),
                tool_name: ToolRequiringPermission::NAME.into(),
                is_error: false,
                content: vec!["Allowed".into()],
                output: Some("Allowed".into())
            }),
            language_model::MessageContent::ToolResult(LanguageModelToolResult {
                tool_use_id: "tool_id_2".into(),
                tool_name: ToolRequiringPermission::NAME.into(),
                is_error: true,
                content: vec!["Permission to run tool denied by user".into()],
                output: Some("Permission to run tool denied by user".into())
            }),
            language_model::MessageContent::ToolResult(LanguageModelToolResult {
                tool_use_id: "tool_id_interrupted".into(),
                tool_name: ToolRequiringPermission::NAME.into(),
                is_error: true,
                content: vec!["Permission denied: user sent a follow-up message instead of approving the tool call.".into()],
                output: Some("Permission denied: user sent a follow-up message instead of approving the tool call.".into())
            })
        ]
    );

    // Simulate yet another tool call.
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_id_3".into(),
            name: ToolRequiringPermission::NAME.into(),
            raw_input: "{}".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    // Respond by always allowing tools - send transformed option_id
    // (UI transforms "always:tool_requiring_permission" to "always_allow:tool_requiring_permission")
    let tool_call_auth_3 = next_tool_call_authorization(&mut events).await;
    tool_call_auth_3
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("always_allow:tool_requiring_permission"),
            acp_v2::PermissionOptionKind::AllowAlways,
        ))
        .unwrap();
    cx.run_until_parked();
    let completion = fake.pending_completions().pop().unwrap();
    let message = completion.messages.last().unwrap();
    assert_eq!(
        message.content,
        vec![language_model::MessageContent::ToolResult(
            LanguageModelToolResult {
                tool_use_id: "tool_id_3".into(),
                tool_name: ToolRequiringPermission::NAME.into(),
                is_error: false,
                content: vec!["Allowed".into()],
                output: Some("Allowed".into())
            }
        )]
    );

    // Simulate a final tool call, ensuring we don't trigger authorization.
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_id_4".into(),
            name: ToolRequiringPermission::NAME.into(),
            raw_input: "{}".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();
    let completion = fake.pending_completions().pop().unwrap();
    let message = completion.messages.last().unwrap();
    assert_eq!(
        message.content,
        vec![language_model::MessageContent::ToolResult(
            LanguageModelToolResult {
                tool_use_id: "tool_id_4".into(),
                tool_name: ToolRequiringPermission::NAME.into(),
                is_error: false,
                content: vec!["Allowed".into()],
                output: Some("Allowed".into())
            }
        )]
    );
}

#[gpui::test]
async fn test_tool_hallucination(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["abc"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_id_1".into(),
            name: "nonexistent_tool".into(),
            raw_input: "{}".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    let tool_call = expect_tool_call(&mut events).await;
    assert_eq!(
        tool_call.title,
        MaybeUndefined::Value("nonexistent_tool".into())
    );
    assert_eq!(
        tool_call.status,
        MaybeUndefined::Value(acp_v2::ToolCallStatus::Pending)
    );
    let update = expect_tool_call_update_fields(&mut events).await;
    assert_eq!(
        update.status,
        MaybeUndefined::Value(acp_v2::ToolCallStatus::Failed)
    );
}

/// Regression test: some providers (confirmed on Bedrock Mantle/GPT-5.x)
/// reset their raw `tool_use` id counter every request/response cycle, so
/// the same id (e.g. `call_1`) can recur within one turn. Used verbatim as
/// the ACP id, this let a later tool call overwrite an earlier, unrelated
/// one in `AcpThread::upsert_tool_call`.
#[gpui::test]
async fn test_tool_call_id_scoped_per_completion_request(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(EchoTool);
    });

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Use the echo tool twice"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "call_1".into(),
            name: EchoTool::NAME.into(),
            raw_input: json!({"text": "first"}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "first"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    let first_tool_call = next_tool_call(&mut events).await;
    cx.run_until_parked();

    // Same turn, second cycle: the id counter has reset, so "call_1" recurs
    // for a different tool call.
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "call_1".into(),
            name: EchoTool::NAME.into(),
            raw_input: json!({"text": "second"}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "second"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    let second_tool_call = next_tool_call(&mut events).await;
    cx.run_until_parked();

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);
    events.collect::<Vec<_>>().await;

    assert_ne!(
        first_tool_call.tool_call_id, second_tool_call.tool_call_id,
        "raw tool_use ids that recur across separate completion requests within the same turn \
         must map to distinct ACP tool call ids, otherwise the second tool call would overwrite \
         the first instead of appearing as a new entry"
    );
}

/// Same bug as `test_tool_call_id_scoped_per_completion_request`, but
/// exercised through persistence and `Thread::replay()` instead of live
/// streaming.
#[gpui::test]
async fn test_replayed_tool_call_ids_scoped_across_messages(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        project_context,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(EchoTool);
    });

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Use the echo tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "call_1".into(),
            name: EchoTool::NAME.into(),
            raw_input: json!({"text": "first"}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "first"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();
    fake.send_last_text(&model, "Done with first");
    fake.end_last(&model);
    cx.run_until_parked();

    // Different turn: the id counter has reset, so "call_1" recurs in a
    // different `AgentMessage`.
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Use the echo tool again"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "call_1".into(),
            name: EchoTool::NAME.into(),
            raw_input: json!({"text": "second"}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "second"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();
    fake.send_last_text(&model, "Done with second");
    fake.end_last(&model);
    cx.run_until_parked();

    let db_thread = thread.read_with(cx, |thread, cx| thread.to_db(cx)).await;

    cx.update(|cx| {
        LanguageModelRegistry::test(cx);
    });
    let restored = cx.update(|cx| {
        let thread = thread.read(cx);
        let project = thread.project.clone();
        let context_server_registry = thread.context_server_registry.clone();
        let templates = thread.templates.clone();
        cx.new(|cx| {
            Thread::from_db(
                acp_v2::SessionId::new("restored"),
                db_thread,
                project,
                project_context.clone(),
                context_server_registry,
                templates,
                cx,
            )
        })
    });
    restored.update(cx, |thread, _cx| {
        thread.add_tool(EchoTool);
    });

    let mut replay_events = restored.update(cx, |thread, cx| thread.replay(cx));
    let mut tool_call_ids = Vec::new();
    while let Some(event) = replay_events.next().await {
        if let ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(tool_call)) =
            event.unwrap()
            && tool_call.status == MaybeUndefined::Value(acp_v2::ToolCallStatus::Pending)
        {
            tool_call_ids.push(tool_call.tool_call_id);
        }
    }

    assert_eq!(
        tool_call_ids.len(),
        2,
        "expected one replayed tool call per message"
    );
    assert_ne!(
        tool_call_ids[0], tool_call_ids[1],
        "raw tool_use ids that recur across separate AgentMessages must map to distinct ACP \
         tool call ids when replayed from a persisted thread, otherwise the second tool call \
         would overwrite the first instead of appearing as a new entry"
    );
}

async fn expect_tool_call(
    events: &mut UnboundedReceiver<Result<ThreadEvent>>,
) -> acp_v2::ToolCallUpdate {
    loop {
        let event = events
            .next()
            .await
            .expect("no tool call authorization event received")
            .unwrap();
        match event {
            ThreadEvent::AgentProvenance(_) => continue,
            ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(tool_call)) => {
                return tool_call;
            }
            event => {
                panic!("Unexpected event {event:?}");
            }
        }
    }
}

/// Like [`expect_tool_call`], but skips other events until a pending tool update
/// appears -- useful across multiple request/response cycles in one turn.
async fn next_tool_call(
    events: &mut UnboundedReceiver<Result<ThreadEvent>>,
) -> acp_v2::ToolCallUpdate {
    loop {
        let event = events
            .next()
            .await
            .expect("no tool call event received")
            .unwrap();
        if let ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(tool_call)) = event
            && tool_call.status == MaybeUndefined::Value(acp_v2::ToolCallStatus::Pending)
        {
            return tool_call;
        }
    }
}

async fn expect_tool_call_update_fields(
    events: &mut UnboundedReceiver<Result<ThreadEvent>>,
) -> acp_v2::ToolCallUpdate {
    let event = events
        .next()
        .await
        .expect("no tool call authorization event received")
        .unwrap();
    match event {
        ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(update)) => update,
        event => {
            panic!("Unexpected event {event:?}");
        }
    }
}

async fn next_tool_call_authorization(
    events: &mut UnboundedReceiver<Result<ThreadEvent>>,
) -> ToolCallAuthorization {
    loop {
        let event = events
            .next()
            .await
            .expect("no tool call authorization event received")
            .unwrap();
        if let ThreadEvent::ToolCallAuthorization(tool_call_authorization) = event {
            let permission_kinds = tool_call_authorization
                .options
                .first_option_of_kind(acp_v2::PermissionOptionKind::AllowAlways)
                .map(|option| option.kind.clone());
            let allow_once = tool_call_authorization
                .options
                .first_option_of_kind(acp_v2::PermissionOptionKind::AllowOnce)
                .map(|option| option.kind.clone());

            assert_eq!(
                permission_kinds,
                Some(acp_v2::PermissionOptionKind::AllowAlways)
            );
            assert_eq!(allow_once, Some(acp_v2::PermissionOptionKind::AllowOnce));
            return tool_call_authorization;
        }
    }
}

#[test]
fn test_permission_options_terminal_with_pattern() {
    let permission_options = ToolPermissionContext::new(
        TerminalTool::NAME,
        vec!["cargo build --release".to_string()],
    )
    .build_permission_options();

    let PermissionOptions::Dropdown(choices) = permission_options else {
        panic!("Expected dropdown permission options");
    };

    assert_eq!(choices.len(), 3);
    let labels: Vec<&str> = choices
        .iter()
        .map(|choice| choice.allow.name.as_ref())
        .collect();
    assert!(labels.contains(&"Always for terminal"));
    assert!(labels.contains(&"Always for `cargo build` commands"));
    assert!(labels.contains(&"Only this time"));
}

#[test]
fn test_permission_options_terminal_command_with_flag_second_token() {
    let permission_options =
        ToolPermissionContext::new(TerminalTool::NAME, vec!["ls -la".to_string()])
            .build_permission_options();

    let PermissionOptions::Dropdown(choices) = permission_options else {
        panic!("Expected dropdown permission options");
    };

    assert_eq!(choices.len(), 3);
    let labels: Vec<&str> = choices
        .iter()
        .map(|choice| choice.allow.name.as_ref())
        .collect();
    assert!(labels.contains(&"Always for terminal"));
    assert!(labels.contains(&"Always for `ls` commands"));
    assert!(labels.contains(&"Only this time"));
}

#[test]
fn test_permission_options_terminal_single_word_command() {
    let permission_options =
        ToolPermissionContext::new(TerminalTool::NAME, vec!["whoami".to_string()])
            .build_permission_options();

    let PermissionOptions::Dropdown(choices) = permission_options else {
        panic!("Expected dropdown permission options");
    };

    assert_eq!(choices.len(), 3);
    let labels: Vec<&str> = choices
        .iter()
        .map(|choice| choice.allow.name.as_ref())
        .collect();
    assert!(labels.contains(&"Always for terminal"));
    assert!(labels.contains(&"Always for `whoami` commands"));
    assert!(labels.contains(&"Only this time"));
}

#[test]
fn test_permission_options_edit_file_with_path_pattern() {
    let permission_options =
        ToolPermissionContext::new(EditFileTool::NAME, vec!["src/main.rs".to_string()])
            .build_permission_options();

    let PermissionOptions::Dropdown(choices) = permission_options else {
        panic!("Expected dropdown permission options");
    };

    let labels: Vec<&str> = choices
        .iter()
        .map(|choice| choice.allow.name.as_ref())
        .collect();
    assert!(labels.contains(&"Always for edit file"));
    assert!(labels.contains(&"Always for `src/`"));
}

#[test]
fn test_permission_options_fetch_with_domain_pattern() {
    let permission_options =
        ToolPermissionContext::new(FetchTool::NAME, vec!["https://docs.rs/gpui".to_string()])
            .build_permission_options();

    let PermissionOptions::Dropdown(choices) = permission_options else {
        panic!("Expected dropdown permission options");
    };

    let labels: Vec<&str> = choices
        .iter()
        .map(|choice| choice.allow.name.as_ref())
        .collect();
    assert!(labels.contains(&"Always for fetch"));
    assert!(labels.contains(&"Always for `docs.rs`"));
}

#[test]
fn test_permission_options_without_pattern() {
    let permission_options = ToolPermissionContext::new(
        TerminalTool::NAME,
        vec!["./deploy.sh --production".to_string()],
    )
    .build_permission_options();

    let PermissionOptions::Dropdown(choices) = permission_options else {
        panic!("Expected dropdown permission options");
    };

    assert_eq!(choices.len(), 2);
    let labels: Vec<&str> = choices
        .iter()
        .map(|choice| choice.allow.name.as_ref())
        .collect();
    assert!(labels.contains(&"Always for terminal"));
    assert!(labels.contains(&"Only this time"));
    assert!(!labels.iter().any(|label| label.contains("commands")));
}

#[test]
fn test_permission_options_symlink_target_are_flat_once_only() {
    let permission_options =
        ToolPermissionContext::symlink_target(EditFileTool::NAME, vec!["/outside/file.txt".into()])
            .build_permission_options();

    let PermissionOptions::Flat(options) = permission_options else {
        panic!("Expected flat permission options for symlink target authorization");
    };

    assert_eq!(options.len(), 2);
    assert!(options.iter().any(|option| {
        option.option_id.0.as_ref() == "allow"
            && option.kind == acp_v2::PermissionOptionKind::AllowOnce
    }));
    assert!(options.iter().any(|option| {
        option.option_id.0.as_ref() == "deny"
            && option.kind == acp_v2::PermissionOptionKind::RejectOnce
    }));
}

#[test]
fn test_permission_option_ids_for_terminal() {
    let permission_options = ToolPermissionContext::new(
        TerminalTool::NAME,
        vec!["cargo build --release".to_string()],
    )
    .build_permission_options();

    let PermissionOptions::Dropdown(choices) = permission_options else {
        panic!("Expected dropdown permission options");
    };

    // Expect 3 choices: always-tool, always-pattern, once
    assert_eq!(choices.len(), 3);

    // First two choices both use the tool-level option IDs
    assert_eq!(
        choices[0].allow.option_id.0.as_ref(),
        "always_allow:terminal"
    );
    assert_eq!(choices[0].deny.option_id.0.as_ref(), "always_deny:terminal");
    assert!(choices[0].sub_patterns.is_empty());

    assert_eq!(
        choices[1].allow.option_id.0.as_ref(),
        "always_allow:terminal"
    );
    assert_eq!(choices[1].deny.option_id.0.as_ref(), "always_deny:terminal");
    assert_eq!(choices[1].sub_patterns, vec!["^cargo\\s+build(\\s|$)"]);

    // Third choice is the one-time allow/deny
    assert_eq!(choices[2].allow.option_id.0.as_ref(), "allow");
    assert_eq!(choices[2].deny.option_id.0.as_ref(), "deny");
    assert!(choices[2].sub_patterns.is_empty());
}

#[test]
fn test_permission_options_terminal_pipeline_produces_dropdown_with_patterns() {
    let permission_options = ToolPermissionContext::new(
        TerminalTool::NAME,
        vec!["cargo test 2>&1 | tail".to_string()],
    )
    .build_permission_options();

    let PermissionOptions::DropdownWithPatterns {
        choices,
        patterns,
        tool_name,
    } = permission_options
    else {
        panic!("Expected DropdownWithPatterns permission options for pipeline command");
    };

    assert_eq!(tool_name, TerminalTool::NAME);

    // Should have "Always for terminal" and "Only this time" choices
    assert_eq!(choices.len(), 2);
    let labels: Vec<&str> = choices
        .iter()
        .map(|choice| choice.allow.name.as_ref())
        .collect();
    assert!(labels.contains(&"Always for terminal"));
    assert!(labels.contains(&"Only this time"));

    // Should have per-command patterns for "cargo test" and "tail"
    assert_eq!(patterns.len(), 2);
    let pattern_names: Vec<&str> = patterns.iter().map(|cp| cp.display_name.as_str()).collect();
    assert!(pattern_names.contains(&"cargo test"));
    assert!(pattern_names.contains(&"tail"));

    // Verify patterns are valid regex patterns
    let regex_patterns: Vec<&str> = patterns.iter().map(|cp| cp.pattern.as_str()).collect();
    assert!(regex_patterns.contains(&"^cargo\\s+test(\\s|$)"));
    assert!(regex_patterns.contains(&"^tail\\b"));
}

#[test]
fn test_permission_options_terminal_pipeline_with_chaining() {
    let permission_options = ToolPermissionContext::new(
        TerminalTool::NAME,
        vec!["npm install && npm test | tail".to_string()],
    )
    .build_permission_options();

    let PermissionOptions::DropdownWithPatterns { patterns, .. } = permission_options else {
        panic!("Expected DropdownWithPatterns for chained pipeline command");
    };

    // With subcommand-aware patterns, "npm install" and "npm test" are distinct
    assert_eq!(patterns.len(), 3);
    let pattern_names: Vec<&str> = patterns.iter().map(|cp| cp.display_name.as_str()).collect();
    assert!(pattern_names.contains(&"npm install"));
    assert!(pattern_names.contains(&"npm test"));
    assert!(pattern_names.contains(&"tail"));
}

#[gpui::test]
#[cfg_attr(not(feature = "e2e"), ignore)]
async fn test_concurrent_tool_calls(cx: &mut TestAppContext) {
    let ThreadTest { thread, .. } = setup(cx, TestModel::Sonnet4).await;

    // Test concurrent tool calls with different delay times
    let events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(DelayTool);
            thread.send(
                ClientUserMessageId::new(),
                [
                    "Call the delay tool twice in the same message.",
                    "Once with 100ms. Once with 300ms.",
                    "When both timers are complete, describe the outputs.",
                ],
                cx,
            )
        })
        .unwrap()
        .collect()
        .await;

    let stop_reasons = stop_events(events);
    assert_eq!(stop_reasons, vec![acp_v2::StopReason::EndTurn]);

    thread.update(cx, |thread, _cx| {
        let last_message = thread.last_received_or_pending_message().unwrap();
        let agent_message = last_message.as_agent_message().unwrap();
        let text = agent_message
            .content
            .iter()
            .filter_map(|content| {
                if let AgentMessageContent::Text(text) = content {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect::<String>();

        assert!(text.contains("Ding"));
    });
}

#[gpui::test]
async fn test_profiles(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(DelayTool);
        thread.add_tool(EchoTool);
        thread.add_tool(InfiniteTool);
    });

    // Override profiles and wait for settings to be loaded.
    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "profiles": {
                    "test-1": {
                        "name": "Test Profile 1",
                        "tools": {
                            EchoTool::NAME: true,
                            DelayTool::NAME: true,
                        }
                    },
                    "test-2": {
                        "name": "Test Profile 2",
                        "tools": {
                            InfiniteTool::NAME: true,
                        }
                    }
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();

    // Test that test-1 profile (default) has echo and delay tools
    thread
        .update(cx, |thread, cx| {
            thread.set_profile(AgentProfileId("test-1".into()), cx);
            thread.send(ClientUserMessageId::new(), ["test"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let mut pending_completions = fake.pending_completions();
    assert_eq!(pending_completions.len(), 1);
    let completion = pending_completions.pop().unwrap();
    let tool_names: Vec<String> = completion
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert_eq!(tool_names, vec![DelayTool::NAME, EchoTool::NAME]);
    fake.end_last(&model);

    // Switch to test-2 profile, and verify that it has only the infinite tool.
    thread
        .update(cx, |thread, cx| {
            thread.set_profile(AgentProfileId("test-2".into()), cx);
            thread.send(ClientUserMessageId::new(), ["test2"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let mut pending_completions = fake.pending_completions();
    assert_eq!(pending_completions.len(), 1);
    let completion = pending_completions.pop().unwrap();
    let tool_names: Vec<String> = completion
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert_eq!(tool_names, vec![InfiniteTool::NAME]);
}

#[gpui::test]
async fn test_mcp_tools(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        context_server_store,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;

    // Override profiles and wait for settings to be loaded.
    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "tool_permissions": { "default": "allow" },
                "profiles": {
                    "test": {
                        "name": "Test Profile",
                        "enable_all_context_servers": true,
                        "tools": {
                            EchoTool::NAME: true,
                        }
                    },
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });

    let mut mcp_tool_calls = setup_context_server(
        "test_server",
        vec![context_server::types::Tool {
            name: "echo".into(),
            title: None,
            description: None,
            input_schema: EchoTool::input_schema().to_value(),
            output_schema: None,
            annotations: None,
        }],
        &context_server_store,
        cx,
    );

    let events = thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["Hey"], cx)
            .unwrap()
    });
    cx.run_until_parked();

    // Simulate the model calling the MCP tool.
    let completion = fake.pending_completions().pop().unwrap();
    assert_eq!(tool_names_for_completion(&completion), vec!["echo"]);
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_1".into(),
            name: "echo".into(),
            raw_input: json!({"text": "test"}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "test"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    let (tool_call_params, tool_call_response) = mcp_tool_calls.next().await.unwrap();
    assert_eq!(tool_call_params.name, "echo");
    assert_eq!(tool_call_params.arguments, Some(json!({"text": "test"})));
    tool_call_response
        .send(context_server::types::CallToolResponse {
            content: vec![context_server::types::ToolResponseContent::Text {
                text: "test".into(),
            }],
            is_error: None,
            meta: None,
            structured_content: None,
        })
        .unwrap();
    cx.run_until_parked();

    assert_eq!(tool_names_for_completion(&completion), vec!["echo"]);
    fake.send_last_text(&model, "Done!");
    fake.end_last(&model);
    events.collect::<Vec<_>>().await;

    // Send again after adding the echo tool, ensuring the name collision is resolved.
    let events = thread.update(cx, |thread, cx| {
        thread.add_tool(EchoTool);
        thread.send(ClientUserMessageId::new(), ["Go"], cx).unwrap()
    });
    cx.run_until_parked();
    let completion = fake.pending_completions().pop().unwrap();
    assert_eq!(
        tool_names_for_completion(&completion),
        vec!["echo", "test_server_echo"]
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_2".into(),
            name: "test_server_echo".into(),
            raw_input: json!({"text": "mcp"}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "mcp"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_3".into(),
            name: "echo".into(),
            raw_input: json!({"text": "native"}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "native"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    let (tool_call_params, tool_call_response) = mcp_tool_calls.next().await.unwrap();
    assert_eq!(tool_call_params.name, "echo");
    assert_eq!(tool_call_params.arguments, Some(json!({"text": "mcp"})));
    tool_call_response
        .send(context_server::types::CallToolResponse {
            content: vec![context_server::types::ToolResponseContent::Text { text: "mcp".into() }],
            is_error: None,
            meta: None,
            structured_content: None,
        })
        .unwrap();
    cx.run_until_parked();

    // Ensure the tool results were inserted with the correct names.
    let completion = fake.pending_completions().pop().unwrap();
    assert_eq!(
        completion.messages.last().unwrap().content,
        vec![
            MessageContent::ToolResult(LanguageModelToolResult {
                tool_use_id: "tool_3".into(),
                tool_name: "echo".into(),
                is_error: false,
                content: vec!["native".into()],
                output: Some("native".into()),
            },),
            MessageContent::ToolResult(LanguageModelToolResult {
                tool_use_id: "tool_2".into(),
                tool_name: "test_server_echo".into(),
                is_error: false,
                content: vec!["mcp".into()],
                output: Some("mcp".into()),
            },),
        ]
    );
    fake.end_last(&model);
    events.collect::<Vec<_>>().await;
}

#[gpui::test]
async fn test_mcp_tool_names_are_sanitized_for_providers(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        context_server_store,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;

    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "tool_permissions": { "default": "allow" },
                "profiles": {
                    "test": {
                        "name": "Test Profile",
                        "enable_all_context_servers": true,
                    },
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });

    let mut mcp_tool_calls = setup_context_server(
        "Superluminal",
        vec![context_server::types::Tool {
            name: "snake_case.PascalCase".into(),
            title: None,
            description: None,
            input_schema: json!({"type": "object", "properties": {}}),
            output_schema: None,
            annotations: None,
        }],
        &context_server_store,
        cx,
    );

    let events = thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["Use the MCP tool"], cx)
            .unwrap()
    });
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    assert_eq!(
        tool_names_for_completion(&completion),
        vec!["snake_case_PascalCase"]
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_1".into(),
            name: "snake_case_PascalCase".into(),
            raw_input: json!({}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    let (tool_call_params, tool_call_response) = mcp_tool_calls.next().await.unwrap();
    assert_eq!(tool_call_params.name, "snake_case.PascalCase");
    tool_call_response
        .send(context_server::types::CallToolResponse {
            content: vec![context_server::types::ToolResponseContent::Text {
                text: "done".into(),
            }],
            is_error: None,
            meta: None,
            structured_content: None,
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_text(&model, "Done!");
    fake.end_last(&model);
    events.collect::<Vec<_>>().await;
}

#[gpui::test]
async fn test_mcp_tool_multi_content_response(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        context_server_store,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;
    fake.update_model("fake", |model| model.supports_images = true);
    thread.update(cx, |thread, cx| {
        thread.refresh_model(&model.provider_id, cx)
    });

    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "tool_permissions": { "default": "allow" },
                "profiles": {
                    "test": {
                        "name": "Test Profile",
                        "enable_all_context_servers": true,
                        "tools": {}
                    },
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });

    let mut mcp_tool_calls = setup_context_server(
        "screenshot_server",
        vec![context_server::types::Tool {
            name: "screenshot".into(),
            title: None,
            description: None,
            input_schema: json!({"type": "object", "properties": {}}),
            output_schema: None,
            annotations: None,
        }],
        &context_server_store,
        cx,
    );

    let events = thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["Take a screenshot"], cx)
            .unwrap()
    });
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_1".into(),
            name: "screenshot".into(),
            raw_input: json!({}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();
    let _ = completion;

    let (tool_call_params, tool_call_response) = mcp_tool_calls.next().await.unwrap();
    assert_eq!(tool_call_params.name, "screenshot");
    let image_data = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
    tool_call_response
        .send(context_server::types::CallToolResponse {
            content: vec![
                context_server::types::ToolResponseContent::Text {
                    text: "Some text".into(),
                },
                context_server::types::ToolResponseContent::Image {
                    data: image_data.into(),
                    mime_type: "image/png".into(),
                },
                context_server::types::ToolResponseContent::Text {
                    text: "Some more text".into(),
                },
            ],
            is_error: None,
            meta: None,
            structured_content: None,
        })
        .unwrap();
    cx.run_until_parked();

    // Verify the tool result round-trips back to the model as a multi-part Vec.
    let completion = fake.pending_completions().pop().unwrap();
    let tool_result = completion
        .messages
        .last()
        .unwrap()
        .content
        .iter()
        .find_map(|c| match c {
            MessageContent::ToolResult(r) => Some(r.clone()),
            _ => None,
        })
        .expect("expected a tool result");
    assert_eq!(tool_result.tool_use_id, "tool_1".into());
    assert_eq!(tool_result.content.len(), 3);
    assert_eq!(
        tool_result.content[0],
        language_model::LanguageModelToolResultContent::Text(Arc::from("Some text"))
    );
    let expected_image =
        language_model::LanguageModelImage::from_base64_image(image_data, "image/png")
            .expect("image conversion should not error")
            .expect("image conversion should succeed");
    assert_eq!(
        tool_result.content[0],
        language_model::LanguageModelToolResultContent::Text(Arc::from("Some text"))
    );
    assert_eq!(
        tool_result.content[1],
        language_model::LanguageModelToolResultContent::Image(expected_image)
    );
    assert_eq!(
        tool_result.content[2],
        language_model::LanguageModelToolResultContent::Text(Arc::from("Some more text"))
    );
    fake.end_last(&model);
    events.collect::<Vec<_>>().await;
}

#[gpui::test]
async fn test_mcp_tool_result_displayed_when_server_disconnected(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        context_server_store,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;

    // Setup settings to allow MCP tools
    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "always_allow_tool_actions": true,
                "profiles": {
                    "test": {
                        "name": "Test Profile",
                        "enable_all_context_servers": true,
                        "tools": {}
                    },
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });

    // Setup a context server with a tool
    let mut mcp_tool_calls = setup_context_server(
        "github_server",
        vec![context_server::types::Tool {
            name: "issue_read".into(),
            title: None,
            description: Some("Read a GitHub issue".into()),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "issue_url": { "type": "string" }
                }
            }),
            output_schema: None,
            annotations: None,
        }],
        &context_server_store,
        cx,
    );

    // Send a message and have the model call the MCP tool
    let events = thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["Read issue #47404"], cx)
            .unwrap()
    });
    cx.run_until_parked();

    // Verify the MCP tool is available to the model
    let completion = fake.pending_completions().pop().unwrap();
    assert_eq!(
        tool_names_for_completion(&completion),
        vec!["issue_read"],
        "MCP tool should be available"
    );

    // Simulate the model calling the MCP tool
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_1".into(),
            name: "issue_read".into(),
            raw_input: json!({"issue_url": "https://github.com/zed-industries/zed/issues/47404"})
                .to_string(),
            input: language_model::LanguageModelToolUseInput::Json(
                json!({"issue_url": "https://github.com/zed-industries/zed/issues/47404"}),
            ),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // The MCP server receives the tool call and responds with content
    let expected_tool_output = "Issue #47404: Tool call results are cleared upon app close";
    let (tool_call_params, tool_call_response) = mcp_tool_calls.next().await.unwrap();
    assert_eq!(tool_call_params.name, "issue_read");
    tool_call_response
        .send(context_server::types::CallToolResponse {
            content: vec![context_server::types::ToolResponseContent::Text {
                text: expected_tool_output.into(),
            }],
            is_error: None,
            meta: None,
            structured_content: None,
        })
        .unwrap();
    cx.run_until_parked();

    // After tool completes, the model continues with a new completion request
    // that includes the tool results. We need to respond to this.
    let _completion = fake.pending_completions().pop().unwrap();
    fake.send_last_text(&model, "I found the issue!");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);
    events.collect::<Vec<_>>().await;

    // Verify the tool result is stored in the thread by checking the markdown output.
    // The tool result is in the first assistant message (not the last one, which is
    // the model's response after the tool completed).
    thread.update(cx, |thread, _cx| {
        let markdown = thread.to_markdown();
        assert!(
            markdown.contains("**Tool Result**: issue_read"),
            "Thread should contain tool result header"
        );
        assert!(
            markdown.contains(expected_tool_output),
            "Thread should contain tool output: {}",
            expected_tool_output
        );
    });

    // Simulate app restart: disconnect the MCP server.
    // After restart, the MCP server won't be connected yet when the thread is replayed.
    context_server_store.update(cx, |store, cx| {
        let _ = store.stop_server(&ContextServerId("github_server".into()), cx);
    });
    cx.run_until_parked();

    // Replay the thread (this is what happens when loading a saved thread)
    let mut replay_events = thread.update(cx, |thread, cx| thread.replay(cx));

    let mut found_tool_call = None;
    let mut found_tool_call_update_with_output = None;
    // The ACP id is scoped by message index (see `scoped_tool_call_id`), so
    // capture it instead of assuming it matches the raw provider id.
    let mut tool_call_id = None;

    while let Some(event) = replay_events.next().await {
        let event = event.unwrap();
        match &event {
            ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(tc))
                if tc.status == MaybeUndefined::Value(acp_v2::ToolCallStatus::Pending) =>
            {
                tool_call_id = Some(tc.tool_call_id.clone());
                found_tool_call = Some(tc.clone());
            }
            ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(update))
                if tool_call_id.as_ref() == Some(&update.tool_call_id) =>
            {
                if update.raw_output.is_value() {
                    found_tool_call_update_with_output = Some(update.clone());
                }
            }
            _ => {}
        }
    }

    // The tool call should be found
    assert!(
        found_tool_call.is_some(),
        "Tool call should be emitted during replay"
    );

    assert!(
        found_tool_call_update_with_output.is_some(),
        "ToolCallUpdate with raw_output should be emitted even when MCP server is disconnected."
    );

    let update = found_tool_call_update_with_output.unwrap();
    assert_eq!(
        update.raw_output,
        MaybeUndefined::Value(expected_tool_output.into()),
        "raw_output should contain the saved tool result"
    );

    // Also verify the status is correct (completed, not failed)
    assert_eq!(
        update.status,
        MaybeUndefined::Value(acp_v2::ToolCallStatus::Completed),
        "Tool call status should reflect the original completion status"
    );
}

#[gpui::test]
async fn test_mcp_tool_truncation(cx: &mut TestAppContext) {
    let ThreadTest {
        fake,
        thread,
        context_server_store,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;

    // Set up a profile with all tools enabled
    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "profiles": {
                    "test": {
                        "name": "Test Profile",
                        "enable_all_context_servers": true,
                        "tools": {
                            EchoTool::NAME: true,
                            DelayTool::NAME: true,
                            WordListTool::NAME: true,
                            ToolRequiringPermission::NAME: true,
                            InfiniteTool::NAME: true,
                        }
                    },
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();

    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx);
        thread.add_tool(EchoTool);
        thread.add_tool(DelayTool);
        thread.add_tool(WordListTool);
        thread.add_tool(ToolRequiringPermission);
        thread.add_tool(InfiniteTool);
    });

    // Set up multiple context servers with some overlapping tool names
    let _server1_calls = setup_context_server(
        "xxx",
        vec![
            context_server::types::Tool {
                name: "echo".into(), // Conflicts with native EchoTool
                title: None,
                description: None,
                input_schema: EchoTool::input_schema().to_value(),
                output_schema: None,
                annotations: None,
            },
            context_server::types::Tool {
                name: "unique_tool_1".into(),
                title: None,
                description: None,
                input_schema: json!({"type": "object", "properties": {}}),
                output_schema: None,
                annotations: None,
            },
        ],
        &context_server_store,
        cx,
    );

    let _server2_calls = setup_context_server(
        "yyy",
        vec![
            context_server::types::Tool {
                name: "echo".into(), // Also conflicts with native EchoTool
                title: None,
                description: None,
                input_schema: EchoTool::input_schema().to_value(),
                output_schema: None,
                annotations: None,
            },
            context_server::types::Tool {
                name: "unique_tool_2".into(),
                title: None,
                description: None,
                input_schema: json!({"type": "object", "properties": {}}),
                output_schema: None,
                annotations: None,
            },
            context_server::types::Tool {
                name: "a".repeat(MAX_TOOL_NAME_LENGTH - 2),
                title: None,
                description: None,
                input_schema: json!({"type": "object", "properties": {}}),
                output_schema: None,
                annotations: None,
            },
            context_server::types::Tool {
                name: "b".repeat(MAX_TOOL_NAME_LENGTH - 1),
                title: None,
                description: None,
                input_schema: json!({"type": "object", "properties": {}}),
                output_schema: None,
                annotations: None,
            },
        ],
        &context_server_store,
        cx,
    );
    let _server3_calls = setup_context_server(
        "zzz",
        vec![
            context_server::types::Tool {
                name: "a".repeat(MAX_TOOL_NAME_LENGTH - 2),
                title: None,
                description: None,
                input_schema: json!({"type": "object", "properties": {}}),
                output_schema: None,
                annotations: None,
            },
            context_server::types::Tool {
                name: "b".repeat(MAX_TOOL_NAME_LENGTH - 1),
                title: None,
                description: None,
                input_schema: json!({"type": "object", "properties": {}}),
                output_schema: None,
                annotations: None,
            },
            context_server::types::Tool {
                name: "c".repeat(MAX_TOOL_NAME_LENGTH + 1),
                title: None,
                description: None,
                input_schema: json!({"type": "object", "properties": {}}),
                output_schema: None,
                annotations: None,
            },
        ],
        &context_server_store,
        cx,
    );

    // Server with spaces in name - tests snake_case conversion for API compatibility
    let _server4_calls = setup_context_server(
        "Azure DevOps",
        vec![context_server::types::Tool {
            name: "echo".into(), // Also conflicts - will be disambiguated as azure_dev_ops_echo
            title: None,
            description: None,
            input_schema: EchoTool::input_schema().to_value(),
            output_schema: None,
            annotations: None,
        }],
        &context_server_store,
        cx,
    );

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Go"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let completion = fake.pending_completions().pop().unwrap();
    assert_eq!(
        tool_names_for_completion(&completion),
        vec![
            "azure_dev_ops_echo",
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            "delay",
            "echo",
            "infinite",
            "tool_requiring_permission",
            "unique_tool_1",
            "unique_tool_2",
            "word_list",
            "xxx_echo",
            "y_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "yyy_echo",
            "z_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ]
    );
}

#[gpui::test]
#[cfg_attr(not(feature = "e2e"), ignore)]
async fn test_cancellation(cx: &mut TestAppContext) {
    let ThreadTest { thread, .. } = setup(cx, TestModel::Sonnet4).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(InfiniteTool);
            thread.add_tool(EchoTool);
            thread.send(
                ClientUserMessageId::new(),
                ["Call the echo tool, then call the infinite tool, then explain their output"],
                cx,
            )
        })
        .unwrap();

    // Wait until both tools are called.
    let mut expected_tools = vec!["Echo", "Infinite Tool"];
    let mut echo_id = None;
    let mut echo_completed = false;
    while let Some(event) = events.next().await {
        match event.unwrap() {
            ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(tool_call))
                if tool_call.status == MaybeUndefined::Value(acp_v2::ToolCallStatus::Pending) =>
            {
                assert_eq!(
                    tool_call.title,
                    MaybeUndefined::Value(expected_tools.remove(0).into())
                );
                if tool_call.title.value().map(String::as_str) == Some("Echo") {
                    echo_id = Some(tool_call.tool_call_id);
                }
            }
            ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(
                acp_v2::ToolCallUpdate {
                    tool_call_id,
                    status: MaybeUndefined::Value(acp_v2::ToolCallStatus::Completed),
                    ..
                },
            )) if Some(&tool_call_id) == echo_id.as_ref() => {
                echo_completed = true;
            }
            _ => {}
        }

        if expected_tools.is_empty() && echo_completed {
            break;
        }
    }

    // Cancel the current send and ensure that the event stream is closed, even
    // if one of the tools is still running.
    thread.update(cx, |thread, cx| thread.cancel(cx)).await;
    let events = events.collect::<Vec<_>>().await;
    let last_event = events.last();
    assert!(
        matches!(
            last_event,
            Some(Ok(ThreadEvent::Stop(acp_v2::StopReason::Cancelled)))
        ),
        "unexpected event {last_event:?}"
    );

    // Ensure we can still send a new message after cancellation.
    let events = thread
        .update(cx, |thread, cx| {
            thread.send(
                ClientUserMessageId::new(),
                ["Testing: reply with 'Hello' then stop."],
                cx,
            )
        })
        .unwrap()
        .collect::<Vec<_>>()
        .await;
    thread.update(cx, |thread, _cx| {
        let message = thread.last_received_or_pending_message().unwrap();
        let agent_message = message.as_agent_message().unwrap();
        assert_eq!(
            agent_message.content,
            vec![AgentMessageContent::Text("Hello".to_string())]
        );
    });
    assert_eq!(stop_events(events), vec![acp_v2::StopReason::EndTurn]);
}

#[gpui::test]
async fn test_terminal_tool_cancellation_captures_output(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;
    always_allow_tools(cx);
    disable_sandboxing(cx);

    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));
    let handle = environment.terminal_handle.clone().unwrap();

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(crate::TerminalTool::new(
                thread.project().clone(),
                environment,
            ));
            thread.send(ClientUserMessageId::new(), ["run a command"], cx)
        })
        .unwrap();

    cx.run_until_parked();

    // Simulate the model calling the terminal tool
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "terminal_tool_1".into(),
            name: TerminalTool::NAME.into(),
            raw_input: r#"{"command": "sleep 1000", "cd": "."}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(
                json!({"command": "sleep 1000", "cd": "."}),
            ),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    // Wait for the terminal tool to start running
    wait_for_terminal_tool_started(&mut events, cx).await;

    // Cancel the thread while the terminal is running
    thread.update(cx, |thread, cx| thread.cancel(cx)).detach();

    // Collect remaining events, driving the executor to let cancellation complete
    let remaining_events = collect_events_until_stop(&mut events, cx).await;

    // Verify the terminal was killed
    assert!(
        handle.was_killed(),
        "expected terminal handle to be killed on cancellation"
    );

    // Verify we got a cancellation stop event
    assert_eq!(
        stop_events(remaining_events),
        vec![acp_v2::StopReason::Cancelled],
    );

    // Verify the tool result contains the terminal output, not just "Tool canceled by user"
    thread.update(cx, |thread, _cx| {
        let message = thread.last_received_or_pending_message().unwrap();
        let agent_message = message.as_agent_message().unwrap();

        let tool_use = agent_message
            .content
            .iter()
            .find_map(|content| match content {
                AgentMessageContent::ToolUse(tool_use) => Some(tool_use),
                _ => None,
            })
            .expect("expected tool use in agent message");

        let tool_result = agent_message
            .tool_results
            .get(&tool_use.id)
            .expect("expected tool result");

        let result_text = tool_result.text_contents();

        // "partial output" comes from FakeTerminalHandle's output field
        assert!(
            result_text.contains("partial output"),
            "expected tool result to contain terminal output, got: {result_text}"
        );
        // Match the actual format from process_content in terminal_tool.rs
        assert!(
            result_text.contains("The user stopped this command"),
            "expected tool result to indicate user stopped, got: {result_text}"
        );
    });

    // Verify we can send a new message after cancellation
    verify_thread_recovery(&thread, &fake, cx).await;
}

#[gpui::test]
async fn test_cancellation_aware_tool_responds_to_cancellation(cx: &mut TestAppContext) {
    // This test verifies that tools which properly handle cancellation via
    // `event_stream.cancelled_by_user()` (like edit_file_tool) respond promptly
    // to cancellation and report that they were cancelled.
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;
    always_allow_tools(cx);

    let (tool, was_cancelled) = CancellationAwareTool::new();

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(tool);
            thread.send(
                ClientUserMessageId::new(),
                ["call the cancellation aware tool"],
                cx,
            )
        })
        .unwrap();

    cx.run_until_parked();

    // Simulate the model calling the cancellation-aware tool
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "cancellation_aware_1".into(),
            name: "cancellation_aware".into(),
            raw_input: r#"{}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    cx.run_until_parked();

    // Wait for the tool call to be reported
    let mut tool_started = false;
    let deadline = cx.executor().num_cpus() * 100;
    for _ in 0..deadline {
        cx.run_until_parked();

        while let Some(Some(event)) = events.next().now_or_never() {
            if let Ok(ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(tool_call))) =
                &event
            {
                if tool_call.title.value().map(String::as_str) == Some("Cancellation Aware Tool") {
                    tool_started = true;
                    break;
                }
            }
        }

        if tool_started {
            break;
        }

        cx.background_executor
            .timer(Duration::from_millis(10))
            .await;
    }
    assert!(tool_started, "expected cancellation aware tool to start");

    // Cancel the thread and wait for it to complete
    let cancel_task = thread.update(cx, |thread, cx| thread.cancel(cx));

    // The cancel task should complete promptly because the tool handles cancellation
    let timeout = cx.background_executor.timer(Duration::from_secs(5));
    futures::select! {
        _ = cancel_task.fuse() => {}
        _ = timeout.fuse() => {
            panic!("cancel task timed out - tool did not respond to cancellation");
        }
    }

    // Verify the tool detected cancellation via its flag
    assert!(
        was_cancelled.load(std::sync::atomic::Ordering::SeqCst),
        "tool should have detected cancellation via event_stream.cancelled_by_user()"
    );

    // Collect remaining events
    let remaining_events = collect_events_until_stop(&mut events, cx).await;

    // Verify we got a cancellation stop event
    assert_eq!(
        stop_events(remaining_events),
        vec![acp_v2::StopReason::Cancelled],
    );

    // Verify we can send a new message after cancellation
    verify_thread_recovery(&thread, &fake, cx).await;
}

/// Helper to verify thread can recover after cancellation by sending a simple message.
async fn verify_thread_recovery(
    thread: &Entity<Thread>,
    fake: &FakeLanguageModelProvider,
    cx: &mut TestAppContext,
) {
    let events = thread
        .update(cx, |thread, cx| {
            thread.send(
                ClientUserMessageId::new(),
                ["Testing: reply with 'Hello' then stop."],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    let model = thread.read_with(cx, |thread, _| thread.model().cloned().unwrap());
    fake.send_last_text(&model, "Hello");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);

    let events = events.collect::<Vec<_>>().await;
    thread.update(cx, |thread, _cx| {
        let message = thread.last_received_or_pending_message().unwrap();
        let agent_message = message.as_agent_message().unwrap();
        assert_eq!(
            agent_message.content,
            vec![AgentMessageContent::Text("Hello".to_string())]
        );
    });
    assert_eq!(stop_events(events), vec![acp_v2::StopReason::EndTurn]);
}

/// Waits for a terminal tool to start by watching for a ToolCallUpdate with terminal content.
async fn wait_for_terminal_tool_started(
    events: &mut mpsc::UnboundedReceiver<Result<ThreadEvent>>,
    cx: &mut TestAppContext,
) {
    let deadline = cx.executor().num_cpus() * 100; // Scale with available parallelism
    for _ in 0..deadline {
        cx.run_until_parked();

        while let Some(Some(event)) = events.next().now_or_never() {
            if let Ok(ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(update))) = &event
            {
                if update.content.value().is_some_and(|content| {
                    content
                        .iter()
                        .any(|c| matches!(c, acp_v2::ToolCallContent::Terminal(_)))
                }) {
                    return;
                }
            }
        }

        cx.background_executor
            .timer(Duration::from_millis(10))
            .await;
    }
    panic!("terminal tool did not start within the expected time");
}

/// Collects events until a Stop event is received, driving the executor to completion.
async fn collect_events_until_stop(
    events: &mut mpsc::UnboundedReceiver<Result<ThreadEvent>>,
    cx: &mut TestAppContext,
) -> Vec<Result<ThreadEvent>> {
    let mut collected = Vec::new();
    let deadline = cx.executor().num_cpus() * 200;

    for _ in 0..deadline {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();

        while let Some(Some(event)) = events.next().now_or_never() {
            let is_stop = matches!(&event, Ok(ThreadEvent::Stop(_)));
            collected.push(event);
            if is_stop {
                return collected;
            }
        }
    }
    panic!(
        "did not receive Stop event within the expected time; collected {} events",
        collected.len()
    );
}

#[gpui::test]
async fn test_truncate_while_terminal_tool_running(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;
    always_allow_tools(cx);
    disable_sandboxing(cx);

    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));
    let handle = environment.terminal_handle.clone().unwrap();

    let message_id = ClientUserMessageId::new();
    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(crate::TerminalTool::new(
                thread.project().clone(),
                environment,
            ));
            thread.send(message_id.clone(), ["run a command"], cx)
        })
        .unwrap();

    cx.run_until_parked();

    // Simulate the model calling the terminal tool
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "terminal_tool_1".into(),
            name: TerminalTool::NAME.into(),
            raw_input: r#"{"command": "sleep 1000", "cd": "."}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(
                json!({"command": "sleep 1000", "cd": "."}),
            ),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    // Wait for the terminal tool to start running
    wait_for_terminal_tool_started(&mut events, cx).await;

    // Truncate the thread while the terminal is running
    thread
        .update(cx, |thread, cx| thread.truncate(message_id, cx))
        .unwrap();

    // Drive the executor to let cancellation complete
    let _ = collect_events_until_stop(&mut events, cx).await;

    // Verify the terminal was killed
    assert!(
        handle.was_killed(),
        "expected terminal handle to be killed on truncate"
    );

    // Verify the thread is empty after truncation
    thread.update(cx, |thread, _cx| {
        assert_eq!(
            thread.to_markdown(),
            "",
            "expected thread to be empty after truncating the only message"
        );
    });

    // Verify we can send a new message after truncation
    verify_thread_recovery(&thread, &fake, cx).await;
}

#[gpui::test]
async fn test_cancel_multiple_concurrent_terminal_tools(cx: &mut TestAppContext) {
    // Tests that cancellation properly kills all running terminal tools when multiple are active.
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;
    always_allow_tools(cx);
    disable_sandboxing(cx);

    let environment = Rc::new(MultiTerminalEnvironment::new());

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(crate::TerminalTool::new(
                thread.project().clone(),
                environment.clone(),
            ));
            thread.send(ClientUserMessageId::new(), ["run multiple commands"], cx)
        })
        .unwrap();

    cx.run_until_parked();

    // Simulate the model calling two terminal tools
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "terminal_tool_1".into(),
            name: TerminalTool::NAME.into(),
            raw_input: r#"{"command": "sleep 1000", "cd": "."}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(
                json!({"command": "sleep 1000", "cd": "."}),
            ),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "terminal_tool_2".into(),
            name: TerminalTool::NAME.into(),
            raw_input: r#"{"command": "sleep 2000", "cd": "."}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(
                json!({"command": "sleep 2000", "cd": "."}),
            ),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    // Wait for both terminal tools to start by counting terminal content updates
    let mut terminals_started = 0;
    let deadline = cx.executor().num_cpus() * 100;
    for _ in 0..deadline {
        cx.run_until_parked();

        while let Some(Some(event)) = events.next().now_or_never() {
            if let Ok(ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(update))) = &event
            {
                if update.content.value().is_some_and(|content| {
                    content
                        .iter()
                        .any(|c| matches!(c, acp_v2::ToolCallContent::Terminal(_)))
                }) {
                    terminals_started += 1;
                    if terminals_started >= 2 {
                        break;
                    }
                }
            }
        }
        if terminals_started >= 2 {
            break;
        }

        cx.background_executor
            .timer(Duration::from_millis(10))
            .await;
    }
    assert!(
        terminals_started >= 2,
        "expected 2 terminal tools to start, got {terminals_started}"
    );

    // Cancel the thread while both terminals are running
    thread.update(cx, |thread, cx| thread.cancel(cx)).detach();

    // Collect remaining events
    let remaining_events = collect_events_until_stop(&mut events, cx).await;

    // Verify both terminal handles were killed
    let handles = environment.handles();
    assert_eq!(
        handles.len(),
        2,
        "expected 2 terminal handles to be created"
    );
    assert!(
        handles[0].was_killed(),
        "expected first terminal handle to be killed on cancellation"
    );
    assert!(
        handles[1].was_killed(),
        "expected second terminal handle to be killed on cancellation"
    );

    // Verify we got a cancellation stop event
    assert_eq!(
        stop_events(remaining_events),
        vec![acp_v2::StopReason::Cancelled],
    );
}

#[gpui::test]
async fn test_terminal_tool_stopped_via_terminal_card_button(cx: &mut TestAppContext) {
    // Tests that clicking the stop button on the terminal card (as opposed to the main
    // cancel button) properly reports user stopped via the was_stopped_by_user path.
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;
    always_allow_tools(cx);
    disable_sandboxing(cx);

    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));
    let handle = environment.terminal_handle.clone().unwrap();

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(crate::TerminalTool::new(
                thread.project().clone(),
                environment,
            ));
            thread.send(ClientUserMessageId::new(), ["run a command"], cx)
        })
        .unwrap();

    cx.run_until_parked();

    // Simulate the model calling the terminal tool
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "terminal_tool_1".into(),
            name: TerminalTool::NAME.into(),
            raw_input: r#"{"command": "sleep 1000", "cd": "."}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(
                json!({"command": "sleep 1000", "cd": "."}),
            ),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    // Wait for the terminal tool to start running
    wait_for_terminal_tool_started(&mut events, cx).await;

    // Simulate user clicking stop on the terminal card itself.
    // This sets the flag and signals exit (simulating what the real UI would do).
    handle.set_stopped_by_user(true);
    handle.killed.store(true, Ordering::SeqCst);
    handle.signal_exit();

    // Wait for the tool to complete
    cx.run_until_parked();

    // The thread continues after tool completion - simulate the model ending its turn
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);

    // Collect remaining events
    let remaining_events = collect_events_until_stop(&mut events, cx).await;

    // Verify we got an EndTurn (not Cancelled, since we didn't cancel the thread)
    assert_eq!(
        stop_events(remaining_events),
        vec![acp_v2::StopReason::EndTurn],
    );

    // Verify the tool result indicates user stopped
    thread.update(cx, |thread, _cx| {
        let message = thread.last_received_or_pending_message().unwrap();
        let agent_message = message.as_agent_message().unwrap();

        let tool_use = agent_message
            .content
            .iter()
            .find_map(|content| match content {
                AgentMessageContent::ToolUse(tool_use) => Some(tool_use),
                _ => None,
            })
            .expect("expected tool use in agent message");

        let tool_result = agent_message
            .tool_results
            .get(&tool_use.id)
            .expect("expected tool result");

        let result_text = tool_result.text_contents();

        assert!(
            result_text.contains("The user stopped this command"),
            "expected tool result to indicate user stopped, got: {result_text}"
        );
    });
}

#[gpui::test]
async fn test_terminal_tool_timeout_expires(cx: &mut TestAppContext) {
    // Tests that when a timeout is configured and expires, the tool result indicates timeout.
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;
    always_allow_tools(cx);
    disable_sandboxing(cx);

    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));
    let handle = environment.terminal_handle.clone().unwrap();

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(crate::TerminalTool::new(
                thread.project().clone(),
                environment,
            ));
            thread.send(
                ClientUserMessageId::new(),
                ["run a command with timeout"],
                cx,
            )
        })
        .unwrap();

    cx.run_until_parked();

    // Simulate the model calling the terminal tool with a short timeout
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "terminal_tool_1".into(),
            name: TerminalTool::NAME.into(),
            raw_input: r#"{"command": "sleep 1000", "cd": ".", "timeout_ms": 100}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(
                json!({"command": "sleep 1000", "cd": ".", "timeout_ms": 100}),
            ),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    // Wait for the terminal tool to start running
    wait_for_terminal_tool_started(&mut events, cx).await;

    // Advance clock past the timeout
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();

    // The thread continues after tool completion - simulate the model ending its turn
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);

    // Collect remaining events
    let remaining_events = collect_events_until_stop(&mut events, cx).await;

    // Verify the terminal was killed due to timeout
    assert!(
        handle.was_killed(),
        "expected terminal handle to be killed on timeout"
    );

    // Verify we got an EndTurn (the tool completed, just with timeout)
    assert_eq!(
        stop_events(remaining_events),
        vec![acp_v2::StopReason::EndTurn],
    );

    // Verify the tool result indicates timeout, not user stopped
    thread.update(cx, |thread, _cx| {
        let message = thread.last_received_or_pending_message().unwrap();
        let agent_message = message.as_agent_message().unwrap();

        let tool_use = agent_message
            .content
            .iter()
            .find_map(|content| match content {
                AgentMessageContent::ToolUse(tool_use) => Some(tool_use),
                _ => None,
            })
            .expect("expected tool use in agent message");

        let tool_result = agent_message
            .tool_results
            .get(&tool_use.id)
            .expect("expected tool result");

        let result_text = tool_result.text_contents();

        assert!(
            result_text.contains("timed out"),
            "expected tool result to indicate timeout, got: {result_text}"
        );
        assert!(
            !result_text.contains("The user stopped"),
            "tool result should not mention user stopped when it timed out, got: {result_text}"
        );
    });
}

#[gpui::test]
async fn test_in_progress_send_canceled_by_next_send(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let events_1 = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello 1"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(&model, "Hey 1!");
    cx.run_until_parked();

    let events_2 = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello 2"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(&model, "Hey 2!");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);

    let events_1 = events_1.collect::<Vec<_>>().await;
    assert_eq!(stop_events(events_1), vec![acp_v2::StopReason::Cancelled]);
    let events_2 = events_2.collect::<Vec<_>>().await;
    assert_eq!(stop_events(events_2), vec![acp_v2::StopReason::EndTurn]);
}

#[gpui::test]
async fn test_retry_cancelled_promptly_on_new_send(cx: &mut TestAppContext) {
    // Regression test: when a completion fails with a retryable error (e.g. upstream 500),
    // the retry loop waits on a timer. If the user switches models and sends a new message
    // during that delay, the old turn should exit immediately instead of retrying with the
    // stale model.
    let ThreadTest {
        model: model_a,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    // Start a turn with model_a.
    let events_1 = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(fake.pending_completions_for(&model_a).len(), 1);

    // Model returns a retryable upstream 500. The turn enters the retry delay.
    fake.send_last_error(
        &model_a,
        LanguageModelCompletionError::from_http_status(
            language_model::LanguageModelProviderName::new("test"),
            http_client::StatusCode::INTERNAL_SERVER_ERROR,
            "Internal server error".to_string(),
            None,
        ),
    );
    fake.end_last(&model_a);
    cx.run_until_parked();

    // The old completion was consumed; model_a has no pending requests yet because the
    // retry timer hasn't fired.
    assert_eq!(fake.pending_completions_for(&model_a).len(), 0);

    // Switch to model_b and send a new message. This cancels the old turn.
    let model_b = fake.update_model("model-b", |model| {
        model.name = LanguageModelName::from("Model B".to_string())
    });
    thread.update(cx, |thread, cx| {
        thread.set_model(model_b.clone(), cx);
    });
    let events_2 = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Continue"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // model_b should have received its completion request.
    assert_eq!(fake.pending_completions_for(&model_b).len(), 1);

    // Advance the clock well past the retry delay (BASE_RETRY_DELAY = 5s).
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();

    // model_a must NOT have received another completion request — the cancelled turn
    // should have exited during the retry delay rather than retrying with the old model.
    assert_eq!(
        fake.pending_completions_for(&model_a).len(),
        0,
        "old model should not receive a retry request after cancellation"
    );

    // Complete model_b's turn.
    let model_b_request = fake.pending_completions_for(&model_b).pop().unwrap();
    fake.send_text(&model_b, &model_b_request, "Done!");
    fake.send_event(
        &model_b,
        &model_b_request,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_stream(&model_b, &model_b_request);

    let events_1 = events_1.collect::<Vec<_>>().await;
    assert_eq!(stop_events(events_1), vec![acp_v2::StopReason::Cancelled]);

    let events_2 = events_2.collect::<Vec<_>>().await;
    assert_eq!(stop_events(events_2), vec![acp_v2::StopReason::EndTurn]);
}

#[gpui::test]
async fn test_subsequent_successful_sends_dont_cancel(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let events_1 = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello 1"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(&model, "Hey 1!");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);
    let events_1 = events_1.collect::<Vec<_>>().await;

    let events_2 = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello 2"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(&model, "Hey 2!");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);
    let events_2 = events_2.collect::<Vec<_>>().await;

    assert_eq!(stop_events(events_1), vec![acp_v2::StopReason::EndTurn]);
    assert_eq!(stop_events(events_2), vec![acp_v2::StopReason::EndTurn]);
}

#[gpui::test]
async fn test_refusal(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.to_markdown(),
            indoc! {"
                ## User

                Hello
            "}
        );
    });

    fake.send_last_text(&model, "Hey!");
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.to_markdown(),
            indoc! {"
                ## User

                Hello

                ## Assistant

                Hey!
            "}
        );
    });

    // If the model refuses to continue, the thread should remove all the messages after the last user message.
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::Refusal(None)),
    );
    let events = events.collect::<Vec<_>>().await;
    assert_eq!(stop_events(events), vec![acp_v2::StopReason::Refusal]);
    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.to_markdown(), "");
    });
}

#[gpui::test]
async fn test_truncate_first_message(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let message_id = ClientUserMessageId::new();
    thread
        .update(cx, |thread, cx| {
            thread.send(message_id.clone(), ["Hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.to_markdown(),
            indoc! {"
                ## User

                Hello
            "}
        );
        assert_eq!(thread.latest_token_usage(), None);
    });

    fake.send_last_text(&model, "Hey!");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 32_000,
            output_tokens: 16_000,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.to_markdown(),
            indoc! {"
                ## User

                Hello

                ## Assistant

                Hey!
            "}
        );
        assert_eq!(
            thread.latest_token_usage(),
            Some(acp_thread::TokenUsage {
                used_tokens: 32_000 + 16_000,
                max_tokens: 1_000_000,
                max_output_tokens: None,
                input_tokens: 32_000,
                output_tokens: 16_000,
            })
        );
    });

    thread
        .update(cx, |thread, cx| thread.truncate(message_id, cx))
        .unwrap();
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.to_markdown(), "");
        assert_eq!(thread.latest_token_usage(), None);
    });

    // Ensure we can still send a new message after truncation.
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hi"], cx)
        })
        .unwrap();
    thread.update(cx, |thread, _cx| {
        assert_eq!(
            thread.to_markdown(),
            indoc! {"
                ## User

                Hi
            "}
        );
    });
    cx.run_until_parked();
    fake.send_last_text(&model, "Ahoy!");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 40_000,
            output_tokens: 20_000,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.to_markdown(),
            indoc! {"
                ## User

                Hi

                ## Assistant

                Ahoy!
            "}
        );

        assert_eq!(
            thread.latest_token_usage(),
            Some(acp_thread::TokenUsage {
                used_tokens: 40_000 + 20_000,
                max_tokens: 1_000_000,
                max_output_tokens: None,
                input_tokens: 40_000,
                output_tokens: 20_000,
            })
        );
    });
}

#[gpui::test]
async fn test_latest_token_usage_counts_cached_input_tokens(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let message_1_id = ClientUserMessageId::new();
    thread
        .update(cx, |thread, cx| {
            thread.send(message_1_id, ["Message 1"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_text(&model, "Response 1");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 100,
            output_tokens: 50,
            cache_creation_input_tokens: 25,
            cache_read_input_tokens: 75,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.latest_token_usage(),
            Some(acp_thread::TokenUsage {
                used_tokens: 250,
                max_tokens: 1_000_000,
                max_output_tokens: None,
                input_tokens: 200,
                output_tokens: 50,
            })
        );
    });

    let message_2_id = ClientUserMessageId::new();
    thread
        .update(cx, |thread, cx| {
            thread.send(message_2_id.clone(), ["Message 2"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.tokens_before_message(&message_2_id), Some(200));
    });
}

#[gpui::test]
async fn test_prompt_too_large_marks_token_usage_exceeded(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;
    // zed-kask: D8 — the marking contract holds on the fall-through path;
    // with auto-compaction enabled the PromptTooLarge rescue recovers the
    // turn instead (pinned in thread.rs). Applied after `setup` so the
    // settings-file watcher cannot reset it.
    cx.update(|cx| {
        set_auto_compact_settings(
            cx,
            agent_settings::AutoCompactSettings {
                enabled: false,
                threshold: AutoCompactThreshold::Percentage(0.9),
            },
        )
    });

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Message 1"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_text(&model, "Response 1");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 100,
            output_tokens: 50,
            ..Default::default()
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.latest_token_usage().unwrap().ratio(),
            acp_thread::TokenUsageRatio::Normal
        );
    });

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Message 2"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_error(
        &model,
        LanguageModelCompletionError::from_http_status(
            LanguageModelProviderName::new("test"),
            http_client::StatusCode::PAYLOAD_TOO_LARGE,
            "prompt too large".to_string(),
            None,
        ),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        let usage = thread.latest_token_usage().unwrap();
        assert_eq!(usage.used_tokens, 1_000_000);
        assert_eq!(usage.max_tokens, 1_000_000);
        assert_eq!(usage.ratio(), acp_thread::TokenUsageRatio::Exceeded);
    });
}

#[gpui::test]
async fn test_prompt_too_large_uses_reported_token_count(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;
    // zed-kask: D8 — see test_prompt_too_large_marks_token_usage_exceeded.
    cx.update(|cx| {
        set_auto_compact_settings(
            cx,
            agent_settings::AutoCompactSettings {
                enabled: false,
                threshold: AutoCompactThreshold::Percentage(0.9),
            },
        )
    });

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Message 1"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_error(
        &model,
        LanguageModelCompletionError::from_http_status(
            LanguageModelProviderName::new("test"),
            http_client::StatusCode::PAYLOAD_TOO_LARGE,
            "prompt is too long: 1500000 tokens".to_string(),
            None,
        ),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        let usage = thread.latest_token_usage().unwrap();
        assert_eq!(usage.used_tokens, 1_500_000);
        assert_eq!(usage.ratio(), acp_thread::TokenUsageRatio::Exceeded);
    });
}

#[gpui::test]
async fn test_cumulative_token_usage(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        project_context,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread
        .update(cx, |thread, cx| {
            thread.add_tool(EchoTool);
            thread.send(ClientUserMessageId::new(), ["Use the echo tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // The first request emits two cumulative snapshots; only the final values
    // must be counted, exactly once.
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
            input_tokens: 100,
            output_tokens: 10,
            ..Default::default()
        }),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
            input_tokens: 100,
            output_tokens: 50,
            ..Default::default()
        }),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_1".into(),
            name: EchoTool::NAME.into(),
            raw_input: json!({"text": "hello"}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "hello"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // The second request (after the tool call) is counted in addition to the first.
    fake.send_last_text(&model, "Done");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
            input_tokens: 200,
            output_tokens: 30,
            ..Default::default()
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    let expected = TokenUsage {
        input_tokens: 300,
        output_tokens: 80,
        ..Default::default()
    };
    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.cumulative_token_usage(), expected);
    });

    let db_thread = thread.read_with(cx, |thread, cx| thread.to_db(cx)).await;
    assert_eq!(db_thread.cumulative_token_usage, expected);

    cx.update(|cx| {
        LanguageModelRegistry::test(cx);
    });
    let restored = cx.update(|cx| {
        let thread = thread.read(cx);
        let project = thread.project.clone();
        let context_server_registry = thread.context_server_registry.clone();
        let templates = thread.templates.clone();
        cx.new(|cx| {
            Thread::from_db(
                acp_v2::SessionId::new("restored"),
                db_thread,
                project,
                project_context.clone(),
                context_server_registry,
                templates,
                cx,
            )
        })
    });
    restored.read_with(cx, |thread, _| {
        assert_eq!(thread.cumulative_token_usage(), expected);
    });
}

#[gpui::test]
async fn test_cumulative_token_usage_keeps_accounted_usage_monotonic(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
            input_tokens: 100,
            output_tokens: 10,
            ..Default::default()
        }),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(TokenUsage::default()),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
            input_tokens: 100,
            output_tokens: 50,
            ..Default::default()
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.cumulative_token_usage(),
            TokenUsage {
                input_tokens: 100,
                output_tokens: 50,
                ..Default::default()
            }
        );
    });
}

#[gpui::test]
async fn test_truncate_second_message(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Message 1"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(&model, "Message 1 response");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 32_000,
            output_tokens: 16_000,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    let assert_first_message_state = |cx: &mut TestAppContext| {
        thread.clone().read_with(cx, |thread, _| {
            assert_eq!(
                thread.to_markdown(),
                indoc! {"
                    ## User

                    Message 1

                    ## Assistant

                    Message 1 response
                "}
            );

            assert_eq!(
                thread.latest_token_usage(),
                Some(acp_thread::TokenUsage {
                    used_tokens: 32_000 + 16_000,
                    max_tokens: 1_000_000,
                    max_output_tokens: None,
                    input_tokens: 32_000,
                    output_tokens: 16_000,
                })
            );
        });
    };

    assert_first_message_state(cx);

    let second_message_id = ClientUserMessageId::new();
    thread
        .update(cx, |thread, cx| {
            thread.send(second_message_id.clone(), ["Message 2"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_text(&model, "Message 2 response");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 40_000,
            output_tokens: 20_000,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.to_markdown(),
            indoc! {"
                ## User

                Message 1

                ## Assistant

                Message 1 response

                ## User

                Message 2

                ## Assistant

                Message 2 response
            "}
        );

        assert_eq!(
            thread.latest_token_usage(),
            Some(acp_thread::TokenUsage {
                used_tokens: 40_000 + 20_000,
                max_tokens: 1_000_000,
                max_output_tokens: None,
                input_tokens: 40_000,
                output_tokens: 20_000,
            })
        );
    });

    thread
        .update(cx, |thread, cx| thread.truncate(second_message_id, cx))
        .unwrap();
    cx.run_until_parked();

    assert_first_message_state(cx);
}

#[gpui::test]
async fn test_title_generation(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let send = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let first_request = fake.pending_completions_for(&model).pop().unwrap();
    assert!(
        first_request.messages.iter().any(|msg| {
            msg.role == language_model::Role::System
                && msg.string_contents().contains("<!--pragma[title]")
        }),
        "untitled turn must inject the title pragma instruction via TitleHook"
    );
    fake.send_text(
        &model,
        &first_request,
        "Hey!\n<!--pragma[title] {\"title\":\"Hello world\"}-->",
    );
    fake.end_stream(&model, &first_request);
    send.collect::<Vec<_>>().await;
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.title(), Some("Hello world".into()))
    });

    // Send another message, ensuring no title is generated this time.
    let send = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello again"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let second_request = fake.pending_completions_for(&model).pop().unwrap();
    assert!(
        !second_request.messages.iter().any(|msg| {
            msg.role == language_model::Role::System
                && msg.string_contents().contains("<!--pragma[title]")
        }),
        "titled turn must not re-inject the title pragma instruction"
    );
    fake.send_text(&model, &second_request, "Hey again!");
    fake.end_stream(&model, &second_request);
    send.collect::<Vec<_>>().await;
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.title(), Some("Hello world".into()))
    });
}

#[gpui::test]
async fn test_title_generation_disabled_by_settings(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let set_auto_generate_thread_titles = |enabled, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
            settings.auto_generate_thread_titles = enabled;
            agent_settings::AgentSettings::override_global(settings, cx);
        })
    };
    set_auto_generate_thread_titles(false, cx);

    let summary_model = fake.model("summary");
    thread.update(cx, |thread, cx| {
        thread.set_summarization_model(Some(summary_model.clone()), cx)
    });

    let send = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_text(&model, "Hey!");
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| assert_eq!(thread.title(), None));
    assert_eq!(fake.pending_completions_for(&summary_model), Vec::new());
    send.collect::<Vec<_>>().await;
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| assert_eq!(thread.title(), None));

    set_auto_generate_thread_titles(true, cx);
    let send = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello again"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(
        &model,
        "Hey again!\n<!--pragma[title] {\"title\":\"Auto title\"}-->",
    );
    fake.end_last(&model);
    send.collect::<Vec<_>>().await;
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.title(), Some("Auto title".into()))
    });

    set_auto_generate_thread_titles(false, cx);
    thread.update(cx, |thread, cx| {
        assert!(thread.regenerate_title(cx));
    });
    cx.run_until_parked();
    let summary_request = fake.pending_completions_for(&summary_model).pop().unwrap();
    fake.send_text(&summary_model, &summary_request, "Manual title\n");
    fake.end_stream(&summary_model, &summary_request);
    cx.run_until_parked();
    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.title(), Some("Manual title".into()))
    });
}

#[gpui::test]
async fn test_stream_thread_title_keeps_only_first_line(cx: &mut TestAppContext) {
    let request = LanguageModelRequest::default();
    let fake = cx.update(LanguageModelRegistry::test);
    let registered_model = fake.model("fake");

    let title_task = cx.spawn({
        let registered_model = registered_model.clone();
        async move |cx| crate::stream_thread_title(registered_model, request, &cx).await
    });

    cx.run_until_parked();

    fake.send_last_text(&registered_model, "Hello world\nGoodnight Moon");
    fake.end_last(&registered_model);

    let title = title_task.await.unwrap();
    assert_eq!(title, "Hello world");
}

#[gpui::test]
async fn test_stream_thread_title_stops_when_newline_ends_chunk(cx: &mut TestAppContext) {
    let request = LanguageModelRequest::default();
    let fake = cx.update(LanguageModelRegistry::test);
    let registered_model = fake.model("fake");

    let title_task = cx.spawn({
        let registered_model = registered_model.clone();
        async move |cx| crate::stream_thread_title(registered_model, request, &cx).await
    });

    cx.run_until_parked();

    fake.send_last_text(&registered_model, "Hello world\n");
    fake.send_last_text(&registered_model, "Goodnight Moon");
    fake.end_last(&registered_model);

    let title = title_task.await.unwrap();
    assert_eq!(title, "Hello world");
}

// `Thread::to_markdown` (live native) and `DbThread::to_markdown` (persisted
// native) must stay byte-for-byte identical for the same messages, since both
// back the sidebar's native "Open Thread as Markdown" action. This pins that
// they share a single rendering path.
#[gpui::test]
async fn test_db_thread_markdown_matches_live_thread(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let send = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(&model, "Hey there!");
    fake.end_last(&model);
    send.collect::<Vec<_>>().await;
    cx.run_until_parked();

    let db_thread = thread.update(cx, |thread, cx| thread.to_db(cx)).await;
    let live_markdown = thread.read_with(cx, |thread, _| thread.to_markdown());

    assert!(!live_markdown.is_empty());
    assert_eq!(db_thread.to_markdown(), live_markdown);
}

#[gpui::test]
async fn test_title_generation_failure_allows_retry(cx: &mut TestAppContext) {
    let ThreadTest {
        model: _,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let summary_model = fake.model("summary");
    thread.update(cx, |thread, cx| {
        thread.set_summarization_model(Some(summary_model.clone()), cx)
    });

    thread.update(cx, |thread, cx| thread.generate_title(cx));
    cx.run_until_parked();

    let summary_request = fake.pending_completions_for(&summary_model).pop().unwrap();
    fake.send_error(
        &summary_model,
        &summary_request,
        LanguageModelCompletionError::from_http_status(
            language_model::LanguageModelProviderName::new("test"),
            gpui::http_client::StatusCode::INTERNAL_SERVER_ERROR,
            "Internal server error".to_string(),
            None,
        ),
    );
    fake.end_stream(&summary_model, &summary_request);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.title(), None);
        assert!(thread.has_failed_title_generation());
        assert!(
            thread
                .title_generation_error()
                .is_some_and(|error| error.contains("Internal server error"))
        );
        assert!(!thread.is_generating_title());
    });

    thread.update(cx, |thread, cx| {
        thread.generate_title(cx);
    });
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        assert!(!thread.has_failed_title_generation());
        assert_eq!(thread.title_generation_error(), None);
        assert!(thread.is_generating_title());
    });

    let summary_request = fake.pending_completions_for(&summary_model).pop().unwrap();
    fake.send_text(&summary_model, &summary_request, "Retried title");
    fake.end_stream(&summary_model, &summary_request);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.title(), Some("Retried title".into()));
        assert!(!thread.has_failed_title_generation());
        assert_eq!(thread.title_generation_error(), None);
        assert!(!thread.is_generating_title());
    });
}

#[gpui::test]
async fn test_building_request_with_pending_tools(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let _events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(ToolRequiringPermission);
            thread.add_tool(EchoTool);
            thread.send(ClientUserMessageId::new(), ["Hey!"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let permission_tool_use = LanguageModelToolUse {
        id: "tool_id_1".into(),
        name: ToolRequiringPermission::NAME.into(),
        raw_input: "{}".into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({})),
        is_input_complete: true,
        thought_signature: None,
    };
    let echo_tool_use = LanguageModelToolUse {
        id: "tool_id_2".into(),
        name: EchoTool::NAME.into(),
        raw_input: json!({"text": "test"}).to_string(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "test"})),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_text(&model, "Hi!");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(permission_tool_use),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(echo_tool_use.clone()),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Ensure pending tools are skipped when building a request.
    let request = thread
        .update(cx, |thread, cx| {
            thread.build_completion_request(CompletionIntent::ToolResults, cx)
        })
        .unwrap();
    assert_eq!(
        request.messages[1..],
        vec![
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec!["Hey!".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec![
                    MessageContent::Text("Hi!".into()),
                    MessageContent::ToolUse(echo_tool_use.clone())
                ],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec![MessageContent::ToolResult(LanguageModelToolResult {
                    tool_use_id: echo_tool_use.id.clone(),
                    tool_name: echo_tool_use.name,
                    is_error: false,
                    content: vec!["test".into()],
                    output: Some("test".into())
                })],
                cache: true,
                reasoning_details: None,
            },
        ],
    );
}

#[gpui::test]
async fn test_agent_connection(cx: &mut TestAppContext) {
    cx.update(settings::init);
    let templates = Templates::new();
    let fake_fs = fs::FakeFs::new(cx.background_executor.clone());

    // Initialize language model system with test provider
    cx.update(|cx| {
        <dyn fs::Fs>::set_global(fake_fs.clone(), cx);
        gpui_tokio::init(cx);

        let http_client = FakeHttpClient::with_404_response();
        let clock = Arc::new(clock::FakeSystemClock::new());
        let client = Client::new(clock, http_client, cx);
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        language_model::init(cx);
        RefreshLlmTokenListener::register(client.clone(), user_store.clone(), cx);
        language_models::init(user_store, client.clone(), cx);
    });
    let fake = cx.update(LanguageModelRegistry::test);
    cx.executor().forbid_parking();

    // Create a project for new_thread
    fake_fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fake_fs.clone(), [Path::new("/test")], cx).await;
    let cwd = PathList::new(&[Path::new("/test")]);
    let thread_store = cx.new(|cx| ThreadStore::new(cx));

    // Create agent and connection
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store, templates.clone(), fake_fs.clone(), cx));
    let connection = NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone());

    // Create a thread using new_thread
    let connection_rc = Rc::new(connection.clone());
    let acp_thread = cx
        .update(|cx| connection_rc.new_session(project, cwd, cx))
        .await
        .expect("new_thread should succeed");

    // Get the session_id from the AcpThread
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());

    // Test model_selector returns Some
    let selector_opt = connection.model_selector(&session_id);
    assert!(
        selector_opt.is_some(),
        "agent should always support ModelSelector"
    );
    let selector = selector_opt.unwrap();

    // Test list_models
    let listed_models = cx
        .update(|cx| selector.list_models(cx))
        .await
        .expect("list_models should succeed");
    let AgentModelList::Grouped(listed_models) = listed_models else {
        panic!("Unexpected model list type");
    };
    assert!(!listed_models.is_empty(), "should have at least one model");
    assert_eq!(
        listed_models[&AgentModelGroupName("Fake".into())][0]
            .id
            .as_ref(),
        "fake/fake"
    );

    // Test selected_model returns the default
    let model = cx
        .update(|cx| selector.selected_model(cx))
        .await
        .expect("selected_model should succeed");
    let model = cx
        .update(|cx| agent.read(cx).models().model_from_id(&model.id))
        .unwrap();
    assert_eq!(model.id().0, "fake", "should return default model");

    let request = acp_thread.update(cx, |thread, cx| thread.send(vec!["abc".into()], cx));
    cx.run_until_parked();
    fake.send_last_text(&model, "def");
    cx.run_until_parked();
    acp_thread.read_with(cx, |thread, cx| {
        assert_eq!(
            thread.to_markdown(cx),
            indoc! {"
                ## User

                abc

                ## Assistant

                def

            "}
        )
    });

    // Test cancel
    cx.update(|cx| connection.cancel(&session_id, cx))
        .expect("cancellation succeeds");
    request.await.expect("prompt should fail gracefully");

    // Explicitly close the session and drop the ACP thread.
    drop(acp_thread);
    release_dropped_entities(cx);
    let result = cx
        .update(|cx| {
            connection
                .submit_native(session_id.clone(), Some(vec!["ghi".into()]), cx)
                .0
        })
        .await;
    assert_eq!(
        result.as_ref().unwrap_err().to_string(),
        "Session not found",
        "unexpected result: {:?}",
        result
    );
}

struct ReceiptMemory {
    result: std::sync::Mutex<Result<(), String>>,
}

impl crate::ThreadMemoryPort for ReceiptMemory {
    fn ingest_turn(
        &self,
        _record: crate::ThreadTurnRecord,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>> {
        let result = self.result.lock().expect("result").clone();
        Box::pin(async move { result })
    }
}

/// expect: "Automatic turn-memory success and failure update the existing ACP provenance entry"
#[gpui::test]
async fn automatic_turn_memory_receipt_updates_acp_provenance(cx: &mut TestAppContext) {
    cx.update(settings::init);
    let templates = Templates::new();
    let fake_fs = fs::FakeFs::new(cx.background_executor.clone());
    cx.update(|cx| {
        <dyn fs::Fs>::set_global(fake_fs.clone(), cx);
        gpui_tokio::init(cx);
        let http_client = FakeHttpClient::with_404_response();
        let clock = Arc::new(clock::FakeSystemClock::new());
        let client = Client::new(clock, http_client, cx);
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        language_model::init(cx);
        RefreshLlmTokenListener::register(client.clone(), user_store.clone(), cx);
        language_models::init(user_store, client.clone(), cx);
    });
    let fake = cx.update(LanguageModelRegistry::test);
    cx.executor().forbid_parking();
    fake_fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fake_fs.clone(), [Path::new("/test")], cx).await;
    let cwd = PathList::new(&[Path::new("/test")]);
    let thread_store = cx.new(|cx| ThreadStore::new(cx));
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store, templates.clone(), fake_fs.clone(), cx));
    let connection = NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone());
    let connection_rc = Rc::new(connection.clone());
    let acp_thread = cx
        .update(|cx| connection_rc.new_session(project, cwd, cx))
        .await
        .expect("new session");
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
    let selector = connection.model_selector(&session_id).expect("selector");
    let model = cx
        .update(|cx| selector.selected_model(cx))
        .await
        .expect("model");
    let model = cx
        .update(|cx| agent.read(cx).models().model_from_id(&model.id))
        .expect("resolved model");

    let memory = Arc::new(ReceiptMemory {
        result: std::sync::Mutex::new(Ok(())),
    });
    let _memory_guard = crate::scoped_test_memory_port(memory.clone());

    let first = acp_thread.update(cx, |thread, cx| thread.send(vec!["first".into()], cx));
    cx.run_until_parked();
    fake.send_last_text(&model, "first answer");
    fake.end_last(&model);
    cx.run_until_parked();
    first.await.expect("first turn");
    cx.run_until_parked();

    let first_provenance = acp_thread.read_with(cx, |thread, _| {
        thread.entries().iter().rev().find_map(|entry| match entry {
            acp_thread::AgentThreadEntry::AssistantMessage(message) => message.provenance.clone(),
            _ => None,
        })
    });
    let first_provenance = first_provenance.expect("first assistant provenance");
    assert_eq!(
        first_provenance.memory_status.as_deref(),
        Some("turn_memory=saved")
    );
    assert!(
        !first_provenance
            .summary_text()
            .contains("turn_memory=failed"),
        "success stays a provenance update, not a failure notice"
    );

    *memory.result.lock().expect("result") = Err("disk full".to_string());
    let second = acp_thread.update(cx, |thread, cx| thread.send(vec!["second".into()], cx));
    cx.run_until_parked();
    fake.send_last_text(&model, "second answer");
    fake.end_last(&model);
    cx.run_until_parked();
    second.await.expect("second turn");
    cx.run_until_parked();

    let (second_provenance, assistant_messages) = acp_thread.read_with(cx, |thread, _| {
        let provenance = thread.entries().iter().rev().find_map(|entry| match entry {
            acp_thread::AgentThreadEntry::AssistantMessage(message) => message.provenance.clone(),
            _ => None,
        });
        let assistant_messages = thread
            .entries()
            .iter()
            .filter(|entry| matches!(entry, acp_thread::AgentThreadEntry::AssistantMessage(_)))
            .count();
        (provenance, assistant_messages)
    });
    let second_provenance = second_provenance.expect("second assistant provenance");
    assert_eq!(
        second_provenance.memory_status.as_deref(),
        Some("turn_memory=failed (disk full)")
    );
    assert_eq!(
        assistant_messages, 2,
        "the receipt must not append an AgentText message"
    );
}

#[gpui::test]
async fn test_tool_updates_to_completion(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        thread,
        fake,
        ..
    } = setup(cx, TestModel::Fake).await;
    thread.update(cx, |thread, _cx| thread.add_tool(EchoTool));

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Echo something"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Simulate streaming partial input.
    let input = json!({});
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "1".into(),
            name: EchoTool::NAME.into(),
            raw_input: input.to_string(),
            input: language_model::LanguageModelToolUseInput::Json(input),
            is_input_complete: false,
            thought_signature: None,
        }),
    );

    // Input streaming completed
    let input = json!({ "text": "Hello!" });
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "1".into(),
            name: "echo".into(),
            raw_input: input.to_string(),
            input: language_model::LanguageModelToolUseInput::Json(input),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // User message is index 0, so the tool call is scoped to index 1 (see
    // `scoped_tool_call_id`).
    let tool_call_id = scoped_tool_call_id(1, &"1".into());

    let tool_call = expect_tool_call(&mut events).await;
    assert_eq!(
        tool_call,
        acp_v2::ToolCallUpdate::new(tool_call_id.clone())
            .title("Echo")
            .name("echo")
            .kind(acp_v2::ToolKind::Other)
            .status(acp_v2::ToolCallStatus::Pending)
            .raw_input(json!({}))
    );
    let update = expect_tool_call_update_fields(&mut events).await;
    assert_eq!(
        update,
        acp_v2::ToolCallUpdate::new(tool_call_id.clone())
            .title("Echo")
            .kind(acp_v2::ToolKind::Other)
            .raw_input(json!({ "text": "Hello!"}))
    );
    let update = expect_tool_call_update_fields(&mut events).await;
    assert_eq!(
        update,
        acp_v2::ToolCallUpdate::new(tool_call_id.clone())
            .status(acp_v2::ToolCallStatus::InProgress)
    );
    let update = expect_tool_call_update_fields(&mut events).await;
    assert_eq!(
        update,
        acp_v2::ToolCallUpdate::new(tool_call_id)
            .status(acp_v2::ToolCallStatus::Completed)
            .raw_output("Hello!")
    );
}

#[gpui::test]
async fn test_send_no_retry_on_success(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        thread,
        fake,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello!"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_text(&model, "Hey!");
    fake.end_last(&model);

    let mut retry_events = Vec::new();
    while let Some(Ok(event)) = events.next().await {
        match event {
            ThreadEvent::Retry(retry_status) => {
                retry_events.push(retry_status);
            }
            ThreadEvent::Stop(..) => break,
            _ => {}
        }
    }

    assert_eq!(retry_events.len(), 0);
    thread.read_with(cx, |thread, _cx| {
        assert_eq!(
            thread.to_markdown(),
            indoc! {"
                ## User

                Hello!

                ## Assistant

                Hey!
            "}
        )
    });
}

#[gpui::test]
async fn test_send_retry_on_error(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        thread,
        fake,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello!"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_text(&model, "Hey,");
    fake.send_last_error(
        &model,
        LanguageModelCompletionError::from_http_status(
            LanguageModelProviderName::new("Anthropic"),
            http_client::StatusCode::SERVICE_UNAVAILABLE,
            "Anthropic's API servers are overloaded right now".to_string(),
            Some(Duration::from_secs(3)),
        ),
    );
    fake.end_last(&model);

    cx.executor()
        .advance_clock(crate::maximum_retry_delay_with_jitter(Duration::from_secs(
            3,
        )));
    cx.run_until_parked();

    fake.send_last_text(&model, "there!");
    fake.end_last(&model);
    cx.run_until_parked();

    let mut retry_events = Vec::new();
    while let Some(Ok(event)) = events.next().await {
        match event {
            ThreadEvent::Retry(retry_status) => {
                retry_events.push(retry_status);
            }
            ThreadEvent::Stop(..) => break,
            _ => {}
        }
    }

    assert_eq!(retry_events.len(), 1);
    assert!(matches!(
        retry_events[0],
        acp_thread::RetryStatus { attempt: 1, .. }
    ));
    thread.read_with(cx, |thread, _cx| {
        assert_eq!(
            thread.to_markdown(),
            indoc! {"
                ## User

                Hello!

                ## Assistant

                Hey,

                [resume]

                ## Assistant

                there!
            "}
        )
    });
}

#[gpui::test]
async fn test_send_retry_finishes_tool_calls_on_error(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        thread,
        fake,
        ..
    } = setup(cx, TestModel::Fake).await;

    let events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(EchoTool);
            thread.send(ClientUserMessageId::new(), ["Call the echo tool!"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let tool_use_1 = LanguageModelToolUse {
        id: "tool_1".into(),
        name: EchoTool::NAME.into(),
        raw_input: json!({"text": "test"}).to_string(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "test"})),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(tool_use_1.clone()),
    );
    fake.send_last_error(
        &model,
        LanguageModelCompletionError::from_http_status(
            LanguageModelProviderName::new("Anthropic"),
            http_client::StatusCode::SERVICE_UNAVAILABLE,
            "Anthropic's API servers are overloaded right now".to_string(),
            Some(Duration::from_secs(3)),
        ),
    );
    fake.end_last(&model);

    cx.executor()
        .advance_clock(crate::maximum_retry_delay_with_jitter(Duration::from_secs(
            3,
        )));
    let completion = fake.pending_completions().pop().unwrap();
    assert_eq!(
        completion.messages[1..],
        vec![
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec!["Call the echo tool!".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec![language_model::MessageContent::ToolUse(tool_use_1.clone())],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec![language_model::MessageContent::ToolResult(
                    LanguageModelToolResult {
                        tool_use_id: tool_use_1.id.clone(),
                        tool_name: tool_use_1.name.clone(),
                        is_error: false,
                        content: vec!["test".into()],
                        output: Some("test".into())
                    }
                )],
                cache: true,
                reasoning_details: None,
            },
        ]
    );

    fake.send_last_text(&model, "Done");
    fake.end_last(&model);
    cx.run_until_parked();
    events.collect::<Vec<_>>().await;
    thread.read_with(cx, |thread, _cx| {
        assert_eq!(
            thread.last_received_or_pending_message().as_deref(),
            Some(&Message::Agent(AgentMessage {
                content: vec![AgentMessageContent::Text("Done".into())],
                tool_results: IndexMap::default(),
                reasoning_details: None,
            }))
        );
    })
}

#[gpui::test]
async fn test_send_max_retries_exceeded(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        thread,
        fake,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Hello!"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    for _ in 0..crate::thread::MAX_RETRY_ATTEMPTS + 1 {
        fake.send_last_error(
            &model,
            LanguageModelCompletionError::from_http_status(
                LanguageModelProviderName::new("Anthropic"),
                http_client::StatusCode::SERVICE_UNAVAILABLE,
                "Anthropic's API servers are overloaded right now".to_string(),
                Some(Duration::from_secs(3)),
            ),
        );
        fake.end_last(&model);
        cx.executor()
            .advance_clock(crate::maximum_retry_delay_with_jitter(Duration::from_secs(
                3,
            )));
        cx.run_until_parked();
    }

    let mut errors = Vec::new();
    let mut retry_events = Vec::new();
    while let Some(event) = events.next().await {
        match event {
            Ok(ThreadEvent::Retry(retry_status)) => {
                retry_events.push(retry_status);
            }
            Ok(ThreadEvent::Stop(..)) => break,
            Err(error) => errors.push(error),
            _ => {}
        }
    }

    assert_eq!(
        retry_events.len(),
        crate::thread::MAX_RETRY_ATTEMPTS as usize
    );
    for i in 0..crate::thread::MAX_RETRY_ATTEMPTS as usize {
        assert_eq!(retry_events[i].attempt, i + 1);
    }
    assert_eq!(errors.len(), 1);
    let error = errors[0]
        .downcast_ref::<LanguageModelCompletionError>()
        .unwrap();
    assert!(matches!(
        error,
        LanguageModelCompletionError::ProviderRejection {
            category: ProviderErrorCategory::Overloaded,
            ..
        }
    ));
}

async fn setup_streaming_tool_guard_test(
    cx: &mut TestAppContext,
) -> (
    Arc<FakeLanguageModelProvider>,
    LanguageModel,
    Entity<Thread>,
) {
    let fake = init_test(cx);
    always_allow_tools(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/test"),
        json!({
            "a.txt": "a",
            "b.txt": "b",
            "c.txt": "c",
            "d.txt": "d"
        }),
    )
    .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry = cx.new(|cx| ContextServerRegistry::new(context_server_store, cx));
    let model = fake.model("fake");
    let thread = cx.new(|cx| {
        Thread::new(
            project.clone(),
            project_context,
            context_server_registry,
            Templates::new(),
            Some(model.clone()),
            cx,
        )
    });
    let (action_log, language_registry) = thread.read_with(cx, |thread, cx| {
        (
            thread.action_log().clone(),
            thread.project.read(cx).languages().clone(),
        )
    });
    thread.update(cx, |thread, cx| {
        thread.add_tool(EditFileTool::new(
            project.clone(),
            cx.weak_entity(),
            action_log.clone(),
            language_registry.clone(),
        ));
        thread.add_tool(WriteFileTool::new(
            project,
            cx.weak_entity(),
            action_log,
            language_registry,
        ));
    });

    (fake, model, thread)
}

fn tool_result_for_call(
    cx: &mut TestAppContext,
    thread: &Entity<Thread>,
    tool_use_id: &language_model::LanguageModelToolUseId,
) -> Option<(bool, String)> {
    thread.read_with(cx, |thread, _| {
        let message = thread.find_agent_message_with_tool_use(tool_use_id)?;
        let result = message.tool_results.get(tool_use_id)?;
        Some((result.is_error, result.text_contents()))
    })
}

fn finish_tool_turn(
    cx: &mut TestAppContext,
    fake: &Arc<FakeLanguageModelProvider>,
    model: &LanguageModel,
) {
    fake.send_last_text(model, "Done");
    fake.end_last(model);
    cx.run_until_parked();
}

async fn run_streaming_tool_call(
    cx: &mut TestAppContext,
    fake: &Arc<FakeLanguageModelProvider>,
    model: &LanguageModel,
    thread: &Entity<Thread>,
    id: &str,
    tool_name: &'static str,
    final_input: serde_json::Value,
) -> (bool, String) {
    let tool_use_id: language_model::LanguageModelToolUseId = id.into();
    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["streaming tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let partial = LanguageModelToolUse {
        id: tool_use_id.clone(),
        name: tool_name.into(),
        raw_input: "{}".into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({})),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(model, LanguageModelCompletionEvent::ToolUse(partial));
    cx.run_until_parked();

    let full = LanguageModelToolUse {
        id: tool_use_id.clone(),
        name: tool_name.into(),
        raw_input: final_input.to_string(),
        input: language_model::LanguageModelToolUseInput::Json(final_input),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(model, LanguageModelCompletionEvent::ToolUse(full));
    fake.end_last(model);
    cx.run_until_parked();

    let result = tool_result_for_call(cx, thread, &tool_use_id)
        .expect("the streaming tool should have a tool result after its full input");
    finish_tool_turn(cx, fake, model);
    result
}

async fn run_nonstreaming_edit_call(
    cx: &mut TestAppContext,
    fake: &Arc<FakeLanguageModelProvider>,
    model: &LanguageModel,
    thread: &Entity<Thread>,
    id: &str,
    final_input: serde_json::Value,
) -> (bool, String) {
    let tool_use_id: language_model::LanguageModelToolUseId = id.into();
    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["complete edit"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let full = LanguageModelToolUse {
        id: tool_use_id.clone(),
        name: EditFileTool::NAME.into(),
        raw_input: final_input.to_string(),
        input: language_model::LanguageModelToolUseInput::Json(final_input),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(model, LanguageModelCompletionEvent::ToolUse(full));
    fake.end_last(model);
    cx.run_until_parked();

    let result = tool_result_for_call(cx, thread, &tool_use_id)
        .expect("the complete edit should have a tool result");
    finish_tool_turn(cx, fake, model);
    result
}

#[gpui::test]
async fn nonstreaming_edit_distinct_final_inputs_do_not_trigger_repetition_guard(
    cx: &mut TestAppContext,
) {
    let (fake, model, thread) = setup_streaming_tool_guard_test(cx).await;
    let cases = [
        ("complete_1", "test/a.txt", "a", "A"),
        ("complete_2", "test/b.txt", "b", "B"),
        ("complete_3", "test/c.txt", "c", "C"),
        ("complete_4", "test/d.txt", "d", "D"),
    ];

    for (id, path, old_text, new_text) in cases {
        let input = json!({
            "path": path,
            "edits": [{"old_text": old_text, "new_text": new_text}]
        });
        let (is_error, result) =
            run_nonstreaming_edit_call(cx, &fake, &model, &thread, id, input).await;
        assert!(
            !is_error,
            "{id} should succeed with a distinct complete input, got: {result}"
        );
        assert!(
            !result.contains("exact same input") && !result.contains("REFUSED"),
            "{id} has a distinct complete path and payload, so the repetition guard must not fire: {result}"
        );
    }
}

#[gpui::test]
async fn streaming_edit_distinct_final_inputs_do_not_trigger_repetition_guard(
    cx: &mut TestAppContext,
) {
    let (fake, model, thread) = setup_streaming_tool_guard_test(cx).await;
    let cases = [
        ("call_1", "test/a.txt", "a", "A"),
        ("call_2", "test/b.txt", "b", "B"),
        ("call_3", "test/c.txt", "c", "C"),
        ("call_4", "test/d.txt", "d", "D"),
    ];

    for (id, path, old_text, new_text) in cases {
        let input = json!({
            "path": path,
            "edits": [{"old_text": old_text, "new_text": new_text}]
        });
        let (is_error, result) =
            run_streaming_tool_call(cx, &fake, &model, &thread, id, EditFileTool::NAME, input)
                .await;
        assert!(
            !is_error,
            "{id} should succeed with a distinct final input, got: {result}"
        );
        assert!(
            !result.contains("exact same input") && !result.contains("REFUSED"),
            "{id} has a distinct final path and payload, so the repetition guard must not fire: {result}"
        );
    }
}

#[gpui::test]
async fn streaming_write_distinct_final_inputs_do_not_trigger_repetition_guard(
    cx: &mut TestAppContext,
) {
    let (fake, model, thread) = setup_streaming_tool_guard_test(cx).await;
    let cases = [
        ("write_1", "test/a.txt", "alpha"),
        ("write_2", "test/b.txt", "beta"),
        ("write_3", "test/c.txt", "gamma"),
        ("write_4", "test/d.txt", "delta"),
    ];

    for (id, path, content) in cases {
        let input = json!({"path": path, "content": content});
        let (is_error, result) =
            run_streaming_tool_call(cx, &fake, &model, &thread, id, WriteFileTool::NAME, input)
                .await;
        assert!(
            !is_error,
            "{id} should succeed with a distinct final path and content, got: {result}"
        );
        assert!(
            !result.contains("exact same input") && !result.contains("REFUSED"),
            "{id} has a distinct final path and content, so the repetition guard must not fire: {result}"
        );
    }
}

#[gpui::test]
async fn streaming_edit_identical_final_inputs_keep_repetition_guard(cx: &mut TestAppContext) {
    let (fake, model, thread) = setup_streaming_tool_guard_test(cx).await;
    let input = json!({
        "path": "test/a.txt",
        "edits": [{"old_text": "a", "new_text": "a"}]
    });
    let mut results = Vec::new();
    for index in 1..=6 {
        let id = format!("identical_{index}");
        results.push(
            run_streaming_tool_call(
                cx,
                &fake,
                &model,
                &thread,
                &id,
                EditFileTool::NAME,
                input.clone(),
            )
            .await,
        );
    }

    for (index, (_, result)) in results.iter().enumerate().take(3) {
        assert!(
            !result.contains("exact same input"),
            "call {} is below the warning threshold: {result}",
            index + 1
        );
    }
    assert!(
        results[3].1.contains("exact same input 3 turns in a row"),
        "the fourth identical call should hint at three prior successes: {}",
        results[3].1
    );
    assert!(
        results[4].1.contains("exact same input 4 turns in a row"),
        "the fifth identical call should hint at four prior successes: {}",
        results[4].1
    );
    assert!(
        results[5].0 && results[5].1.contains("REFUSED"),
        "the sixth identical call should be refused at five prior successes: {}",
        results[5].1
    );
}

fn streaming_retry_state_counts(
    cx: &mut TestAppContext,
    thread: &Entity<Thread>,
) -> (usize, usize) {
    thread.read_with(cx, |thread, _| {
        let turn = thread
            .running_turn
            .as_ref()
            .expect("the provider stream should still own an active turn");
        let state = turn.streaming_retry_state.borrow();
        let pending = state
            .values()
            .filter(|state| {
                matches!(
                    state,
                    crate::thread::StreamingToolRetry::Ready { .. }
                        | crate::thread::StreamingToolRetry::Rejected(_)
                )
            })
            .count();
        (pending, state.len())
    })
}

#[gpui::test]
async fn streaming_full_input_after_early_completion_leaves_no_retry_state(
    cx: &mut TestAppContext,
) {
    let (fake, model, thread) = setup_streaming_tool_guard_test(cx).await;
    thread.update(cx, |thread, cx| {
        let profile_id = AgentSettings::get_global(cx).default_profile.clone();
        let mut settings = AgentSettings::get_global(cx).clone();
        let profile = settings
            .profiles
            .get_mut(&profile_id)
            .expect("the active profile should exist");
        profile.tools.insert(EarlyCompletionTool::NAME.into(), true);
        AgentSettings::override_global(settings, cx);
        thread.add_tool(EarlyCompletionTool);
        thread.refresh_turn_tools(cx);
    });

    let tool_use_id: language_model::LanguageModelToolUseId = "early_stream".into();
    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["early streaming tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let partial = LanguageModelToolUse {
        id: tool_use_id.clone(),
        name: EarlyCompletionTool::NAME.into(),
        raw_input: json!({"text": "partial"}).to_string(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "partial"})),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(&model, LanguageModelCompletionEvent::ToolUse(partial));
    cx.run_until_parked();

    // A successful early result does not stop the provider stream. Final input
    // can therefore arrive after the tool and its AfterTool hooks have finished.
    let full = LanguageModelToolUse {
        id: tool_use_id.clone(),
        name: EarlyCompletionTool::NAME.into(),
        raw_input: json!({"text": "final"}).to_string(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "final"})),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(&model, LanguageModelCompletionEvent::ToolUse(full));
    cx.run_until_parked();

    let (pending, _) = streaming_retry_state_counts(cx, &thread);
    assert_eq!(
        pending, 0,
        "late final input must not create a new pre-execution decision"
    );

    let duplicate_partial = LanguageModelToolUse {
        id: tool_use_id.clone(),
        name: EarlyCompletionTool::NAME.into(),
        raw_input: json!({"text": "duplicate"}).to_string(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "duplicate"})),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(duplicate_partial),
    );
    cx.run_until_parked();
    let restarted = thread.read_with(cx, |thread, _| {
        thread
            .running_turn
            .as_ref()
            .expect("the provider stream should still own an active turn")
            .streaming_tool_inputs
            .contains_key(&tool_use_id)
    });
    assert!(
        !restarted,
        "a finalized call must not restart on a duplicate partial event"
    );

    fake.end_last(&model);
    cx.run_until_parked();

    let (is_error, result) = tool_result_for_call(cx, &thread, &tool_use_id)
        .expect("the early-completion tool should finish on partial input");
    assert!(!is_error, "{result}");
    assert_eq!(result, "early");

    let (_, retained) = streaming_retry_state_counts(cx, &thread);
    finish_tool_turn(cx, &fake, &model);
    assert_eq!(
        retained, 0,
        "result publication must clear the completed-call tombstone"
    );

    let reuse_input = json!({
        "path": "test/a.txt",
        "edits": [{"old_text": "a", "new_text": "A"}]
    });
    let (is_error, result) = run_streaming_tool_call(
        cx,
        &fake,
        &model,
        &thread,
        "early_stream",
        EditFileTool::NAME,
        reuse_input,
    )
    .await;
    assert!(
        !is_error,
        "a published tool-use ID must be reusable by a later distinct call: {result}"
    );
    assert!(
        !result.contains("exact same input") && !result.contains("REFUSED"),
        "ID reuse after publication is a distinct call, not a repeated finalized call: {result}"
    );
}

#[gpui::test]
async fn test_streaming_tool_completes_when_llm_stream_ends_without_final_input(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(StreamingEchoTool::new());
    });

    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(
                ClientUserMessageId::new(),
                ["Use the streaming_echo tool"],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();

    // Send a partial tool use (is_input_complete = false), simulating the LLM
    // streaming input for a tool.
    let tool_use = LanguageModelToolUse {
        id: "tool_1".into(),
        name: "streaming_echo".into(),
        raw_input: r#"{"text": "partial"}"#.into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "partial"})),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(tool_use.clone()),
    );
    cx.run_until_parked();

    // Send a stream error WITHOUT ever sending is_input_complete = true.
    // Before the fix, this would deadlock: the tool waits for more partials
    // (or cancellation), the turn loop waits for the tool, and the sender
    // keeping the channel open lives inside RunningTurn.
    fake.send_last_error(
        &model,
        LanguageModelCompletionError::from_http_status(
            language_model::LanguageModelProviderName::new("test"),
            http_client::StatusCode::INTERNAL_SERVER_ERROR,
            "Internal server error".to_string(),
            None,
        ),
    );
    fake.end_last(&model);

    // Advance past the retry delay so the turn loop retries.
    cx.executor()
        .advance_clock(crate::maximum_retry_delay_with_jitter(Duration::from_secs(
            5,
        )));
    cx.run_until_parked();

    // The retry request should contain the streaming tool's error result,
    // proving the tool terminated and its result was forwarded.
    let completion = fake.pending_completions().pop().expect("No running turn");
    assert_eq!(
        completion.messages[1..],
        vec![
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec!["Use the streaming_echo tool".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec![language_model::MessageContent::ToolUse(tool_use.clone())],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec![language_model::MessageContent::ToolResult(
                    LanguageModelToolResult {
                        tool_use_id: tool_use.id.clone(),
                        tool_name: tool_use.name,
                        is_error: true,
                        content: vec!["tool input was not fully received".into(),],
                        output: Some("tool input was not fully received".into()),
                    }
                )],
                cache: true,
                reasoning_details: None,
            },
        ]
    );

    // Finish the retry round so the turn completes cleanly.
    fake.send_last_text(&model, "Done");
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _cx| {
        assert!(
            thread.is_turn_complete(),
            "Thread should not be stuck; the turn should have completed",
        );
    });
}

#[gpui::test]
async fn test_non_streaming_tool_partial_input_then_max_tokens_gets_canceled_message(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        fake,
        model,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Use the echo tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Send a partial tool use (is_input_complete = false) for a non-streaming
    // tool (EchoTool does not override supports_input_streaming). The handler
    // returns None — no tool starts, but the partial tool_use is stored in the
    // pending message.
    let tool_use = LanguageModelToolUse {
        id: "tool_1".into(),
        name: EchoTool::NAME.into(),
        raw_input: r#"{"text": "partia"#.into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "partia"})),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(tool_use.clone()),
    );
    cx.run_until_parked();

    // End the stream with MaxTokens WITHOUT ever sending is_input_complete = true.
    // This simulates the model hitting the output token limit mid-tool-call.
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::MaxTokens),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // MaxTokens is not retryable (retry_strategy_for returns None for it),
    // so the turn should end immediately.
    thread.read_with(cx, |thread, _cx| {
        assert!(
            thread.is_turn_complete(),
            "MaxTokens should end the turn without retrying",
        );
    });

    // The partial tool_use should have been flushed with a tool result.
    // Currently this is TOOL_CANCELED_MESSAGE ("Tool canceled by user"),
    // which is misleading — the user didn't cancel; the stream truncated.
    // This test pins the current behavior so a future fix that distinguishes
    // stream-truncation from user-cancellation must update this assertion.
    thread.update(cx, |thread, _cx| {
        let message = thread.last_received_or_pending_message().unwrap();
        let agent_message = message.as_agent_message().unwrap();

        let tool_result = agent_message
            .tool_results
            .get(&tool_use.id)
            .expect("partial tool_use should have a flushed tool result");
        assert!(
            tool_result.is_error,
            "the flushed result for a stream-truncated partial tool_use should be an error",
        );
        let content_text = tool_result.text_contents();
        assert_eq!(
            content_text, "Tool call was interrupted because the model's output reached the token limit before completing the tool input. Try again with a shorter or simpler tool call.",
            "MaxTokens-truncated partial tool_use should get the truncation-specific message, \
             not the generic TOOL_CANCELED_MESSAGE (which means the user stopped the turn).",
        );
    });
}

#[gpui::test]
async fn test_empty_completion_ends_turn_without_agent_message(cx: &mut TestAppContext) {
    // BH-003: a provider stream that ends with no content and no tool calls is
    // a provider failure, not a normal end turn. The turn retries once, then
    // fails with a visible error.
    init_test(cx);

    let ThreadTest {
        fake,
        model,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Do something"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _cx| {
        assert!(
            !thread.is_turn_complete(),
            "the first empty completion schedules one retry"
        );
    });

    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _cx| {
        assert!(
            thread.is_turn_complete(),
            "the retry's empty completion fails the turn"
        );
        assert_eq!(
            thread
                .messages
                .iter()
                .filter(|message| matches!(message.as_ref(), Message::Agent(_)))
                .count(),
            0,
            "empty completions still produce no agent message"
        );
    });

    let errors: Vec<String> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Err(error) => Some(error.to_string()),
            _ => None,
        })
        .collect();
    assert!(
        errors
            .iter()
            .any(|error| error.contains("ended unexpectedly")),
        "the empty completion must surface a visible error, got: {errors:?}"
    );
}

#[gpui::test]
async fn test_non_streaming_tool_partial_input_then_clean_eof_gets_user_canceled_message(
    cx: &mut TestAppContext,
) {
    // BH-004: a provider stream that ends cleanly mid-tool-call (no error,
    // no Stop event) must be attributed to the stream ending, not to the user.
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        fake,
        model,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(EchoTool);
    });

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Use the echo tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let tool_use = LanguageModelToolUse {
        id: "tool_1".into(),
        name: EchoTool::NAME.into(),
        raw_input: r#"{"text": "partia"#.into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "partia"})),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(tool_use.clone()),
    );
    cx.run_until_parked();

    // Clean EOF: no Stop event, no error.
    fake.end_last(&model);
    cx.run_until_parked();

    thread.update(cx, |thread, _cx| {
        let message = thread.last_received_or_pending_message().unwrap();
        let agent_message = message.as_agent_message().unwrap();
        let tool_result = agent_message
            .tool_results
            .get(&tool_use.id)
            .expect("partial tool_use should have a flushed tool result");
        assert!(tool_result.is_error);
        assert_eq!(
            tool_result.text_contents(),
            "Tool call was interrupted because the provider's response stream ended before the tool input was complete; the call did not run. The user canceled nothing. Re-issue the tool call.",
            "clean EOF mid-tool-call must be attributed to the stream ending, not the user"
        );
    });

    let stop_reasons: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Ok(ThreadEvent::Stop(reason)) => Some(reason),
            _ => None,
        })
        .collect();
    assert_eq!(
        stop_reasons,
        vec![acp_v2::StopReason::EndTurn],
        "the stream-ended turn still terminates; the model-facing cause is the fix"
    );
}

#[gpui::test]
async fn test_non_streaming_tool_partial_input_then_retryable_error_flushes_provider_stream_failed_message(
    cx: &mut TestAppContext,
) {
    // When the stream ends with a retryable error after a partial non-streaming
    // tool_use, flush_pending_message fires before the retry and inserts a
    // provider-stream-failure result. The model must not read this as user
    // cancellation or as a truncation of its own output.
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        fake,
        model,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(EchoTool);
    });

    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Use the echo tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Send a partial tool use (is_input_complete = false) for a non-streaming
    // tool. No tool starts; the partial is stored in the pending message.
    let tool_use = LanguageModelToolUse {
        id: "tool_1".into(),
        name: EchoTool::NAME.into(),
        raw_input: r#"{"text": "partia"#.into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "partia"})),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(&model, LanguageModelCompletionEvent::ToolUse(tool_use));
    cx.run_until_parked();

    // End the stream with a retryable error (internal server error).
    fake.send_last_error(
        &model,
        LanguageModelCompletionError::from_http_status(
            language_model::LanguageModelProviderName::new("test"),
            http_client::StatusCode::INTERNAL_SERVER_ERROR,
            "Internal server error".to_string(),
            None,
        ),
    );
    fake.end_last(&model);

    // Advance past the retry delay so the turn loop retries.
    // The retry uses exponential_backoff(1) = 5s + jitter (up to 10% = 0.5s).
    // Advance by 6s to clear the jitter window.
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();

    // The retry request should contain the partial tool_use with a flushed
    // tool result naming the provider stream failure (not user cancellation,
    // and not output truncation).
    let completion = fake
        .pending_completions()
        .pop()
        .expect("No running turn after retry");

    // Find the tool result in the retry request messages.
    let tool_result_message = completion
        .messages
        .iter()
        .rev()
        .find_map(|msg| {
            if msg.role != Role::User {
                return None;
            }
            msg.content.iter().find_map(|content| match content {
                MessageContent::ToolResult(result) => Some(result),
                _ => None,
            })
        })
        .expect("retry request should contain a tool result");

    assert!(
        tool_result_message.is_error,
        "flushed partial tool_use result should be an error",
    );
    let content_text: String = tool_result_message
        .content
        .iter()
        .map(|c| match c {
            LanguageModelToolResultContent::Text(t) => t.to_string(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(
        content_text,
        "Tool call was interrupted because the provider's response stream failed before the tool input was complete; the call did not run. The user canceled nothing. Re-issue the tool call.",
        "retryable error after partial non-streaming tool_use should name the provider \
         stream failure, not user cancellation or output truncation",
    );

    // Finish the retry round so the turn completes cleanly.
    fake.send_last_text(&model, "Done");
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _cx| {
        assert!(
            thread.is_turn_complete(),
            "Thread should not be stuck; the turn should have completed",
        );
    });
}

#[gpui::test]
async fn test_streaming_tool_json_parse_error_is_forwarded_to_running_tool(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(StreamingJsonErrorContextTool);
    });

    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(
                ClientUserMessageId::new(),
                ["Use the streaming_json_error_context tool"],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();

    let tool_use = LanguageModelToolUse {
        id: "tool_1".into(),
        name: StreamingJsonErrorContextTool::NAME.into(),
        raw_input: r#"{"text": "partial"#.into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({"text": "partial"})),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(&model, LanguageModelCompletionEvent::ToolUse(tool_use));
    cx.run_until_parked();

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUseJsonParseError {
            id: "tool_1".into(),
            tool_name: StreamingJsonErrorContextTool::NAME.into(),
            raw_input: r#"{"text": "partial"#.into(),
            json_parse_error: "EOF while parsing a string at line 1 column 17".into(),
        },
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::ToolUse),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().expect("No running turn");

    let tool_results: Vec<_> = completion
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|content| match content {
            MessageContent::ToolResult(result)
                if result.tool_use_id == language_model::LanguageModelToolUseId::from("tool_1") =>
            {
                Some(result)
            }
            _ => None,
        })
        .collect();

    assert_eq!(
        tool_results.len(),
        1,
        "Expected exactly 1 tool result for tool_1, got {}: {:#?}",
        tool_results.len(),
        tool_results
    );

    let result = tool_results[0];
    assert!(result.is_error);
    let content_text = result.text_contents();
    assert!(
        content_text.contains("Saw partial text 'partial' before invalid JSON"),
        "Expected tool-enriched partial context, got: {content_text}"
    );
    assert!(
        content_text.contains(
            "Tool call arguments were cut off mid-JSON (EOF while parsing a string at line 1 column 17)",
        ),
        "Expected forwarded EOF-cut guidance naming the parse error, got: {content_text}"
    );
    assert!(
        content_text.contains("Resend the whole call with a shorter payload"),
        "Expected the EOF-cut remedy, got: {content_text}"
    );
    assert!(
        !content_text.contains("tool input was not fully received"),
        "Should not contain orphaned sender error, got: {content_text}"
    );

    fake.send_last_text(&model, "Done");
    fake.end_last(&model);
    cx.run_until_parked();

    thread.read_with(cx, |thread, _cx| {
        assert!(
            thread.is_turn_complete(),
            "Thread should not be stuck; the turn should have completed",
        );
    });
}

/// Filters out the stop events for asserting against in tests
fn stop_events(result_events: Vec<Result<ThreadEvent>>) -> Vec<acp_v2::StopReason> {
    result_events
        .into_iter()
        .filter_map(|event| match event.unwrap() {
            ThreadEvent::Stop(stop_reason) => Some(stop_reason),
            _ => None,
        })
        .collect()
}

/// A minimal MCP tool declaration for the surface-pinning tests below —
/// the tool's name is the load-bearing part; the schema is the empty
/// object schema the sanitized-names test uses.
fn plain_mcp_tool(name: &str) -> context_server::types::Tool {
    context_server::types::Tool {
        name: name.into(),
        title: None,
        description: None,
        input_schema: json!({"type": "object", "properties": {}}),
        output_schema: None,
        annotations: None,
    }
}

/// Override the settings file so the `test` profile enables every
/// context-server tool and tool-permission prompts default to allow —
/// the MCP-surface pins below assert on the tool list the model sees.
/// The profile enables no built-in tools, so the completion's tool list
/// contains only the fake MCP servers' tools.
async fn enable_all_context_servers_profile(fs: &Arc<FakeFs>, cx: &mut TestAppContext) {
    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "tool_permissions": { "default": "allow" },
                "profiles": {
                    "test": {
                        "name": "Test Profile",
                        "enable_all_context_servers": true,
                        "tools": {}
                    }
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();
}

/// The D100/M5 perimeter tests' shared preamble: a fake-model thread
/// test with every context-server profile enabled and the test profile
/// armed — destructure the fields your test consumes.
async fn setup_thread_test_with_test_profile(cx: &mut TestAppContext) -> ThreadTest {
    let test = setup(cx, TestModel::Fake).await;
    enable_all_context_servers_profile(&test.fs, cx).await;
    test.thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });
    test
}

/// Steer and ordinary threads retain the full cross-domain MCP surface: tools
/// from independently registered servers are presented together.
#[gpui::test]
async fn test_context_server_tools_remain_cross_domain(cx: &mut TestAppContext) {
    let ThreadTest {
        fake,
        model,
        thread,
        context_server_store,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;
    enable_all_context_servers_profile(&fs, cx).await;
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });

    let _scoped_calls = setup_context_server(
        "scoped_server",
        vec![plain_mcp_tool("in_scope_tool")],
        &context_server_store,
        cx,
    );
    let _other_calls = setup_context_server(
        "other_server",
        vec![plain_mcp_tool("out_of_scope_tool")],
        &context_server_store,
        cx,
    );

    // Both independently registered servers' tools surface together.
    thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["list tools"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("completion after unscoped send");
    let names = tool_names_for_completion(&completion);
    assert!(
        names.contains(&"in_scope_tool".to_string()),
        "unscoped thread must see the scoped server's tool: {names:?}"
    );
    assert!(
        names.contains(&"out_of_scope_tool".to_string()),
        "unscoped thread must see the other server's tool: {names:?}"
    );
    fake.end_last(&model);
}

/// zed-kask: D100 (operator ruling 2026-11-05) — the private-thread tool
/// perimeter: a privacy-marked thread refuses the tool surface of servers
/// whose assisting inference cannot run locally (the media server by
/// default) — its tools never enter the offered list — while every other
/// server's tools remain available. Unmarking restores the full surface.
/// Pinned end-to-end through the turn's offered tool names.
#[gpui::test]
async fn media_server_tools_are_absent_on_private_threads(cx: &mut TestAppContext) {
    let ThreadTest {
        thread,
        context_server_store,
        ..
    } = setup_thread_test_with_test_profile(cx).await;

    // A local provider serves this test's thread, so the marked thread
    // keeps its model and turns actually run (the request-gate semantics
    // are pinned separately in thread.rs).
    let fake = register_local_fake_provider(cx);
    let model = fake.model("fake");
    thread.update(cx, |thread, cx| thread.set_model(model.clone(), cx));

    let _media_calls = setup_context_server(
        "media",
        vec![plain_mcp_tool("media_analyze")],
        &context_server_store,
        cx,
    );
    let _other_calls = setup_context_server(
        "research",
        vec![plain_mcp_tool("research_tool")],
        &context_server_store,
        cx,
    );

    // Unmarked: both tools are offered before the thread is privacy-marked.
    thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["list tools"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("unmarked-thread completion");
    let names = tool_names_for_completion(&completion);
    assert!(
        names.contains(&"media_analyze".to_string()),
        "an unmarked thread offers the media server's tool: {names:?}"
    );
    assert!(
        names.contains(&"research_tool".to_string()),
        "an unmarked thread offers the research server's tool: {names:?}"
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Marked: media, research, and external ContextServerStore servers are
    // refused on D100 private threads (S113-F01/F02).
    thread.update(cx, |thread, cx| {
        thread.set_private_inference(true, cx);
        thread
            .send(ClientUserMessageId::new(), ["list tools"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("marked-thread completion");
    let names = tool_names_for_completion(&completion);
    assert!(
        !names.contains(&"media_analyze".to_string()),
        "a private thread never offers the media server's tool: {names:?}"
    );
    assert!(
        !names.contains(&"research_tool".to_string()),
        "a private thread never offers the research/external server's tool: {names:?}"
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Monotonic D100 latch (S109-F01): once private turns exist, downgrading
    // `true -> false` is refused and the thread stays private.
    thread.update(cx, |thread, cx| {
        thread.set_private_inference(false, cx);
        assert!(
            thread.is_private_inference(),
            "monotonic D100 latch must refuse true -> false after private history"
        );
    });
}

/// zed-kask: D107 — the reported bug's request shape. A local model with a
/// small context window (a private thread on a 15 GiB CPU-only laptop) is
/// sent the compact system prompt and only the file and search tools; a
/// local model with a large window, and a small model that is not local,
/// keep the full prompt and the full tool surface.
#[gpui::test]
async fn small_local_model_gets_the_compact_prompt_and_tools(cx: &mut TestAppContext) {
    let public = init_test(cx);
    let local = register_local_fake_provider(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));

    let small_local = local.update_model("small", |model| {
        model.max_token_count = 4_096;
        model.max_input_tokens = 4_096;
    });
    let boundary_local = local.update_model("boundary", |model| {
        model.max_token_count = crate::thread::COMPACT_PROFILE_MAX_CONTEXT;
        model.max_input_tokens = crate::thread::COMPACT_PROFILE_MAX_CONTEXT;
    });
    let small_public = public.update_model("small-public", |model| {
        model.max_token_count = 4_096;
        model.max_input_tokens = 4_096;
    });
    assert!(cx.update(|cx| crate::thread::uses_compact_profile(&small_local, cx)));
    assert!(
        !cx.update(|cx| crate::thread::uses_compact_profile(&boundary_local, cx)),
        "the profile applies strictly below the threshold"
    );
    assert!(
        !cx.update(|cx| crate::thread::uses_compact_profile(&small_public, cx)),
        "only Zed's local providers get the profile"
    );
    let llama_cpp = FakeLanguageModelProvider::new(
        LanguageModelProviderId::from("llama.cpp".to_string()),
        LanguageModelProviderName::from("llama.cpp".to_string()),
    );
    let small_llama_cpp = llama_cpp.update_model("small", |model| model.max_token_count = 4_096);
    assert!(
        cx.update(|cx| crate::thread::uses_compact_profile(&small_llama_cpp, cx)),
        "a small llama.cpp model gets the profile too"
    );
    let small_cloud = local.update_model("glm-5.3:cloud", |model| model.max_token_count = 4_096);
    assert!(
        !cx.update(|cx| crate::thread::uses_compact_profile(&small_cloud, cx)),
        "an Ollama cloud-proxied model does not run on this machine"
    );

    let thread = cx.new(|cx| {
        let mut thread = Thread::new(
            project.clone(),
            project_context.clone(),
            context_server_registry.clone(),
            Templates::new(),
            Some(small_local.clone()),
            cx,
        );
        thread.add_default_tools(environment.clone(), cx);
        thread
    });
    let _research_calls = setup_context_server(
        "research",
        vec![plain_mcp_tool("research_tool")],
        &context_server_store,
        cx,
    );

    let system_prompt = |completion: &LanguageModelRequest| {
        completion
            .messages
            .first()
            .expect("system prompt message")
            .string_contents()
    };

    // 1. Plain conversational prompt ("hello") on the compact-profile model:
    //    tools are disabled so small models cannot emit unsolicited file/search
    //    calls, while the compact prompt carries verified provenance.
    thread
        .update(cx, |thread, cx| {
            thread.set_private_inference(true, cx);
            thread.send(ClientUserMessageId::new(), ["hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let completion = local
        .pending_completions()
        .pop()
        .expect("small-local conversational completion");
    assert!(
        tool_names_for_completion(&completion).is_empty(),
        "plain conversational requests on local models offer no tools"
    );
    let prompt = system_prompt(&completion);
    assert!(
        prompt.contains("## How to answer")
            && prompt.contains("provider=ollama, model=small, private=true"),
        "a small local model gets the compact prompt with provenance: {prompt}"
    );
    assert!(
        !prompt.contains("## Fixing Diagnostics"),
        "the full prompt is not sent to a small local model"
    );
    assert_eq!(
        completion.messages.len(),
        2,
        "the request is the compact prompt and the user message, nothing injected"
    );

    local.end_last(&small_local);
    cx.run_until_parked();

    // 2. File-oriented prompt on the tool-capable compact-profile model: offers
    //    only the bounded file and search tools, never MCP server tools.
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["read Cargo.toml"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let completion = local
        .pending_completions()
        .pop()
        .expect("small-local file completion");
    let mut names = tool_names_for_completion(&completion);
    names.sort();
    assert_eq!(
        names,
        [
            "edit_file",
            "find_path",
            "grep",
            "list_directory",
            "read_file",
            "write_file"
        ],
        "a tool-capable compact local model offers only the file and search tools when the prompt requires them"
    );
    local.end_last(&small_local);
    cx.run_until_parked();

    // 3. Unsupported sub-3B local model (`qwen3:1.7b`): offers no tools even on
    //    a file-oriented prompt unless explicitly enabled in settings.
    let qwen_1_7b = local.update_model("qwen3:1.7b", |model| {
        model.max_token_count = 4_096;
        model.max_input_tokens = 4_096;
        model.supports_tools = false;
    });
    thread
        .update(cx, |thread, cx| {
            thread.set_model(qwen_1_7b.clone(), cx);
            thread.send(ClientUserMessageId::new(), ["read Cargo.toml"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let completion = local
        .pending_completions()
        .pop()
        .expect("qwen3:1.7b completion");
    assert!(
        tool_names_for_completion(&completion).is_empty(),
        "sub-3B local model disables tools by default"
    );
    local.end_last(&qwen_1_7b);
    cx.run_until_parked();

    // The same marked thread on a local model at the threshold keeps the
    // full prompt and the MCP surface when tools are needed, while still
    // withholding tools on plain conversational acknowledgements ("ok").
    thread
        .update(cx, |thread, cx| {
            thread.set_model(boundary_local.clone(), cx);
            thread.send(ClientUserMessageId::new(), ["ok"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let ok_completion = local
        .pending_completions()
        .pop()
        .expect("boundary-local conversational completion");
    assert!(
        tool_names_for_completion(&ok_completion).is_empty(),
        "plain 'ok' disables tools on local models"
    );
    local.end_last(&boundary_local);
    cx.run_until_parked();

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["list research tools"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let completion = local
        .pending_completions()
        .pop()
        .expect("boundary-local completion");
    let names = tool_names_for_completion(&completion);
    assert!(
        !names.contains(&"research_tool".to_string()),
        "a private thread blocks research/external MCP server tools even at the threshold: {names:?}"
    );
    assert!(
        names.iter().any(|name| name == CopyPathTool::NAME),
        "a local model at the threshold keeps the other built-in tools: {names:?}"
    );
    assert!(system_prompt(&completion).contains("## Fixing Diagnostics"));
    local.end_last(&boundary_local);
    cx.run_until_parked();

    // A small model that is not local is not given the profile (tested on a
    // fresh unmarked thread because monotonic D100 refuses downgrading a
    // tainted private thread).
    let public_thread = cx.new(|cx| {
        let mut thread = Thread::new(
            project,
            project_context,
            context_server_registry,
            Templates::new(),
            Some(small_public.clone()),
            cx,
        );
        thread.add_default_tools(environment, cx);
        thread
    });
    public_thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["hello once more"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let completion = public
        .pending_completions()
        .pop()
        .expect("small-public completion");
    let names = tool_names_for_completion(&completion);
    assert!(
        names.contains(&"research_tool".to_string()),
        "a small public model keeps MCP server tools: {names:?}"
    );
    assert!(system_prompt(&completion).contains("## Fixing Diagnostics"));
    public.end_last(&small_public);
}

/// zed-kask: D107 — the operator's per-model compact-profile override makes
/// the compact surface reachable on a named 32K local model without changing
/// its context window or any other model's routing. Cloud models stay full
/// even when named.
#[gpui::test]
async fn compact_profile_model_override_is_local_only(cx: &mut TestAppContext) {
    let public = init_test(cx);
    let local = register_local_fake_provider(cx);

    let qwen = local.update_model("qwen3.8:latest", |model| {
        model.max_token_count = 32_768;
        model.max_input_tokens = 32_768;
    });
    let gemma = local.update_model("gemma4:12b", |model| {
        model.max_token_count = 32_768;
        model.max_input_tokens = 32_768;
    });
    let cloud = local.update_model("glm-5.3:cloud", |model| {
        model.max_token_count = 32_768;
        model.max_input_tokens = 32_768;
    });
    let public_qwen = public.update_model("qwen3.8:latest", |model| {
        model.max_token_count = 32_768;
        model.max_input_tokens = 32_768;
    });

    assert!(!cx.update(|cx| crate::thread::uses_compact_profile(&qwen, cx)));
    assert!(!cx.update(|cx| crate::thread::uses_compact_profile(&gemma, cx)));

    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |content| {
                content
                    .kask
                    .get_or_insert_default()
                    .models
                    .get_or_insert_default()
                    .compact_profile_models = Some(vec![
                    "ollama/qwen3.8:latest".to_string(),
                    "ollama/glm-5.3:cloud".to_string(),
                ]);
            });
        });
    });

    assert!(cx.update(|cx| crate::thread::uses_compact_profile(&qwen, cx)));
    assert_eq!(
        cx.update(|cx| crate::thread::harness_profile_for_model(&qwen, cx))
            .id,
        "compact-local"
    );
    assert_eq!(
        qwen.max_token_count(),
        32_768,
        "the harness override never changes the model's context window"
    );
    assert!(
        !cx.update(|cx| crate::thread::uses_compact_profile(&gemma, cx)),
        "an unlisted local model keeps its normal profile"
    );
    assert_eq!(
        cx.update(|cx| crate::thread::harness_profile_for_model(&gemma, cx))
            .id,
        "full"
    );
    assert!(
        !cx.update(|cx| crate::thread::uses_compact_profile(&cloud, cx)),
        "a cloud-proxied model is never compact, even when listed"
    );
    assert!(
        !cx.update(|cx| crate::thread::uses_compact_profile(&public_qwen, cx)),
        "a non-local provider is never compact, even with the same model id"
    );
}

#[gpui::test]
async fn private_local_model_integration_persists_memory_reports_provenance_and_blocks_unsafe_tools(
    cx: &mut TestAppContext,
) {
    struct TestPrivateMemory {
        stored: std::sync::Mutex<Vec<String>>,
        fail_writes: std::sync::atomic::AtomicBool,
        /// Thread ids this test owns; injection is scoped to them so a
        /// concurrently running request-building test never receives this
        /// test's stored notes through the process-global injector (the
        /// InertInjector precedent — the `!injected.is_empty()` guard
        /// splices nothing for foreign threads).
        owned_thread_ids: std::sync::Mutex<Vec<String>>,
    }

    impl crate::ThreadMemoryPort for TestPrivateMemory {
        fn ingest_turn(
            &self,
            _record: crate::ThreadTurnRecord,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + '_>>
        {
            Box::pin(async { Ok(()) })
        }

        fn store_private_memory<'a>(
            &'a self,
            _thread_id: &'a str,
            content: &'a str,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>
        {
            let text = content.to_string();
            Box::pin(async move {
                if self.fail_writes.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err("curator-private.db lock error".to_string());
                }
                self.stored.lock().unwrap().push(text);
                Ok(())
            })
        }
    }

    impl crate::ContextInjector for TestPrivateMemory {
        fn inject_context(
            &self,
            thread_id: &str,
            _user_prompt: &str,
            private_context: bool,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Vec<crate::InjectedContextMessage>> + Send + '_>,
        > {
            let owned = self
                .owned_thread_ids
                .lock()
                .unwrap()
                .iter()
                .any(|id| id == thread_id);
            let notes = if private_context && owned {
                self.stored.lock().unwrap().clone()
            } else {
                Vec::new()
            };
            Box::pin(async move {
                if notes.is_empty() {
                    Vec::new()
                } else {
                    vec![crate::InjectedContextMessage {
                        message: language_model::LanguageModelRequestMessage {
                            role: language_model::Role::System,
                            content: vec![language_model::MessageContent::Text(format!(
                                "Saved preferences from curator-private.db: {}",
                                notes.join("; ")
                            ))],
                            cache: false,
                            reasoning_details: None,
                        },
                        mark: Some(hkask_types::ifc::IngressMark::new(
                            hkask_types::ifc::TrustLabel::TrustedLocal,
                            hkask_types::ifc::TaintSource::memory_recall("private-thread"),
                        )),
                    }]
                }
            })
        }
    }

    let _public = init_test(cx);
    let local = register_local_fake_provider(cx);
    let qwen = local.update_model("qwen3:1.7b", |model| {
        model.max_token_count = 4_096;
        model.max_input_tokens = 4_096;
        model.supports_tools = false;
    });

    let memory = Arc::new(TestPrivateMemory {
        stored: std::sync::Mutex::new(Vec::new()),
        fail_writes: std::sync::atomic::AtomicBool::new(false),
        owned_thread_ids: std::sync::Mutex::new(Vec::new()),
    });
    crate::set_memory_port(Some(memory.clone()));
    crate::set_context_injector(Some(memory.clone()));

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({ "song.mp3": "binary" }))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));
    let thread = cx.new(|cx| {
        let mut thread = Thread::new(
            project,
            project_context,
            context_server_registry,
            Templates::new(),
            Some(qwen.clone()),
            cx,
        );
        thread.add_default_tools(environment, cx);
        thread.set_private_inference(true, cx);
        thread
    });

    // The injector serves only this test's threads (see TestPrivateMemory).
    memory
        .owned_thread_ids
        .lock()
        .unwrap()
        .push(thread.read_with(cx, |thread, _| thread.id().to_string()));

    // (1) Explicit private-memory write + (2) verified provenance on locked qwen3:1.7b.
    let msg_id_1 = ClientUserMessageId::new();
    let _rx1 = thread
        .update(cx, |thread, cx| {
            thread.send(
                msg_id_1.clone(),
                ["Please remember “I prefer brief, direct answers in Spanish”"],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();

    let req1 = local.pending_completions().pop().expect("turn 1 request");
    let all_req1_text = req1
        .messages
        .iter()
        .map(|m| m.string_contents())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_req1_text.contains("SUCCESS — saved to curator-private.db"),
        "turn 1 injects verified write confirmation: {all_req1_text}"
    );
    assert!(
        all_req1_text.contains("provider=ollama, model=qwen3:1.7b, private=true"),
        "system prompt carries exact runtime provenance: {all_req1_text}"
    );

    local.send_last_event(
        &qwen,
        language_model::LanguageModelCompletionEvent::ResponseModel("qwen3:1.7b".into()),
    );
    local.send_last_text(&qwen, "Guardado.");
    local.end_last(&qwen);
    cx.run_until_parked();

    let prov1 = cx.update(|cx| {
        thread
            .read(cx)
            .request_provenance_for(&msg_id_1)
            .cloned()
            .expect("recorded provenance")
    });
    assert_eq!(
        prov1.summary_text(),
        "provider=ollama, model=qwen3:1.7b, private=true · private_memory=saved (curator-private.db)"
    );

    // (1b) Subsequent short prompt ("dime ok") recalls the saved preference AND
    // (3) disables tools + blocks any unsolicited tool call (`list_directory`).
    let mut rx2 = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["dime ok"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let req2 = local.pending_completions().pop().expect("turn 2 request");
    assert!(
        tool_names_for_completion(&req2).is_empty(),
        "'dime ok' must offer zero tools"
    );
    let all_req2_text = req2
        .messages
        .iter()
        .map(|m| m.string_contents())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_req2_text.contains("I prefer brief, direct answers in Spanish"),
        "later locked turn recalls preference from private memory even on compact profile: {all_req2_text}"
    );

    // Even if the model hallucinates an unsolicited `list_directory` call on
    // "dime ok", it is rejected before execution.
    local.send_last_event(
        &qwen,
        language_model::LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "unsolicited_1".into(),
            name: "list_directory".into(),
            raw_input: json!({ "path": "test" }).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({ "path": "test" })),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    local.send_last_event(
        &qwen,
        language_model::LanguageModelCompletionEvent::Stop(language_model::StopReason::ToolUse),
    );
    local.end_last(&qwen);
    cx.run_until_parked();

    let followup_req = local
        .pending_completions()
        .pop()
        .expect("rejection returned to model");
    let tool_err_text = followup_req
        .messages
        .iter()
        .rev()
        .flat_map(|m| m.content.iter().rev())
        .filter_map(|c| match c {
            language_model::MessageContent::ToolResult(r) => Some((r.is_error, r.text_contents())),
            _ => None,
        })
        .next()
        .expect("tool result");
    assert!(tool_err_text.0, "unsolicited tool call must error");
    assert!(
        tool_err_text.1.contains("blocked before execution"),
        "got: {}",
        tool_err_text.1
    );
    local.send_last_text(&qwen, "Vale.");
    local.end_last(&qwen);
    while rx2.try_recv().is_ok() {}
    cx.run_until_parked();

    // (3b) Pre-execution validation on a tool-capable model: `find_path({})`
    // with missing `glob` is rejected BEFORE execution (`InProgress` never sent).
    let qwen_4b = local.update_model("qwen3.5:4b", |model| {
        model.max_token_count = 8_192;
        model.max_input_tokens = 8_192;
        model.supports_tools = true;
    });
    let mut rx3 = thread
        .update(cx, |thread, cx| {
            thread.set_model(qwen_4b.clone(), cx);
            thread.send(ClientUserMessageId::new(), ["find files in project"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    let _req3 = local.pending_completions().pop().expect("turn 3 request");
    local.send_last_event(
        &qwen_4b,
        language_model::LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "bad_find_1".into(),
            name: "find_path".into(),
            raw_input: json!({}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    local.send_last_event(
        &qwen_4b,
        language_model::LanguageModelCompletionEvent::Stop(language_model::StopReason::ToolUse),
    );
    local.end_last(&qwen_4b);
    cx.run_until_parked();

    let mut saw_in_progress = false;
    while let Ok(Ok(ev)) = rx3.try_recv() {
        if let crate::ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(upd)) = ev
            && upd.status == MaybeUndefined::Value(acp_v2::ToolCallStatus::InProgress)
        {
            saw_in_progress = true;
        }
    }
    assert!(
        !saw_in_progress,
        "malformed find_path missing `glob` must be rejected before `run_tool` sets InProgress"
    );

    let followup_req3 = local
        .pending_completions()
        .pop()
        .expect("validation error returned to model");
    let bad_find_err = followup_req3
        .messages
        .iter()
        .rev()
        .flat_map(|m| m.content.iter().rev())
        .filter_map(|c| match c {
            language_model::MessageContent::ToolResult(r) => Some((r.is_error, r.text_contents())),
            _ => None,
        })
        .next()
        .expect("validation tool result");
    assert!(bad_find_err.0);
    assert!(
        bad_find_err.1.contains("missing required field `glob`"),
        "got: {}",
        bad_find_err.1
    );
    local.end_last(&qwen_4b);
    cx.run_until_parked();

    // (1c) Private memory write failure surfaces clearly in provenance.
    memory
        .fail_writes
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let msg_id_fail = ClientUserMessageId::new();
    let _rx4 = thread
        .update(cx, |thread, cx| {
            thread.send(
                msg_id_fail.clone(),
                ["Remember: I prefer concise bullet points"],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    local.end_last(&qwen_4b);
    cx.run_until_parked();
    let prov_fail = cx.update(|cx| {
        thread
            .read(cx)
            .request_provenance_for(&msg_id_fail)
            .cloned()
            .expect("failed write provenance")
    });
    assert!(
        prov_fail
            .summary_text()
            .contains("private_memory=failed (curator-private.db lock error)"),
        "got: {}",
        prov_fail.summary_text()
    );

    // (2b) Wire ResponseModel reporting `:cloud` on a locked thread fails closed.
    let mut rx5 = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    local.send_last_event(
        &qwen_4b,
        language_model::LanguageModelCompletionEvent::ResponseModel("qwen3:cloud".into()),
    );
    local.end_last(&qwen_4b);
    cx.run_until_parked();
    let mut saw_cloud_error = false;
    while let Ok(item) = rx5.try_recv() {
        if let Err(err) = item
            && (err.downcast_ref::<crate::PrivateRoutingError>().is_some()
                || err.to_string().contains("ollama/qwen3:cloud"))
        {
            saw_cloud_error = true;
        }
    }
    assert!(
        saw_cloud_error,
        "locked thread must fail closed if provider wire response reports a `:cloud` model"
    );

    crate::set_memory_port(None);
    crate::set_context_injector(None);
}

/// zed-kask: D100 (operator ruling 2026-11-06 — the tool-query-embed design
/// §8.2's ruling, shape 2: the perimeter) — the corpus server joins the
/// default `private_thread_disabled_servers` set: its assisting-inference
/// legs (`corpus_embed`, `corpus_tag_chunks`, the OCR vision leg) cannot
/// run locally, so a private thread refuses the corpus tool surface at
/// the offer point — the same end-to-end posture the media pin holds,
/// through the same default-set resolution (the belt covers kask-sourced
/// corpus dispatches the same way, pinned generically at
/// `kask_server_tool_refuses_private_provenance_on_disabled_servers`).
#[gpui::test]
async fn corpus_server_tools_are_absent_on_private_threads(cx: &mut TestAppContext) {
    let ThreadTest {
        thread,
        context_server_store,
        ..
    } = setup_thread_test_with_test_profile(cx).await;

    // A local provider serves this test's thread, so the marked thread
    // keeps its model and turns actually run (the media pin's pattern;
    // the request-gate semantics are pinned separately in thread.rs).
    let fake = register_local_fake_provider(cx);
    let model = fake.model("fake");
    thread.update(cx, |thread, cx| thread.set_model(model.clone(), cx));

    let _corpus_calls = setup_context_server(
        "corpus",
        vec![plain_mcp_tool("corpus_embed")],
        &context_server_store,
        cx,
    );
    let _other_calls = setup_context_server(
        "research",
        vec![plain_mcp_tool("research_tool")],
        &context_server_store,
        cx,
    );

    // Unmarked: the corpus tool is offered before the thread is privacy-marked.
    thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["list tools"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("unmarked-thread completion");
    let names = tool_names_for_completion(&completion);
    assert!(
        names.contains(&"corpus_embed".to_string()),
        "an unmarked thread offers the corpus server's tool: {names:?}"
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Marked: the corpus and research/external servers are refused at the offer
    // point (S113-F01/F02).
    thread.update(cx, |thread, cx| {
        thread.set_private_inference(true, cx);
        thread
            .send(ClientUserMessageId::new(), ["list tools"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("marked-thread completion");
    let names = tool_names_for_completion(&completion);
    assert!(
        !names.contains(&"corpus_embed".to_string()),
        "a private thread never offers the corpus server's tool: {names:?}"
    );
    assert!(
        !names.contains(&"research_tool".to_string()),
        "a private thread never offers the research/external server's tool: {names:?}"
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Monotonic D100 latch (S109-F01): downgrading after private history is refused.
    thread.update(cx, |thread, cx| {
        thread.set_private_inference(false, cx);
        assert!(
            thread.is_private_inference(),
            "monotonic D100 latch must refuse true -> false after private history"
        );
    });
}

/// zed-kask: D100 (operator ruling 2026-11-11: "nostr is not enabled or is
/// disabled on private threads - you shouldn't be sharing private threads on
/// a public network") — the Nostr client server joins the default
/// `private_thread_disabled_servers` set. Its tools read from and publish to
/// public relays for the configured account, so a private thread refuses the
/// whole server at the offer point, through the same default-set resolution
/// the media and corpus pins hold. The whole server, not a per-tool table: a
/// tool added to it later is covered without an entry of its own.
#[gpui::test]
async fn nostr_client_server_tools_are_absent_on_private_threads(cx: &mut TestAppContext) {
    let ThreadTest {
        thread,
        context_server_store,
        ..
    } = setup_thread_test_with_test_profile(cx).await;

    // A local provider serves this test's thread, so the marked thread
    // keeps its model and turns actually run (the media pin's pattern).
    let fake = register_local_fake_provider(cx);
    let model = fake.model("fake");
    thread.update(cx, |thread, cx| thread.set_model(model.clone(), cx));

    // Two tools on the Nostr server: the one that exists today and a name
    // that does not, standing for any tool added later.
    let _nostr_calls = setup_context_server(
        "nostr-client",
        vec![
            plain_mcp_tool("nostr_account"),
            plain_mcp_tool("nostr_tool_added_later"),
        ],
        &context_server_store,
        cx,
    );
    let _other_calls = setup_context_server(
        "research",
        vec![plain_mcp_tool("research_tool")],
        &context_server_store,
        cx,
    );

    // Unmarked: the Nostr tools are offered before the thread is privacy-marked.
    thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["list tools"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("unmarked-thread completion");
    let names = tool_names_for_completion(&completion);
    for nostr_tool in ["nostr_account", "nostr_tool_added_later"] {
        assert!(
            names.contains(&nostr_tool.to_string()),
            "an unmarked thread offers the Nostr server's {nostr_tool}: {names:?}"
        );
    }
    fake.end_last(&model);
    cx.run_until_parked();

    // Marked: every tool of the Nostr and research/external servers is refused
    // at the offer point (S113-F01/F02).
    thread.update(cx, |thread, cx| {
        thread.set_private_inference(true, cx);
        thread
            .send(ClientUserMessageId::new(), ["list tools"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("marked-thread completion");
    let names = tool_names_for_completion(&completion);
    for nostr_tool in ["nostr_account", "nostr_tool_added_later"] {
        assert!(
            !names.contains(&nostr_tool.to_string()),
            "a private thread never offers the Nostr server's {nostr_tool}: {names:?}"
        );
    }
    assert!(
        !names.contains(&"research_tool".to_string()),
        "a private thread never offers the research/external server's tool: {names:?}"
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Monotonic D100 latch (S109-F01): downgrading after private history is refused.
    thread.update(cx, |thread, cx| {
        thread.set_private_inference(false, cx);
        assert!(
            thread.is_private_inference(),
            "monotonic D100 latch must refuse true -> false after private history"
        );
    });
}

/// zed-kask: D100 (review finding F2) — the mark-change-mid-turn
/// interaction on the tool perimeter. The perimeter is re-evaluated per
/// REQUEST ITERATION (`refresh_turn_tools` inside `turn_loop::run_turn`),
/// tighter than the register's "per turn": a mark flipped while a turn
/// runs still leaves the pre-flip tool map live for the rest of the
/// current iteration (pinned here — `has_tool` stays true across the
/// flip), but the NEXT iteration's request carries the re-scoped map (the
/// media tool gone, the other server's tool kept). The in-iteration window
/// is closed at dispatch for kask-sourced tools by the belt pin
/// `kask_server_tool_refuses_private_provenance_on_disabled_servers`.
#[gpui::test]
async fn marking_mid_turn_re_scopes_the_running_turns_tool_map(cx: &mut TestAppContext) {
    let ThreadTest {
        thread,
        context_server_store,
        ..
    } = setup_thread_test_with_test_profile(cx).await;

    // A local provider serves the thread (the perimeter pin's pattern),
    // so the mid-turn mark does NOT clear the held model and the turn
    // keeps iterating — the request-gate arms are pinned separately in
    // thread.rs.
    let fake = register_local_fake_provider(cx);
    let model = fake.model("fake");
    thread.update(cx, |thread, cx| thread.set_model(model.clone(), cx));

    let _media_calls = setup_context_server(
        "media",
        vec![plain_mcp_tool("media_analyze")],
        &context_server_store,
        cx,
    );
    let mut other_calls = setup_context_server(
        "research",
        vec![plain_mcp_tool("research_tool")],
        &context_server_store,
        cx,
    );

    // An unmarked turn starts; the running turn's tool map offers the
    // media tool (built at the request's construction).
    thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["list tools"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let first = fake
        .pending_completions()
        .pop()
        .expect("the unmarked turn's first request");
    let names = tool_names_for_completion(&first);
    assert!(
        names.contains(&"media_analyze".to_string()),
        "the unmarked turn offers the media tool: {names:?}"
    );
    assert!(
        cx.update(|cx| thread.read(cx).has_tool("media_analyze")),
        "the running turn's map was built before the flip"
    );

    // The PI marks the thread MID-TURN (the toggle has no status guard).
    // The pre-flip map is still live for the rest of this iteration — the
    // documented window the dispatch-time belt closes for kask tools.
    thread.update(cx, |thread, cx| thread.set_private_inference(true, cx));
    assert!(
        cx.update(|cx| thread.read(cx).has_tool("media_analyze")),
        "the in-flight iteration keeps the pre-flip map — the belt owns the dispatch"
    );

    // The model emits a research_tool call from the pre-flip map; the
    // dispatch-time D100 belt in ContextServerTool refuses it (never reaching
    // `other_calls`), and the turn loops into its next iteration whose request
    // carries the re-scoped tool map with both media and research removed.
    let tool_use = LanguageModelToolUse {
        id: "tool_1".into(),
        name: "research_tool".into(),
        raw_input: json!({}).to_string(),
        input: language_model::LanguageModelToolUseInput::Json(json!({})),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(&model, LanguageModelCompletionEvent::ToolUse(tool_use));
    fake.end_last(&model);
    cx.run_until_parked();

    assert!(
        other_calls.try_recv().is_err(),
        "dispatch-time D100 belt must refuse pre-flip external/research tool call"
    );

    let second = fake
        .pending_completions()
        .pop()
        .expect("the turn's next iteration");
    let names = tool_names_for_completion(&second);
    assert!(
        !names.contains(&"media_analyze".to_string()),
        "the mid-turn mark re-scopes the running turn's tool map at the next \
         iteration — the perimeter is per-request, not per-turn: {names:?}"
    );
    assert!(
        !names.contains(&"research_tool".to_string()),
        "the research/external server's tool is also removed on the private perimeter: {names:?}"
    );
    fake.end_last(&model);
}

/// Pin D6 (post-removal): the curator memory-edit tools are available to
/// plain threads. The curator-thread gate that once excluded
/// `memory_insert`/`memory_update`/`memory_resolve_contradiction` from
/// non-curator sessions was removed 2026-09-01 by operator decision —
/// models cannot reliably emit calls to tools absent from their visible
/// list (observed 4/4 announce-then-stop failures on GLM 5.3), so the
/// gate turned operator-approved memory writes into silent no-effect
/// stops. This pins the gate's absence in `enabled_tools` through the
/// context-server path: a plain thread (agent_id unset) surfaces all
/// four curator tools. The kask-source registration path is pinned
/// separately by `test_curator_memory_edit_tools_available_to_non_curator_threads`.
#[gpui::test]
async fn test_curator_memory_edit_tools_available_to_plain_threads(cx: &mut TestAppContext) {
    // This test exercises the ContextServerStore path, so its scoped kask
    // source stays empty without affecting parallel registries.
    let _source_override = crate::scoped_kask_tool_source_for_test(std::sync::Arc::new(
        MutableKaskToolSource(std::sync::Mutex::new(Vec::new())),
    ));

    let ThreadTest {
        fake,
        model,
        thread,
        context_server_store,
        ..
    } = setup_thread_test_with_test_profile(cx).await;

    let _curator_calls = setup_context_server(
        "curator",
        vec![
            plain_mcp_tool("memory_insert"),
            plain_mcp_tool("memory_update"),
            plain_mcp_tool("memory_resolve_contradiction"),
            plain_mcp_tool("curator_memory_recall"),
        ],
        &context_server_store,
        cx,
    );

    // Plain thread (agent_id unset): all four curator tools surface.
    thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["recall"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("completion after plain-thread send");
    let names = tool_names_for_completion(&completion);
    for tool in [
        "memory_insert",
        "memory_update",
        "memory_resolve_contradiction",
        "curator_memory_recall",
    ] {
        assert!(
            names.contains(&tool.to_string()),
            "plain thread must surface {tool}: {names:?}"
        );
    }
    fake.end_last(&model);
}

/// S4: Curator overlay claims follow the live MCP tool surface. A server
/// that stops between two renders must take its claims with it; the prompt
/// is rendered per request from `available_tools`, not frozen at session
/// construction.
#[gpui::test]
async fn curator_prompt_claims_follow_live_mcp_surface(cx: &mut TestAppContext) {
    let ThreadTest {
        thread,
        context_server_store,
        ..
    } = setup_thread_test_with_test_profile(cx).await;
    let contract = crate::AgentContract::curator()
        .with_interaction_mode(settings::CuratorInteractionMode::Collaboration);
    thread.update(cx, |thread, cx| {
        thread.set_agent_id(crate::CURATOR_AGENT_ID.clone(), cx);
        thread.set_agent_identity(contract.identity.clone(), cx);
        thread.set_prompt_composition(contract.prompt.clone(), cx);
    });

    let _curator_calls = setup_context_server(
        "curator",
        vec![
            plain_mcp_tool("memory_insert"),
            plain_mcp_tool("curator_report_skill_use_issue"),
            plain_mcp_tool("curator_federated_search"),
        ],
        &context_server_store,
        cx,
    );
    cx.run_until_parked();

    let render_with_live_tools = |cx: &mut TestAppContext| {
        let available_tools = cx.update(|cx| {
            thread.read_with(cx, |thread, cx| {
                thread.enabled_tools(cx).keys().cloned().collect::<Vec<_>>()
            })
        });
        cx.update(|cx| {
            thread.update(cx, |thread, cx| {
                thread.render_system_prompt(available_tools, cx).to_string()
            })
        })
    };

    let with_mcp = render_with_live_tools(cx);
    for present in [
        "curator_report_skill_use_issue",
        "memory_insert",
        "curator_federated_search",
        "### Reference models",
    ] {
        assert!(
            with_mcp.contains(present),
            "the prompt must claim `{present}` while the curator MCP server is live"
        );
    }

    context_server_store.update(cx, |store, cx| {
        let _ = store.stop_server(&ContextServerId("curator".into()), cx);
    });
    cx.run_until_parked();

    let without_mcp = render_with_live_tools(cx);
    for absent in [
        "curator_report_skill_use_issue",
        "memory_insert",
        "curator_federated_search",
        "### Reference models",
    ] {
        assert!(
            !without_mcp.contains(absent),
            "the prompt must drop `{absent}` after the curator MCP server stops"
        );
    }

    let _reloaded_calls = setup_context_server(
        "curator",
        vec![
            plain_mcp_tool("memory_insert"),
            plain_mcp_tool("curator_report_skill_use_issue"),
            plain_mcp_tool("curator_federated_search"),
        ],
        &context_server_store,
        cx,
    );
    cx.run_until_parked();
    let after_reload = render_with_live_tools(cx);
    for present in [
        "curator_report_skill_use_issue",
        "memory_insert",
        "curator_federated_search",
        "### Reference models",
    ] {
        assert!(
            after_reload.contains(present),
            "the prompt must restore `{present}` when the curator MCP server reloads"
        );
    }
}

/// A `KaskToolSource` whose descriptor set can change after wiring — the
/// shape of the real source (a cache refreshed by governed `McpRuntime`
/// change events), and the fixture for the startup-race pin below.
struct MutableKaskToolSource(std::sync::Mutex<Vec<KaskToolDescriptor>>);

impl MutableKaskToolSource {
    fn set(&self, descriptors: Vec<KaskToolDescriptor>) {
        *self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = descriptors;
    }
}

impl KaskToolSource for MutableKaskToolSource {
    fn tools(&self) -> Vec<KaskToolDescriptor> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn running_server_ids_now(&self) -> Option<Vec<String>> {
        Some(Vec::new())
    }

    fn invoke(
        &self,
        _server_id: &str,
        _caller: Option<hkask_types::WebID>,
        _agent_id: Option<project::AgentId>,
        _tool: &str,
        _args: serde_json::Value,
        _provenance: hkask_types::InferenceProvenance,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<serde_json::Value, String>> + Send>,
    > {
        Box::pin(async { Ok(serde_json::json!({"status": "ok"})) })
    }
}

/// Pin: the kask-tool startup race (single spawn authority, I1). The panel
/// registry is created during window restore, before the deferred MCP launch
/// registers kask tools — and because kask servers are not in the
/// ContextServerStore, no store event ever announces the late registration.
/// The registry's surface-change subscription must surface tools that appear
/// in the source after construction, or every agent-panel conversation runs
/// without kask tools for the whole app session (observed live 2026-08-30: a
/// fresh session had zero kask tools until a store event was fired by hand).
///
/// The source double is scoped to this test thread, so its populated window
/// cannot alter a registry constructed by a parallel test.
#[gpui::test]
async fn test_kask_tools_surface_when_source_populates_after_registry_creation(
    cx: &mut TestAppContext,
) {
    let ThreadTest {
        fake,
        model,
        thread,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;
    enable_all_context_servers_profile(&fs, cx).await;
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });

    // The startup window: `setup` constructed the registry above before this
    // source exists, matching the live deferred-launch ordering.
    let source = std::sync::Arc::new(MutableKaskToolSource(std::sync::Mutex::new(Vec::new())));
    let _source_override = crate::scoped_kask_tool_source_for_test(source.clone());

    // The deferred launch registers tools — no store event fires for this
    // (kask servers are not in the ContextServerStore).
    source.set(vec![KaskToolDescriptor {
        server_id: "kask-poll-test".to_string(),
        name: "late_registered_tool".to_string(),
        description: "A kask tool registered after the registry was created".to_string(),
        input_schema: serde_json::json!({"type": "object", "properties": {}}),
    }]);
    // Fire the surface-change signal — the registry's subscription task
    // reloads on receipt; run_until_parked drives the foreground task to
    // completion. (Replaces the former advance-clock-past-the-poll dance.)
    crate::tools::notify_kask_tool_surface_changed();
    cx.run_until_parked();

    thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["list tools"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("completion after send");
    let names = tool_names_for_completion(&completion);
    assert!(
        names.contains(&"late_registered_tool".to_string()),
        "a kask tool registered after registry construction must surface via the change signal: {names:?}"
    );
    fake.end_last(&model);
}

/// zed-kask: D44 integration pin — the tool-visibility marker. Registered
/// tools can still be hidden from a turn by profile restrictions; when any
/// are absent from the available set, the system prompt names their count so the
/// model never mistakes the visible list for the complete surface (the live
/// failure that motivated this: an agent reported `web_ping` as unavailable
/// because a filter layer hadn't selected it). This drives the full path —
/// kask source → registry change-signal → enabled_tools (profile filters) →
/// render_system_prompt — and asserts both halves: the filtered tool is
/// absent from the request's tool list AND the marker names it as hidden.
#[gpui::test]
async fn test_system_prompt_names_tools_hidden_by_profile(cx: &mut TestAppContext) {
    let ThreadTest {
        fake,
        model,
        thread,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;
    // The profile enables all context-server tools EXCEPT one — the
    // per-tool profile override, the filter layer that remains now that the
    // LazyToolRouter is gone (D44 removal, 2026-08-30).
    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "tool_permissions": { "default": "allow" },
                "profiles": {
                    "test": {
                        "name": "Test Profile",
                        "enable_all_context_servers": true,
                        "tools": {},
                        "context_servers": {
                            "kask-marker-test": {
                                "tools": { "marker_hidden_tool": false }
                            }
                        }
                    }
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });

    // Register one tool the profile keeps and one it filters through this
    // test's scoped source.
    let source = std::sync::Arc::new(MutableKaskToolSource(std::sync::Mutex::new(Vec::new())));
    let _source_override = crate::scoped_kask_tool_source_for_test(source.clone());
    source.set(vec![
        KaskToolDescriptor {
            server_id: "kask-marker-test".to_string(),
            name: "web_cats_search".to_string(),
            description: "Search the web for cats".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
        },
        KaskToolDescriptor {
            server_id: "kask-marker-test".to_string(),
            name: "marker_hidden_tool".to_string(),
            description: "Totally unrelated to any request".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
        },
    ]);
    crate::tools::notify_kask_tool_surface_changed();
    cx.run_until_parked();

    thread.update(cx, |thread, cx| {
        thread
            .send(
                ClientUserMessageId::new(),
                ["please search the web for cats carefully and thoroughly"],
                cx,
            )
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("completion after send");

    // Half 1: the profile-filtered tool is absent from the request's tool list.
    let names = tool_names_for_completion(&completion);
    assert!(
        names.contains(&"web_cats_search".to_string()),
        "the profile-enabled tool must be retained: {names:?}"
    );
    assert!(
        !names.contains(&"marker_hidden_tool".to_string()),
        "the profile-disabled tool must be filtered: {names:?}"
    );

    // Half 2: the system prompt names the hidden count — the model is told
    // the visible list is a selection, never the whole surface.
    let system_message = &completion.messages[0];
    let MessageContent::Text(system_prompt) = &system_message.content[0] else {
        panic!("Expected text content");
    };
    assert!(
        system_prompt.contains("1 additional MCP server tools are registered"),
        "the marker must name the hidden count (marker_hidden_tool): {system_prompt}"
    );
    assert!(
        system_prompt.contains("Never report a tool as unavailable"),
        "the marker must forbid absence claims: {system_prompt}"
    );

    fake.end_last(&model);
}

/// zed-kask: D6 pin — the curator memory-edit tools are available to
/// non-curator threads. The curator-thread gate that once filtered
/// `memory_insert`/`memory_update`/`memory_resolve_contradiction` out of
/// non-curator sessions was removed 2026-09-01 by operator decision:
/// models cannot reliably emit calls to tools absent from their visible
/// list (observed 4/4 announce-then-stop failures on GLM 5.3), so the
/// gate produced silent no-effect stops indistinguishable from thread
/// kills while blocking operator-approved memory writes. Drives the real
/// path — kask source → registry change-signal → enabled_tools — and asserts the
/// memory-edit tool reaches a default (zed-agent) thread, where the old
/// gate would have dropped it.
#[gpui::test]
async fn test_curator_memory_edit_tools_available_to_non_curator_threads(cx: &mut TestAppContext) {
    let ThreadTest {
        fake,
        model,
        thread,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;
    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "tool_permissions": { "default": "allow" },
                "profiles": {
                    "test": {
                        "name": "Test Profile",
                        "enable_all_context_servers": true,
                        "tools": {},
                        "context_servers": {}
                    }
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });

    // A "curator" server whose registered surface includes the memory-edit
    // tool. The default thread (zed agent — agent_id unset) must see it.
    let source = std::sync::Arc::new(MutableKaskToolSource(std::sync::Mutex::new(Vec::new())));
    let _source_override = crate::scoped_kask_tool_source_for_test(source.clone());
    source.set(vec![KaskToolDescriptor {
        server_id: "curator".to_string(),
        name: "memory_insert".to_string(),
        description: "Insert a new memory into the curator's store.".to_string(),
        input_schema: serde_json::json!({"type": "object", "properties": {}}),
    }]);
    crate::tools::notify_kask_tool_surface_changed();
    cx.run_until_parked();

    thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["please remember this"], cx)
            .unwrap()
    });
    cx.run_until_parked();
    let completion = fake
        .pending_completions()
        .pop()
        .expect("completion after send");

    let names = tool_names_for_completion(&completion);
    assert!(
        names.contains(&"memory_insert".to_string()),
        "the curator memory-edit tool must be visible to non-curator threads: {names:?}"
    );

    fake.end_last(&model);
}

/// zed-kask: D44 discovery pin — the `list_mcp_tools` meta-tool. This is
/// the pull mechanism that replaced the removed LazyToolRouter's push: the
/// model enumerates the registered MCP surface on demand (grouped by
/// server, filterable by substring over server id / tool name / description)
/// instead of a per-turn heuristic guessing what is relevant. Drives the
/// real path — kask source → registry change-signal → listing — so a break anywhere
/// in the surfacing chain fails here, not in a live session. The
/// system-prompt visibility marker points the model at this tool when it
/// finds a tool missing; if the listing dropped tools or mis-grouped them,
/// the model would trade a false-absence belief for a false-index belief.
#[gpui::test]
async fn test_list_mcp_tools_enumerates_and_filters(cx: &mut TestAppContext) {
    // Keep the source empty while setup constructs the registry, then replace
    // this test-local value with the populated source below.
    let mut source_override = crate::scoped_kask_tool_source_for_test(std::sync::Arc::new(
        MutableKaskToolSource(std::sync::Mutex::new(Vec::new())),
    ));

    let ThreadTest { thread, .. } = setup(cx, TestModel::Fake).await;

    // Register tools on two servers and fire the surface-change signal so
    // the registry merges them.
    let source = std::sync::Arc::new(MutableKaskToolSource(std::sync::Mutex::new(Vec::new())));
    source_override.replace(source.clone());
    source.set(vec![
        KaskToolDescriptor {
            server_id: "research".to_string(),
            name: "web_ping".to_string(),
            description: "Liveness check".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
        },
        KaskToolDescriptor {
            server_id: "research".to_string(),
            name: "web_search".to_string(),
            description: "Search the web".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
        },
        KaskToolDescriptor {
            server_id: "media".to_string(),
            name: "gallery_search".to_string(),
            description: "Search the gallery".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
        },
    ]);
    crate::tools::notify_kask_tool_surface_changed();
    cx.run_until_parked();

    let run_listing = |cx: &mut TestAppContext, filter: Option<String>| {
        thread.update(cx, |thread, cx| {
            let tool = std::sync::Arc::new(crate::ListMcpToolsTool::new(
                thread.context_server_registry.clone(),
            ));
            let (event_stream, _rx) = ToolCallEventStream::test();
            tool.run(
                ToolInput::resolved(crate::ListMcpToolsToolInput { filter }),
                event_stream,
                cx,
            )
        })
    };

    // Unfiltered: both servers, all three tools, grouped correctly.
    let listing = run_listing(cx, None).await.expect("listing runs");
    assert_eq!(listing.total_tools, 3);
    assert_eq!(listing.servers.len(), 2);
    let research = listing
        .servers
        .iter()
        .find(|s| s.server_id == "research")
        .expect("research server in listing");
    assert_eq!(research.tools.len(), 2);
    assert!(research.tools.iter().any(|t| t.name == "web_ping"));

    // Filter matches tool name, description text, and server id.
    let by_name = run_listing(cx, Some("web_pi".to_string()))
        .await
        .expect("listing runs");
    assert_eq!(by_name.total_tools, 1);
    assert_eq!(by_name.servers[0].tools[0].name, "web_ping");

    let by_description = run_listing(cx, Some("liveness".to_string()))
        .await
        .expect("listing runs");
    assert_eq!(by_description.total_tools, 1);

    let by_server = run_listing(cx, Some("media".to_string()))
        .await
        .expect("listing runs");
    assert_eq!(by_server.total_tools, 1);
    assert_eq!(by_server.servers[0].tools[0].name, "gallery_search");

    let no_match = run_listing(cx, Some("nonexistent".to_string()))
        .await
        .expect("listing runs");
    assert_eq!(
        no_match.total_tools, 0,
        "a filter with no matches must return an empty listing, not the unfiltered one"
    );
}

/// D44-2: when two servers register the same tool name, the listing must
/// report the same server-prefixed callable names `enabled_tools` exposes.
#[gpui::test]
async fn test_list_mcp_tools_disambiguates_duplicate_names(cx: &mut TestAppContext) {
    let mut source_override = crate::scoped_kask_tool_source_for_test(std::sync::Arc::new(
        MutableKaskToolSource(std::sync::Mutex::new(Vec::new())),
    ));
    let ThreadTest { thread, .. } = setup(cx, TestModel::Fake).await;

    let source = std::sync::Arc::new(MutableKaskToolSource(std::sync::Mutex::new(Vec::new())));
    source_override.replace(source.clone());
    source.set(vec![
        KaskToolDescriptor {
            server_id: "research".to_string(),
            name: "web_ping".to_string(),
            description: "Research liveness".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
        },
        KaskToolDescriptor {
            server_id: "media".to_string(),
            name: "web_ping".to_string(),
            description: "Media liveness".to_string(),
            input_schema: serde_json::json!({"type": "object", "properties": {}}),
        },
    ]);
    crate::tools::notify_kask_tool_surface_changed();
    cx.run_until_parked();

    let listing = thread
        .update(cx, |thread, cx| {
            let tool = std::sync::Arc::new(crate::ListMcpToolsTool::new(
                thread.context_server_registry.clone(),
            ));
            let (event_stream, _rx) = ToolCallEventStream::test();
            tool.run(
                ToolInput::resolved(crate::ListMcpToolsToolInput { filter: None }),
                event_stream,
                cx,
            )
        })
        .await
        .expect("listing runs");

    let names: Vec<&str> = listing
        .servers
        .iter()
        .flat_map(|server| server.tools.iter().map(|tool| tool.name.as_str()))
        .collect();
    assert!(
        names.contains(&"research_web_ping") && names.contains(&"media_web_ping"),
        "duplicate tool names must be listed as their callable server-prefixed names: {names:?}"
    );
}

/// Like [`setup_context_server`], but starts the server with an explicit
/// request timeout so a never-responding tool call fails with the client's
/// "Context server request timeout" error on a test-controllable clock.
fn setup_context_server_with_timeout(
    name: &'static str,
    tools: Vec<context_server::types::Tool>,
    request_timeout: Duration,
    context_server_store: &Entity<ContextServerStore>,
    cx: &mut TestAppContext,
) -> mpsc::UnboundedReceiver<(
    context_server::types::CallToolParams,
    oneshot::Sender<context_server::types::CallToolResponse>,
)> {
    cx.update(|cx| {
        let mut settings = ProjectSettings::get_global(cx).clone();
        settings.context_servers.insert(
            name.into(),
            project::project_settings::ContextServerSettings::Stdio {
                enabled: true,
                remote: false,
                command: ContextServerCommand {
                    path: "somebinary".into(),
                    args: Vec::new(),
                    env: None,
                    timeout: None,
                },
            },
        );
        ProjectSettings::override_global(settings, cx);
    });

    let (mcp_tool_calls_tx, mcp_tool_calls_rx) = mpsc::unbounded();
    let fake_transport = context_server::test::create_fake_transport(name, cx.executor())
        .on_request::<context_server::types::requests::Initialize, _>(move |_params| async move {
            context_server::types::InitializeResponse {
                protocol_version: context_server::types::ProtocolVersion(
                    context_server::types::LATEST_PROTOCOL_VERSION.to_string(),
                ),
                server_info: context_server::types::Implementation {
                    name: name.into(),
                    title: None,
                    version: "1.0.0".to_string(),
                    description: None,
                },
                capabilities: context_server::types::ServerCapabilities {
                    tools: Some(context_server::types::ToolsCapabilities {
                        list_changed: Some(true),
                    }),
                    ..Default::default()
                },
                meta: None,
            }
        })
        .on_request::<context_server::types::requests::ListTools, _>(move |_params| {
            let tools = tools.clone();
            async move {
                context_server::types::ListToolsResponse {
                    tools,
                    next_cursor: None,
                    meta: None,
                }
            }
        })
        .on_request::<context_server::types::requests::CallTool, _>(move |params| {
            let mcp_tool_calls_tx = mcp_tool_calls_tx.clone();
            async move {
                let (response_tx, response_rx) = oneshot::channel();
                mcp_tool_calls_tx
                    .unbounded_send((params, response_tx))
                    .unwrap();
                // The client times out and cancels the request before the
                // test responds — a cancelled response channel is the
                // normal end state for this server, not an error.
                response_rx
                    .await
                    .unwrap_or_else(|_| context_server::types::CallToolResponse {
                        content: vec![],
                        is_error: Some(true),
                        meta: None,
                        structured_content: None,
                    })
            }
        });
    context_server_store.update(cx, |store, cx| {
        store.start_server(
            Arc::new(ContextServer::new_with_timeout(
                ContextServerId(name.into()),
                Arc::new(fake_transport),
                Some(request_timeout),
            )),
            cx,
        );
    });
    cx.run_until_parked();
    mcp_tool_calls_rx
}

/// Pin (D-seam, `run_inner` retry classification — full path): when a
/// context-server tool call times out, the tool result surfaces the
/// timeout error to the model and the server sees exactly ONE request —
/// the timeout verdict bails immediately and does NOT enter the 30s
/// restart-and-retry loop. The transport-death half of the classification
/// (retry-eligible) is pinned at the predicate level in
/// `context_server_registry::tests::timeout_and_transport_death_classify_into_distinct_retry_verdicts`.
#[gpui::test]
async fn test_mcp_tool_timeout_does_not_retry(cx: &mut TestAppContext) {
    let ThreadTest {
        fake,
        model,
        thread,
        context_server_store,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;
    enable_all_context_servers_profile(&fs, cx).await;
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("test".into()), cx)
    });

    // A server with a 1s request timeout whose tool never responds.
    let mut mcp_tool_calls = setup_context_server_with_timeout(
        "slow_server",
        vec![plain_mcp_tool("slow_tool")],
        Duration::from_secs(1),
        &context_server_store,
        cx,
    );

    thread.update(cx, |thread, cx| {
        thread
            .send(ClientUserMessageId::new(), ["call the slow tool"], cx)
            .unwrap()
    });
    cx.run_until_parked();

    // Simulate the model calling the slow tool.
    let completion = fake
        .pending_completions()
        .pop()
        .expect("completion after send");
    assert_eq!(tool_names_for_completion(&completion), vec!["slow_tool"]);
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_1".into(),
            name: "slow_tool".into(),
            raw_input: json!({}).to_string(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    // Fire the 1s request timeout on the fake clock.
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();

    // The server saw exactly one request — the timeout verdict does not
    // trigger a restart-and-retry second call.
    let (params, _response_tx) = mcp_tool_calls
        .try_recv()
        .expect("the tool call was dispatched to the server");
    assert_eq!(params.name, "slow_tool");
    assert!(
        mcp_tool_calls.try_recv().is_err(),
        "a timeout must NOT trigger a second (retry) request — the server is alive but slow"
    );

    // The tool result surfaces the timeout error to the model.
    let completion = fake
        .pending_completions()
        .pop()
        .expect("completion after the tool result");
    let last_message = completion
        .messages
        .last()
        .expect("the tool result is fed back to the model");
    match last_message.content.first() {
        Some(MessageContent::ToolResult(result)) => {
            assert!(
                result.is_error,
                "the timed-out tool call must surface as an error"
            );
            let output = match &result.output {
                Some(serde_json::Value::String(text)) => text.clone(),
                Some(other) => other.to_string(),
                None => result
                    .content
                    .iter()
                    .find_map(|content| match content {
                        language_model::LanguageModelToolResultContent::Text(text) => {
                            Some(text.to_string())
                        }
                        _ => None,
                    })
                    .unwrap_or_default(),
            };
            assert!(
                output.contains("Context server request timeout"),
                "the error must name the timeout, got: {output:?}"
            );
        }
        other => panic!("expected a tool result message, got: {other:?}"),
    }
    fake.end_last(&model);
}

struct ThreadTest {
    model: LanguageModel,
    /// Serves `model`; unused with `TestModel::Sonnet4`.
    fake: Arc<FakeLanguageModelProvider>,
    thread: Entity<Thread>,
    project_context: Entity<ProjectContext>,
    context_server_store: Entity<ContextServerStore>,
    fs: Arc<FakeFs>,
}

enum TestModel {
    Sonnet4,
    Fake,
}

impl TestModel {
    fn id(&self) -> LanguageModelId {
        match self {
            TestModel::Sonnet4 => LanguageModelId("test-sonnet-latest".into()),
            TestModel::Fake => unreachable!(),
        }
    }
}

async fn setup(cx: &mut TestAppContext, model: TestModel) -> ThreadTest {
    cx.executor().allow_parking();

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.create_dir(paths::settings_file().parent().unwrap())
        .await
        .unwrap();
    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "default_profile": "test-profile",
                "profiles": {
                    "test-profile": {
                        "name": "Test Profile",
                        "tools": {
                            EchoTool::NAME: true,
                            DelayTool::NAME: true,
                            WordListTool::NAME: true,
                            ToolRequiringPermission::NAME: true,
                            ToolRequiringPermission2::NAME: true,
                            InfiniteTool::NAME: true,
                            CancellationAwareTool::NAME: true,
                            StreamingEchoTool::NAME: true,
                            StreamingJsonErrorContextTool::NAME: true,
                            StreamingFailingEchoTool::NAME: true,
                            TerminalTool::NAME: true,
                        }
                    }
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;

    let fake = cx.update(|cx| {
        settings::init(cx);

        let fake = match model {
            TestModel::Fake => LanguageModelRegistry::test(cx),
            TestModel::Sonnet4 => {
                <dyn fs::Fs>::set_global(fs.clone(), cx);
                gpui_tokio::init(cx);
                let http_client = ReqwestClient::user_agent("agent tests").unwrap();
                cx.set_http_client(Arc::new(http_client));
                let client = Client::production(cx);
                let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
                language_model::init(cx);
                RefreshLlmTokenListener::register(client.clone(), user_store.clone(), cx);
                language_models::init(user_store, client.clone(), cx);
                Arc::new(FakeLanguageModelProvider::default())
            }
        };

        watch_settings(fs.clone(), cx);
        fake
    });

    let templates = Templates::new();

    fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fs.clone(), [path!("/test").as_ref()], cx).await;

    let model = cx
        .update(|cx| {
            if let TestModel::Fake = model {
                Task::ready(fake.model("fake"))
            } else {
                let model_id = model.id();
                let models = LanguageModelRegistry::read_global(cx);
                let model = models
                    .available_models(cx)
                    .find(|model| model.id() == model_id)
                    .unwrap();

                let provider = models.provider(&model.provider_id()).unwrap();
                let authenticated = provider.authenticate(cx);

                cx.spawn(async move |_cx| {
                    authenticated.await.unwrap();
                    model
                })
            }
        })
        .await;

    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    // Thread::new snapshots the default profile, so load the watched settings first.
    cx.run_until_parked();
    let thread = cx.new(|cx| {
        Thread::new(
            project,
            project_context.clone(),
            context_server_registry,
            templates,
            Some(model.clone()),
            cx,
        )
    });
    ThreadTest {
        model,
        fake,
        thread,
        project_context,
        context_server_store,
        fs,
    }
}

#[cfg(test)]
#[ctor::ctor(unsafe)]
fn init_logger() {
    if std::env::var("RUST_LOG").is_ok() {
        env_logger::init();
    }
}

fn watch_settings(fs: Arc<dyn Fs>, cx: &mut App) {
    let fs = fs.clone();
    cx.spawn({
        async move |cx| {
            let (mut new_settings_content_rx, watcher_task) = settings::watch_config_file(
                cx.background_executor(),
                fs,
                paths::settings_file().clone(),
            );
            let _watcher_task = watcher_task;

            while let Some(new_settings_content) = new_settings_content_rx.next().await {
                cx.update(|cx| {
                    SettingsStore::update_global(cx, |settings, cx| {
                        settings.set_user_settings(&new_settings_content, cx)
                    })
                })
                .ok();
            }
        }
    })
    .detach();
}

fn tool_names_for_completion(completion: &LanguageModelRequest) -> Vec<String> {
    completion
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect()
}

fn setup_context_server(
    name: &'static str,
    tools: Vec<context_server::types::Tool>,
    context_server_store: &Entity<ContextServerStore>,
    cx: &mut TestAppContext,
) -> mpsc::UnboundedReceiver<(
    context_server::types::CallToolParams,
    oneshot::Sender<context_server::types::CallToolResponse>,
)> {
    cx.update(|cx| {
        let mut settings = ProjectSettings::get_global(cx).clone();
        settings.context_servers.insert(
            name.into(),
            project::project_settings::ContextServerSettings::Stdio {
                enabled: true,
                remote: false,
                command: ContextServerCommand {
                    path: "somebinary".into(),
                    args: Vec::new(),
                    env: None,
                    timeout: None,
                },
            },
        );
        ProjectSettings::override_global(settings, cx);
    });

    let (mcp_tool_calls_tx, mcp_tool_calls_rx) = mpsc::unbounded();
    let fake_transport = context_server::test::create_fake_transport(name, cx.executor())
        .on_request::<context_server::types::requests::Initialize, _>(move |_params| async move {
            context_server::types::InitializeResponse {
                protocol_version: context_server::types::ProtocolVersion(
                    context_server::types::LATEST_PROTOCOL_VERSION.to_string(),
                ),
                server_info: context_server::types::Implementation {
                    name: name.into(),
                    title: None,
                    version: "1.0.0".to_string(),
                    description: None,
                },
                capabilities: context_server::types::ServerCapabilities {
                    tools: Some(context_server::types::ToolsCapabilities {
                        list_changed: Some(true),
                    }),
                    ..Default::default()
                },
                meta: None,
            }
        })
        .on_request::<context_server::types::requests::ListTools, _>(move |_params| {
            let tools = tools.clone();
            async move {
                context_server::types::ListToolsResponse {
                    tools,
                    next_cursor: None,
                    meta: None,
                }
            }
        })
        .on_request::<context_server::types::requests::CallTool, _>(move |params| {
            let mcp_tool_calls_tx = mcp_tool_calls_tx.clone();
            async move {
                let (response_tx, response_rx) = oneshot::channel();
                mcp_tool_calls_tx
                    .unbounded_send((params, response_tx))
                    .unwrap();
                response_rx.await.unwrap()
            }
        });
    context_server_store.update(cx, |store, cx| {
        store.start_server(
            Arc::new(ContextServer::new(
                ContextServerId(name.into()),
                Arc::new(fake_transport),
            )),
            cx,
        );
    });
    cx.run_until_parked();
    mcp_tool_calls_rx
}

#[gpui::test]
async fn test_tokens_before_message(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    // First message
    let message_1_id = ClientUserMessageId::new();
    thread
        .update(cx, |thread, cx| {
            thread.send(message_1_id.clone(), ["First message"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Before any response, tokens_before_message should return None for first message
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.tokens_before_message(&message_1_id),
            None,
            "First message should have no tokens before it"
        );
    });

    // Complete first message with usage
    fake.send_last_text(&model, "Response 1");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 100,
            output_tokens: 50,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // First message still has no tokens before it
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.tokens_before_message(&message_1_id),
            None,
            "First message should still have no tokens before it after response"
        );
    });

    // Second message
    let message_2_id = ClientUserMessageId::new();
    thread
        .update(cx, |thread, cx| {
            thread.send(message_2_id.clone(), ["Second message"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Second message should have first message's input tokens before it
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.tokens_before_message(&message_2_id),
            Some(100),
            "Second message should have 100 tokens before it (from first request)"
        );
    });

    // Complete second message
    fake.send_last_text(&model, "Response 2");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 250, // Total for this request (includes previous context)
            output_tokens: 75,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Third message
    let message_3_id = ClientUserMessageId::new();
    thread
        .update(cx, |thread, cx| {
            thread.send(message_3_id.clone(), ["Third message"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Third message should have second message's input tokens (250) before it
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.tokens_before_message(&message_3_id),
            Some(250),
            "Third message should have 250 tokens before it (from second request)"
        );
        // Second message should still have 100
        assert_eq!(
            thread.tokens_before_message(&message_2_id),
            Some(100),
            "Second message should still have 100 tokens before it"
        );
        // First message still has none
        assert_eq!(
            thread.tokens_before_message(&message_1_id),
            None,
            "First message should still have no tokens before it"
        );
    });
}

#[gpui::test]
async fn test_tokens_before_message_after_truncate(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    // Set up three messages with responses
    let message_1_id = ClientUserMessageId::new();
    thread
        .update(cx, |thread, cx| {
            thread.send(message_1_id.clone(), ["Message 1"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(&model, "Response 1");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 100,
            output_tokens: 50,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    let message_2_id = ClientUserMessageId::new();
    thread
        .update(cx, |thread, cx| {
            thread.send(message_2_id.clone(), ["Message 2"], cx)
        })
        .unwrap();
    cx.run_until_parked();
    fake.send_last_text(&model, "Response 2");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(language_model::TokenUsage {
            input_tokens: 250,
            output_tokens: 75,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Verify initial state
    thread.read_with(cx, |thread, _| {
        assert_eq!(thread.tokens_before_message(&message_2_id), Some(100));
    });

    // Truncate at message 2 (removes message 2 and everything after)
    thread
        .update(cx, |thread, cx| thread.truncate(message_2_id.clone(), cx))
        .unwrap();
    cx.run_until_parked();

    // After truncation, message_2_id no longer exists, so lookup should return None
    thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.tokens_before_message(&message_2_id),
            None,
            "After truncation, message 2 no longer exists"
        );
        // Message 1 still exists but has no tokens before it
        assert_eq!(
            thread.tokens_before_message(&message_1_id),
            None,
            "First message still has no tokens before it"
        );
    });
}

#[gpui::test]
async fn test_terminal_tool_permission_rules(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({})).await;
    let project = Project::test(fs, ["/root".as_ref()], cx).await;

    // Test 1: Deny rule blocks command
    {
        let environment = Rc::new(cx.update(|cx| {
            FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
        }));

        cx.update(|cx| {
            let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
            settings.tool_permissions.tools.insert(
                TerminalTool::NAME.into(),
                agent_settings::ToolRules {
                    default: Some(settings::ToolPermissionMode::Confirm),
                    always_allow: vec![],
                    always_deny: vec![
                        agent_settings::CompiledRegex::new(r"rm\s+-rf", false).unwrap(),
                    ],
                    always_confirm: vec![],
                    invalid_patterns: vec![],
                },
            );
            agent_settings::AgentSettings::override_global(settings, cx);
        });

        #[allow(clippy::arc_with_non_send_sync)]
        let tool = Arc::new(crate::TerminalTool::new(project.clone(), environment));
        let (event_stream, _rx) = crate::ToolCallEventStream::test();

        let task = cx.update(|cx| {
            tool.run(
                ToolInput::resolved(crate::TerminalToolInput {
                    command: "rm -rf /".to_string(),
                    cd: ".".to_string(),
                    timeout_ms: None,
                    ..Default::default()
                }),
                event_stream,
                cx,
            )
        });

        let result = task.await;
        assert!(
            result.is_err(),
            "expected command to be blocked by deny rule"
        );
        let err_msg = result.unwrap_err().to_lowercase();
        assert!(
            err_msg.contains("blocked"),
            "error should mention the command was blocked"
        );
    }

    // Test 2: Allow rule skips confirmation (and overrides default: Deny)
    {
        let environment = Rc::new(cx.update(|cx| {
            FakeThreadEnvironment::default()
                .with_terminal(FakeTerminalHandle::new_with_immediate_exit(cx, 0))
        }));

        cx.update(|cx| {
            let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
            settings.tool_permissions.tools.insert(
                TerminalTool::NAME.into(),
                agent_settings::ToolRules {
                    default: Some(settings::ToolPermissionMode::Deny),
                    always_allow: vec![
                        agent_settings::CompiledRegex::new(r"^echo\s", false).unwrap(),
                    ],
                    always_deny: vec![],
                    always_confirm: vec![],
                    invalid_patterns: vec![],
                },
            );
            agent_settings::AgentSettings::override_global(settings, cx);
        });

        #[allow(clippy::arc_with_non_send_sync)]
        let tool = Arc::new(crate::TerminalTool::new(project.clone(), environment));
        let (event_stream, mut rx) = crate::ToolCallEventStream::test();

        let task = cx.update(|cx| {
            tool.run(
                ToolInput::resolved(crate::TerminalToolInput {
                    command: "echo hello".to_string(),
                    cd: ".".to_string(),
                    timeout_ms: None,
                    ..Default::default()
                }),
                event_stream,
                cx,
            )
        });

        let update = rx.expect_update_fields().await;
        assert!(
            update.content.value().iter().any(|blocks| {
                blocks
                    .iter()
                    .any(|c| matches!(c, acp_v2::ToolCallContent::Terminal(_)))
            }),
            "expected terminal content (allow rule should skip confirmation and override default deny)"
        );

        let result = task.await;
        assert!(
            result.is_ok(),
            "expected command to succeed without confirmation"
        );
    }

    // Test 3: global default: allow does NOT override always_confirm patterns
    {
        let environment = Rc::new(cx.update(|cx| {
            FakeThreadEnvironment::default()
                .with_terminal(FakeTerminalHandle::new_with_immediate_exit(cx, 0))
        }));

        cx.update(|cx| {
            let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
            settings.tool_permissions.default = settings::ToolPermissionMode::Allow;
            settings.tool_permissions.tools.insert(
                TerminalTool::NAME.into(),
                agent_settings::ToolRules {
                    default: Some(settings::ToolPermissionMode::Allow),
                    always_allow: vec![],
                    always_deny: vec![],
                    always_confirm: vec![
                        agent_settings::CompiledRegex::new(r"sudo", false).unwrap(),
                    ],
                    invalid_patterns: vec![],
                },
            );
            agent_settings::AgentSettings::override_global(settings, cx);
        });

        #[allow(clippy::arc_with_non_send_sync)]
        let tool = Arc::new(crate::TerminalTool::new(project.clone(), environment));
        let (event_stream, mut rx) = crate::ToolCallEventStream::test();

        let _task = cx.update(|cx| {
            tool.run(
                ToolInput::resolved(crate::TerminalToolInput {
                    command: "sudo rm file".to_string(),
                    cd: ".".to_string(),
                    timeout_ms: None,
                    ..Default::default()
                }),
                event_stream,
                cx,
            )
        });

        // With global default: allow, confirm patterns are still respected
        // The expect_authorization() call will panic if no authorization is requested,
        // which validates that the confirm pattern still triggers confirmation
        let _auth = rx.expect_authorization().await;

        drop(_task);
    }

    // Test 4: tool-specific default: deny is respected even with global default: allow
    {
        let environment = Rc::new(cx.update(|cx| {
            FakeThreadEnvironment::default()
                .with_terminal(FakeTerminalHandle::new_with_immediate_exit(cx, 0))
        }));

        cx.update(|cx| {
            let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
            settings.tool_permissions.default = settings::ToolPermissionMode::Allow;
            settings.tool_permissions.tools.insert(
                TerminalTool::NAME.into(),
                agent_settings::ToolRules {
                    default: Some(settings::ToolPermissionMode::Deny),
                    always_allow: vec![],
                    always_deny: vec![],
                    always_confirm: vec![],
                    invalid_patterns: vec![],
                },
            );
            agent_settings::AgentSettings::override_global(settings, cx);
        });

        #[allow(clippy::arc_with_non_send_sync)]
        let tool = Arc::new(crate::TerminalTool::new(project.clone(), environment));
        let (event_stream, _rx) = crate::ToolCallEventStream::test();

        let task = cx.update(|cx| {
            tool.run(
                ToolInput::resolved(crate::TerminalToolInput {
                    command: "echo hello".to_string(),
                    cd: ".".to_string(),
                    timeout_ms: None,
                    ..Default::default()
                }),
                event_stream,
                cx,
            )
        });

        // tool-specific default: deny is respected even with global default: allow
        let result = task.await;
        assert!(
            result.is_err(),
            "expected command to be blocked by tool-specific deny default"
        );
        let err_msg = result.unwrap_err().to_lowercase();
        assert!(
            err_msg.contains("disabled"),
            "error should mention the tool is disabled, got: {err_msg}"
        );
    }
}

#[gpui::test]
async fn test_ask_user_elicitation_references_scoped_tool_call_id(cx: &mut TestAppContext) {
    let fake = init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store
                .set_user_settings(
                    &json!({
                        "agent": {
                            "profiles": {
                                "ask-user": {
                                    "name": "Ask User",
                                    "tools": { AskUserTool::NAME: true }
                                }
                            }
                        }
                    })
                    .to_string(),
                    cx,
                )
                .result()
                .expect("test settings should parse");
        });
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/", json!({ "a": {} })).await;
    let project = Project::test(fs.clone(), [path!("/a").as_ref()], cx).await;
    let thread_store = cx.new(|cx| ThreadStore::new(cx));
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store.clone(), Templates::new(), fs.clone(), cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));

    let acp_thread = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
    let thread = agent.read_with(cx, |agent, _| {
        agent.sessions.get(&session_id).unwrap().thread.clone()
    });
    let model = fake.model("thread");
    thread.update(cx, |thread, cx| {
        thread.set_model(model.clone(), cx);
        thread.set_profile(AgentProfileId("ask-user".into()), cx);
    });
    cx.run_until_parked();

    let send = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["Prompt".into()], cx)
    });
    cx.run_until_parked();
    let ask_user_input = AskUserToolInput {
        question: "Which directory should we explore?".to_string(),
        options: Vec::new(),
        allow_free_text: true,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "call_1".into(),
            name: AskUserTool::NAME.into(),
            raw_input: serde_json::to_string(&ask_user_input).unwrap(),
            input: language_model::LanguageModelToolUseInput::Json(
                serde_json::to_value(&ask_user_input).unwrap(),
            ),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    let (tool_call_id, elicitation_id) = acp_thread.read_with(cx, |thread, _| {
        let tool_call_id = thread
            .entries()
            .iter()
            .find_map(|entry| match entry {
                AgentThreadEntry::ToolCall(tool_call) => Some(tool_call.id.clone()),
                _ => None,
            })
            .expect("ask_user tool call should be rendered");
        let elicitation_id = thread
            .entries()
            .iter()
            .find_map(|entry| match entry {
                AgentThreadEntry::Elicitation(id) => Some(id.clone()),
                _ => None,
            })
            .expect("ask_user elicitation should be rendered");
        let (_, elicitation) = thread
            .elicitation(&elicitation_id)
            .expect("elicitation should be stored");
        let acp_v2::ElicitationScope::Session(scope) = elicitation.request.scope() else {
            panic!("ask_user elicitation should be session-scoped");
        };
        assert_ne!(tool_call_id, acp_v2::ToolCallId::new("call_1"));
        assert_eq!(
            scope.tool_call_id.as_ref().map(|id| &id.0),
            Some(&tool_call_id.0),
            "the elicitation must reference the tool card's scoped id"
        );
        (tool_call_id, elicitation_id)
    });

    acp_thread.update(cx, |thread, cx| {
        thread.respond_to_elicitation(
            &elicitation_id,
            acp_v2::CreateElicitationResponse::new(acp_v2::ElicitationAction::Accept(
                acp_v2::ElicitationAcceptAction::new().content(
                    agent_client_protocol::schema::IndexMap::from([(
                        "other".to_string(),
                        acp_v2::ElicitationContentValue::from("delve into src"),
                    )]),
                ),
            )),
            cx,
        );
    });
    cx.run_until_parked();

    acp_thread.read_with(cx, |thread, _| {
        let tool_call_entry = thread
            .entries()
            .iter()
            .find(|entry| {
                matches!(entry, AgentThreadEntry::ToolCall(tool_call) if tool_call.id == tool_call_id)
            })
            .expect("ask_user tool call should still be present");
        assert!(
            thread.is_user_authored_scroll_target(tool_call_entry),
            "the answered ask_user tool call should be a scroll-to-user-message target"
        );
    });

    fake.send_last_text(&model, "Exploring src");
    fake.end_last(&model);
    send.await.unwrap();
}

struct DelegationPromptHost;

impl NativeGoalHost for DelegationPromptHost {
    fn prepare_delegation(
        &self,
        _actor: hkask_types::WebID,
        _native_thread_actor: bool,
        contract: &hkask_kata_kanban::DelegationContract,
    ) -> std::result::Result<NativeDelegationPrompt, String> {
        Ok(NativeDelegationPrompt {
            message: "Approve the exact synthetic delegation envelope".into(),
            board_id: "board-1".into(),
            goal_id: "goal-1".into(),
            spec_digest: contract.task.specification_digest.clone(),
        })
    }

    fn prepare(
        &self,
        _goal_id: &str,
        _actor: hkask_types::WebID,
        _evidence: &[NativeGoalEvidence],
        _correction: bool,
    ) -> std::result::Result<NativeGoalPrompt, String> {
        Err("not used by this delegation fixture".into())
    }

    fn submit(
        &self,
        _submission: NativeGoalSubmission,
    ) -> std::result::Result<serde_json::Value, String> {
        Err("not used by this delegation fixture".into())
    }
}

fn tool_delegation_contract() -> hkask_kata_kanban::DelegationContract {
    serde_json::from_str(include_str!(
        "../../../../kask/registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
    ))
    .expect("co-managed contract fixture")
}

#[gpui::test]
async fn native_delegation_approval_requires_envelope_and_assignment(cx: &mut TestAppContext) {
    init_test(cx);
    let host = Arc::new(DelegationPromptHost);
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let approval = cx.spawn(async move |mut cx| {
        approve_delegation(tool_delegation_contract(), stream, host, &mut cx).await
    });

    let envelope = receiver.expect_authorization().await;
    envelope
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("approve_envelope"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ))
        .expect("envelope response");
    let assignment = receiver.expect_authorization().await;
    assignment
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("approve_assignment"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ))
        .expect("assignment response");

    let approved = approval.await.expect("both native approvals");
    approved.validate().expect("valid approved bundle");
    assert_eq!(approved.approvals.len(), 2);
    assert_eq!(approved.native_bindings.len(), 2);
    assert_eq!(
        approved.approvals[0].kind,
        hkask_kata_kanban::ApprovalKind::Envelope
    );
    assert_eq!(
        approved.approvals[1].kind,
        hkask_kata_kanban::ApprovalKind::Assignment
    );
}

#[gpui::test]
async fn durable_spawn_rejection_creates_no_child(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("must-not-exist"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let result = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(SpawnAgentToolInput {
                label: "Synthetic worker".into(),
                message: "bounded work".into(),
                session_id: None,
                model: None,
                prompt_variant: crate::harness_profile::PromptVariant::Full,
                isolate_memory: true,
                report_contract: true,
                delegation_contract: Some(tool_delegation_contract()),
            }),
            stream,
            cx,
        )
    });

    let envelope = receiver.expect_authorization().await;
    envelope
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("reject_envelope"),
            acp_v2::PermissionOptionKind::RejectOnce,
        ))
        .expect("rejection response");
    let Err(SpawnAgentToolOutput::Error { error, .. }) = result.await else {
        panic!("rejected durable spawn must fail");
    };
    assert!(error.contains("no child was created"), "{error}");
    assert!(
        environment.subagent_models().is_empty(),
        "rejection must happen before create_subagent"
    );
}

#[gpui::test]
async fn durable_spawn_delegate_mismatch_creates_no_child(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("must-not-exist"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let keepalive = stream.clone();
    let result = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(SpawnAgentToolInput {
                label: "Synthetic worker".into(),
                message: "bounded work".into(),
                session_id: None,
                model: None,
                prompt_variant: crate::harness_profile::PromptVariant::Full,
                isolate_memory: true,
                report_contract: false,
                delegation_contract: Some(tool_delegation_contract()),
            }),
            stream,
            cx,
        )
    });

    cx.run_until_parked();
    assert!(
        receiver.expect_authorization().now_or_never().is_none(),
        "delegate mismatch must not reach the native prompt"
    );
    let Err(SpawnAgentToolOutput::Error { error, .. }) = result
        .now_or_never()
        .expect("delegate mismatch refuses immediately")
    else {
        panic!("delegate mismatch must fail");
    };
    assert!(
        error.contains("does not match the delegation contract"),
        "{error}"
    );
    assert!(environment.subagent_models().is_empty());
    drop(keepalive);
}

#[gpui::test]
async fn durable_spawn_checkpoint_contract_reaches_native_approval(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("must-not-exist"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let keepalive = stream.clone();
    let mut contract = tool_delegation_contract();
    contract.checkpoints = serde_json::from_value(serde_json::json!([{
        "checkpoint_id": "checkpoint-1",
        "description": "A consequential checkpoint outside Phase 2A",
        "consequential": true,
        "required_approver": "human",
        "evidence_required": [],
        "on_timeout": "suspend"
    }]))
    .expect("checkpoint fixture");
    contract
        .authority
        .tools
        .push(hkask_kata_kanban::DelegationToolIdentity::Builtin {
            name: "ask_user".into(),
        });
    let result = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(SpawnAgentToolInput {
                label: "Synthetic worker".into(),
                message: "bounded work".into(),
                session_id: None,
                model: None,
                prompt_variant: crate::harness_profile::PromptVariant::Full,
                isolate_memory: true,
                report_contract: true,
                delegation_contract: Some(contract),
            }),
            stream,
            cx,
        )
    });

    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success {
        delegation: Some(approved),
        ..
    }) = result.await
    else {
        panic!("checkpoint contracts must be approvable under S3");
    };
    approved.validate().expect("valid checkpoint contract");
    assert_eq!(approved.contract.checkpoints.len(), 1);
    let runtimes = environment.delegation_runtimes();
    assert_eq!(runtimes.len(), 1);
    assert_eq!(runtimes[0].approved.contract.checkpoints.len(), 1);
    drop(keepalive);
}

#[gpui::test]
async fn durable_spawn_returns_and_persists_approved_delegation(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("approved-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let result = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(SpawnAgentToolInput {
                label: "Synthetic worker".into(),
                message: "bounded work".into(),
                session_id: None,
                model: None,
                prompt_variant: crate::harness_profile::PromptVariant::Full,
                isolate_memory: true,
                report_contract: true,
                delegation_contract: Some(tool_delegation_contract()),
            }),
            stream,
            cx,
        )
    });

    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        assert_eq!(
            authorization.kind,
            acp_thread::AuthorizationKind::ActionChoice
        );
        assert_eq!(
            authorization.tool_call.title,
            MaybeUndefined::Value(format!("Delegation {kind} approval"))
        );
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success {
        session_id,
        delegation: Some(approved),
        ..
    }) = result.await
    else {
        panic!("approved durable spawn must succeed with a delegation bundle");
    };
    assert_eq!(session_id, acp_v2::SessionId::new("approved-subagent"));
    approved.validate().expect("valid returned bundle");
    let persisted = environment.approved_delegations();
    assert_eq!(persisted.len(), 1);
    persisted[0].validate().expect("valid persisted bundle");
    assert_eq!(persisted[0], approved);

    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let replay = database
        .verify_delegation_ledger(execution_key_for_contract(&tool_delegation_contract()))
        .await
        .expect("ledger replay");
    let kinds: Vec<_> = replay.events.iter().map(|event| event.kind).collect();
    assert_eq!(
        kinds,
        vec![
            crate::delegation_ledger::DelegationEventKind::EnvelopeApproved,
            crate::delegation_ledger::DelegationEventKind::AssignmentApproved,
            crate::delegation_ledger::DelegationEventKind::Spawned,
            crate::delegation_ledger::DelegationEventKind::ExecutionTerminated,
        ]
    );
}

#[gpui::test]
async fn test_spawn_agent_tool_forwards_explicit_model(cx: &mut TestAppContext) {
    init_test(cx);

    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("subagent-id"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new(environment.clone()));
    let (event_stream, _rx) = ToolCallEventStream::test();

    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(SpawnAgentToolInput {
                    label: "task".to_string(),
                    message: "prompt".to_string(),
                    session_id: None,
                    model: Some("fake-corp/cheap-model".to_string()),
                    prompt_variant: crate::harness_profile::PromptVariant::Full,
                    isolate_memory: false,
                    report_contract: false,
                    delegation_contract: None,
                }),
                event_stream,
                cx,
            )
        })
        .await;

    assert!(matches!(result, Ok(SpawnAgentToolOutput::Success { .. })));
    assert_eq!(
        environment.subagent_models(),
        vec![Some(AgentModelId::from(
            "fake-corp/cheap-model".to_string()
        ))]
    );
}

#[gpui::test]
async fn test_spawn_agent_tool_rejects_model_when_resuming(cx: &mut TestAppContext) {
    init_test(cx);

    let environment = Rc::new(FakeThreadEnvironment::default());
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new(environment));
    let (event_stream, _rx) = ToolCallEventStream::test();

    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(SpawnAgentToolInput {
                    label: "task".to_string(),
                    message: "prompt".to_string(),
                    session_id: Some(acp_v2::SessionId::new("subagent-id")),
                    model: Some("fake-corp/other-model".to_string()),
                    prompt_variant: crate::harness_profile::PromptVariant::Full,
                    isolate_memory: false,
                    report_contract: false,
                    delegation_contract: None,
                }),
                event_stream,
                cx,
            )
        })
        .await;

    let Err(SpawnAgentToolOutput::Error { error, .. }) = result else {
        panic!("expected model override on resumed session to fail");
    };
    assert_eq!(
        error,
        "model cannot be changed when resuming a subagent session"
    );
}

#[gpui::test]
async fn test_subagent_tool_call_end_to_end(cx: &mut TestAppContext) {
    let fake = init_test(cx);
    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/",
        json!({
            "a": {
                "b.md": "Lorem"
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/a").as_ref()], cx).await;
    let thread_store = cx.new(|cx| ThreadStore::new(cx));
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store.clone(), Templates::new(), fs.clone(), cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));

    let acp_thread = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
    let thread = agent.read_with(cx, |agent, _| {
        agent.sessions.get(&session_id).unwrap().thread.clone()
    });
    let model = fake.model("thread");

    // Ensure empty threads are not saved, even if they get mutated.
    thread.update(cx, |thread, cx| {
        thread.set_model(model.clone(), cx);
    });
    cx.run_until_parked();

    let send = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["Prompt".into()], cx)
    });
    cx.run_until_parked();
    let request = fake.pending_completions_for(&model).pop().unwrap();
    fake.send_text(&model, &request, "spawning subagent");
    let subagent_tool_input = SpawnAgentToolInput {
        label: "label".to_string(),
        message: "subagent task prompt".to_string(),
        session_id: None,
        model: None,
        prompt_variant: crate::harness_profile::PromptVariant::Full,
        isolate_memory: false,
        report_contract: false,
        delegation_contract: None,
    };
    let subagent_tool_use = LanguageModelToolUse {
        id: "subagent_1".into(),
        name: SpawnAgentTool::NAME.into(),
        raw_input: serde_json::to_string(&subagent_tool_input).unwrap(),
        input: language_model::LanguageModelToolUseInput::Json(
            serde_json::to_value(&subagent_tool_input).unwrap(),
        ),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_event(
        &model,
        &request,
        LanguageModelCompletionEvent::ToolUse(subagent_tool_use),
    );
    fake.end_stream(&model, &request);

    cx.run_until_parked();

    let subagent_session_id = thread.read_with(cx, |thread, cx| {
        thread
            .running_subagent_ids(cx)
            .get(0)
            .expect("subagent thread should be running")
            .clone()
    });

    let subagent_thread = agent.read_with(cx, |agent, _cx| {
        agent
            .sessions
            .get(&subagent_session_id)
            .expect("subagent session should exist")
            .acp_thread
            .upgrade()
            .expect("subagent thread should be alive")
    });
    acp_thread.read_with(cx, |parent, _| {
        assert_eq!(
            parent.subagent(&subagent_session_id),
            Some(subagent_thread.clone()),
            "the parent thread owns the spawned subagent"
        );
    });

    let request = fake.pending_completions_for(&model).pop().unwrap();
    fake.send_text(&model, &request, "subagent task response");
    fake.end_stream(&model, &request);

    cx.run_until_parked();

    assert_eq!(
        subagent_thread.read_with(cx, |thread, cx| thread.to_markdown(cx)),
        indoc! {"
            ## User

            subagent task prompt

            ## Assistant

            subagent task response

        "}
    );

    let request = fake.pending_completions_for(&model).pop().unwrap();
    fake.send_text(&model, &request, "Response");
    fake.end_stream(&model, &request);

    send.await.unwrap();

    assert_eq!(
        acp_thread.read_with(cx, |thread, cx| thread.to_markdown(cx)),
        indoc! {r#"
            ## User

            Prompt

            ## Assistant

            spawning subagent

            **Tool Call: label**
            Status: Completed

            subagent task response

            ## Assistant

            Response

        "#},
    );
}

#[gpui::test]
async fn test_subagent_tool_output_does_not_include_thinking(cx: &mut TestAppContext) {
    let fake = init_test(cx);
    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/",
        json!({
            "a": {
                "b.md": "Lorem"
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/a").as_ref()], cx).await;
    let thread_store = cx.new(|cx| ThreadStore::new(cx));
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store.clone(), Templates::new(), fs.clone(), cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));

    let acp_thread = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
    let thread = agent.read_with(cx, |agent, _| {
        agent.sessions.get(&session_id).unwrap().thread.clone()
    });
    let model = fake.model("thread");

    // Ensure empty threads are not saved, even if they get mutated.
    thread.update(cx, |thread, cx| {
        thread.set_model(model.clone(), cx);
    });
    cx.run_until_parked();

    let send = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["Prompt".into()], cx)
    });
    cx.run_until_parked();
    let request = fake.pending_completions_for(&model).pop().unwrap();
    fake.send_text(&model, &request, "spawning subagent");
    let subagent_tool_input = SpawnAgentToolInput {
        label: "label".to_string(),
        message: "subagent task prompt".to_string(),
        session_id: None,
        model: None,
        prompt_variant: crate::harness_profile::PromptVariant::Full,
        isolate_memory: false,
        report_contract: false,
        delegation_contract: None,
    };
    let subagent_tool_use = LanguageModelToolUse {
        id: "subagent_1".into(),
        name: SpawnAgentTool::NAME.into(),
        raw_input: serde_json::to_string(&subagent_tool_input).unwrap(),
        input: language_model::LanguageModelToolUseInput::Json(
            serde_json::to_value(&subagent_tool_input).unwrap(),
        ),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_event(
        &model,
        &request,
        LanguageModelCompletionEvent::ToolUse(subagent_tool_use),
    );
    fake.end_stream(&model, &request);

    cx.run_until_parked();

    let subagent_session_id = thread.read_with(cx, |thread, cx| {
        thread
            .running_subagent_ids(cx)
            .get(0)
            .expect("subagent thread should be running")
            .clone()
    });

    let subagent_thread = agent.read_with(cx, |agent, _cx| {
        agent
            .sessions
            .get(&subagent_session_id)
            .expect("subagent session should exist")
            .acp_thread
            .upgrade()
            .expect("subagent thread should be alive")
    });

    let request = fake.pending_completions_for(&model).pop().unwrap();
    fake.send_text(&model, &request, "subagent task response 1");
    fake.send_event(
        &model,
        &request,
        LanguageModelCompletionEvent::Thinking {
            text: "thinking more about the subagent task".into(),
            signature: None,
        },
    );
    fake.send_text(&model, &request, "subagent task response 2");
    fake.end_stream(&model, &request);

    cx.run_until_parked();

    assert_eq!(
        subagent_thread.read_with(cx, |thread, cx| thread.to_markdown(cx)),
        indoc! {"
            ## User

            subagent task prompt

            ## Assistant

            subagent task response 1

            <thinking>
            thinking more about the subagent task
            </thinking>

            subagent task response 2

        "}
    );

    let request = fake.pending_completions_for(&model).pop().unwrap();
    fake.send_text(&model, &request, "Response");
    fake.end_stream(&model, &request);

    send.await.unwrap();

    assert_eq!(
        acp_thread.read_with(cx, |thread, cx| thread.to_markdown(cx)),
        indoc! {r#"
            ## User

            Prompt

            ## Assistant

            spawning subagent

            **Tool Call: label**
            Status: Completed

            subagent task response 1

            subagent task response 2

            ## Assistant

            Response

        "#},
    );
}

#[gpui::test]
async fn test_subagent_tool_call_cancellation_during_task_prompt(cx: &mut TestAppContext) {
    let fake = init_test(cx);
    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/",
        json!({
            "a": {
                "b.md": "Lorem"
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/a").as_ref()], cx).await;
    let thread_store = cx.new(|cx| ThreadStore::new(cx));
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store.clone(), Templates::new(), fs.clone(), cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));

    let acp_thread = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
    let thread = agent.read_with(cx, |agent, _| {
        agent.sessions.get(&session_id).unwrap().thread.clone()
    });
    let model = fake.model("fake");

    // Ensure empty threads are not saved, even if they get mutated.
    thread.update(cx, |thread, cx| {
        thread.set_model(model.clone(), cx);
    });
    cx.run_until_parked();

    let send = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["Prompt".into()], cx)
    });
    cx.run_until_parked();
    let request = fake.pending_completions_for(&model).pop().unwrap();
    fake.send_text(&model, &request, "spawning subagent");
    let subagent_tool_input = SpawnAgentToolInput {
        label: "label".to_string(),
        message: "subagent task prompt".to_string(),
        session_id: None,
        model: None,
        prompt_variant: crate::harness_profile::PromptVariant::Full,
        isolate_memory: false,
        report_contract: false,
        delegation_contract: None,
    };
    let subagent_tool_use = LanguageModelToolUse {
        id: "subagent_1".into(),
        name: SpawnAgentTool::NAME.into(),
        raw_input: serde_json::to_string(&subagent_tool_input).unwrap(),
        input: language_model::LanguageModelToolUseInput::Json(
            serde_json::to_value(&subagent_tool_input).unwrap(),
        ),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_event(
        &model,
        &request,
        LanguageModelCompletionEvent::ToolUse(subagent_tool_use),
    );
    fake.end_stream(&model, &request);

    cx.run_until_parked();

    let subagent_session_id = thread.read_with(cx, |thread, cx| {
        thread
            .running_subagent_ids(cx)
            .get(0)
            .expect("subagent thread should be running")
            .clone()
    });
    let subagent_acp_thread = agent.read_with(cx, |agent, _cx| {
        agent
            .sessions
            .get(&subagent_session_id)
            .expect("subagent session should exist")
            .acp_thread
            .upgrade()
            .expect("subagent thread should be alive")
    });

    // fake.send_last_text(&model, "subagent task response");
    // fake.end_last(&model);

    // cx.run_until_parked();

    acp_thread
        .update(cx, |thread, cx| thread.cancel(cx))
        .await
        .expect("cancellation succeeds");

    cx.run_until_parked();

    send.await.unwrap();

    acp_thread.read_with(cx, |thread, cx| {
        assert_eq!(thread.status(), ThreadStatus::Idle);
        assert_eq!(
            thread.to_markdown(cx),
            indoc! {"
                ## User

                Prompt

                ## Assistant

                spawning subagent

                **Tool Call: label**
                Status: Canceled

            "}
        );
    });
    subagent_acp_thread.read_with(cx, |thread, cx| {
        assert_eq!(thread.status(), ThreadStatus::Idle);
        assert_eq!(
            thread.to_markdown(cx),
            indoc! {"
                ## User

                subagent task prompt

            "}
        );
    });
}

#[gpui::test]
async fn test_subagent_tool_resume_session(cx: &mut TestAppContext) {
    check_subagent_tool_resume_session(false, cx).await;
}

#[gpui::test]
async fn test_subagent_tool_resume_session_after_reopen(cx: &mut TestAppContext) {
    check_subagent_tool_resume_session(true, cx).await;
}

async fn check_subagent_tool_resume_session(reopen: bool, cx: &mut TestAppContext) {
    let fake = init_test(cx);
    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/",
        json!({
            "a": {
                "b.md": "Lorem"
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/a").as_ref()], cx).await;
    let thread_store = cx.new(|cx| ThreadStore::new(cx));
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store.clone(), Templates::new(), fs.clone(), cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));

    let acp_thread = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
    let thread = agent.read_with(cx, |agent, _| {
        agent.sessions.get(&session_id).unwrap().thread.clone()
    });
    let model = fake.model("fake");
    let send_child_tool = |label: &str, message: &str, resume_id, cx: &mut TestAppContext| {
        cx.run_until_parked();
        let requests = fake.pending_completions_for(&model);
        assert_eq!(requests.len(), 1, "expected one parent model request");
        let request = &requests[0];
        let input = SpawnAgentToolInput {
            label: label.to_string(),
            message: message.to_string(),
            session_id: resume_id,
            model: None,
            prompt_variant: crate::harness_profile::PromptVariant::Full,
            isolate_memory: false,
            report_contract: false,
            delegation_contract: None,
        };
        fake.send_event(
            &model,
            request,
            LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
                id: label.into(),
                name: SpawnAgentTool::NAME.into(),
                raw_input: serde_json::to_string(&input).unwrap(),
                input: language_model::LanguageModelToolUseInput::Json(
                    serde_json::to_value(input).unwrap(),
                ),
                is_input_complete: true,
                thought_signature: None,
            }),
        );
        fake.end_stream(&model, request);
        cx.run_until_parked();
    };
    let respond = |text: &str, cx: &mut TestAppContext| {
        let requests = fake.pending_completions_for(&model);
        assert_eq!(requests.len(), 1, "expected one model request for {text}");
        fake.send_text(&model, &requests[0], text);
        fake.end_stream(&model, &requests[0]);
        cx.run_until_parked();
    };

    thread.update(cx, |thread, cx| {
        thread.set_model(model.clone(), cx);
    });
    cx.run_until_parked();

    // === First turn: create subagent ===
    let send = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["First prompt".into()], cx)
    });
    send_child_tool("initial-task", "do the first task", None, cx);

    let subagent_session_id = thread.read_with(cx, |thread, cx| {
        thread
            .running_subagent_ids(cx)
            .get(0)
            .expect("subagent thread should be running")
            .clone()
    });

    let subagent_acp_thread = agent.read_with(cx, |agent, _cx| {
        agent
            .sessions
            .get(&subagent_session_id)
            .expect("subagent session should exist")
            .acp_thread
            .upgrade()
            .expect("subagent thread should be alive")
    });

    respond("first task response", cx);
    respond("First response", cx);

    send.await.unwrap();

    // Verify subagent is no longer running
    thread.read_with(cx, |thread, cx| {
        assert!(
            thread.running_subagent_ids(cx).is_empty(),
            "subagent should not be running after completion"
        );
    });

    let (acp_thread, thread, live_child, sibling_id) = if reopen {
        let send = cx.update(|cx| {
            connection.send_and_wait_for_completion(
                acp_thread.clone(),
                vec!["Sibling prompt".into()],
                cx,
            )
        });
        send_child_tool("sibling-task", "do the sibling task", None, cx);
        let sibling_id = thread.read_with(cx, |thread, cx| {
            let running = thread.running_subagent_ids(cx);
            assert_eq!(running.len(), 1);
            assert_ne!(running[0], subagent_session_id);
            running[0].clone()
        });
        let original_sibling = agent.read_with(cx, |agent, _| {
            agent.sessions.get(&sibling_id).unwrap().acp_thread.clone()
        });
        respond("sibling task response", cx);
        respond("Sibling parent response", cx);
        send.await.unwrap();

        let release = cx.update(|cx| {
            let probe = SessionReleaseProbe::arm(
                &connection,
                [
                    session_id.clone(),
                    subagent_session_id.clone(),
                    sibling_id.clone(),
                ],
                cx,
            )
            .unwrap();
            assert!(
                !probe.drained(cx).unwrap(),
                "live parent must not count as released"
            );
            probe
        });
        let original_parent = acp_thread.downgrade();
        let original_child = subagent_acp_thread.downgrade();
        drop(subagent_acp_thread);
        drop(thread);
        drop(acp_thread);
        release_dropped_entities(cx);
        assert!(original_parent.upgrade().is_none());
        assert!(original_child.upgrade().is_none());
        assert!(original_sibling.upgrade().is_none());
        cx.update(|cx| assert!(release.drained(cx).unwrap()));

        let restored = agent
            .update(cx, |agent, cx| {
                agent.open_thread(session_id.clone(), project.clone(), cx)
            })
            .await
            .unwrap();
        restored.read_with(cx, |thread, cx| {
            assert_eq!(thread.session_id(), &session_id);
            let replay = thread.to_markdown(cx);
            let expected = [
                "First prompt",
                "First response",
                "Sibling prompt",
                "Sibling parent response",
            ];
            let restored_messages = replay
                .lines()
                .filter(|line| expected.contains(line))
                .collect::<Vec<_>>();
            assert_eq!(restored_messages, expected);
        });
        let thread = cx.update(|cx| connection.thread(&session_id, cx).unwrap());
        (restored, thread, None, Some(sibling_id))
    } else {
        (acp_thread, thread, Some(subagent_acp_thread), None)
    };

    let send2 = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["Follow up".into()], cx)
    });
    send_child_tool(
        "follow-up-task",
        "do the follow-up task",
        Some(subagent_session_id.clone()),
        cx,
    );
    let subagent_acp_thread = acp_thread.read_with(cx, |parent, _| {
        let mut children = parent.subagents();
        let child = children.next().expect("resumed child is registered");
        assert!(
            children.next().is_none(),
            "only the resumed child is registered"
        );
        if let Some(live_child) = &live_child {
            assert_eq!(&child, live_child, "live resume keeps the original entity");
        }
        child
    });

    // Subagent should be running again with the same session
    thread.read_with(cx, |thread, cx| {
        let running = thread.running_subagent_ids(cx);
        assert_eq!(running.len(), 1, "subagent should be running");
        assert_eq!(running[0], subagent_session_id, "should be same session");
    });
    subagent_acp_thread.read_with(cx, |thread, _| {
        assert_eq!(thread.session_id(), &subagent_session_id);
    });
    respond("follow-up task response", cx);
    respond("Second response", cx);

    send2.await.unwrap();

    // Verify subagent is no longer running
    thread.read_with(cx, |thread, cx| {
        assert!(
            thread.running_subagent_ids(cx).is_empty(),
            "subagent should not be running after resume completion"
        );
    });

    // Verify the subagent's acp thread has both conversation turns
    assert_eq!(
        subagent_acp_thread.read_with(cx, |thread, cx| thread.to_markdown(cx)),
        indoc! {"
            ## User

            do the first task

            ## Assistant

            first task response

            ## User

            do the follow-up task

            ## Assistant

            follow-up task response

        "}
    );

    if let Some(sibling_id) = sibling_id {
        let sibling = agent
            .update(cx, |agent, cx| {
                agent.open_thread(sibling_id.clone(), project, cx)
            })
            .await
            .unwrap();
        sibling.read_with(cx, |thread, cx| {
            assert_eq!(thread.session_id(), &sibling_id);
            assert_eq!(
                thread.to_markdown(cx),
                indoc! {"
                    ## User

                    do the sibling task

                    ## Assistant

                    sibling task response

                "}
            );
        });
    }
}

/// expect: [P1] native creation inherits authority; roots and other parents cannot be resumed.
#[gpui::test]
async fn delegation_native_creation_and_resume(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| LanguageModelRegistry::test(cx));
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs.clone(), [], cx).await;
    let store = cx.new(|cx| ThreadStore::new(cx));
    let agent = cx.update(|cx| NativeAgent::new(store, Templates::new(), fs, cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));
    let root = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let other = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let (root_id, other_id, parent) = cx.update(|cx| {
        let root_id = root.read(cx).session_id().clone();
        let other_id = other.read(cx).session_id().clone();
        let parent = agent.read(cx).sessions[&root_id].thread.clone();
        parent.update(cx, |thread, cx| {
            thread.set_model(FakeLanguageModelProvider::default().model("fake"), cx);
            assert_ne!(
                thread.delegation_for_child(cx),
                DelegationAuthority::default()
            );
        });
        (root_id, other_id, parent)
    });
    let environment = NativeThreadEnvironment {
        agent: agent.downgrade(),
        thread: parent.downgrade(),
        acp_thread: root.downgrade(),
    };
    let mut async_cx = cx.to_async();
    assert!(
        environment
            .resume_subagent_thread(root_id.clone(), &mut async_cx)
            .await
            .is_err()
    );
    assert!(
        environment
            .resume_subagent_thread(other_id.clone(), &mut async_cx)
            .await
            .is_err()
    );
    let child = cx
        .update(|cx| {
            environment.create_subagent_thread(
                "child".into(),
                None,
                crate::harness_profile::PromptVariant::Full,
                false,
                cx,
            )
        })
        .unwrap();
    let child_thread = agent.read_with(cx, |agent, _| agent.sessions[&child.id()].thread.clone());
    assert_eq!(
        child_thread.read_with(cx, |thread, _| thread.parent_thread_id()),
        Some(root_id)
    );
    let child_authority = child_thread.read_with(cx, |thread, cx| thread.delegation_for_child(cx));
    assert_ne!(child_authority, DelegationAuthority::default());
    let mut inherited = child_authority.clone();
    inherited.intersect(&parent.read_with(cx, |thread, cx| thread.delegation_for_child(cx)));
    assert_eq!(child_authority, inherited);
    parent.update(cx, |thread, cx| {
        thread.restrict_delegation(DelegationAuthority::default(), cx);
    });
    assert!(
        environment
            .resume_subagent_thread(child.id(), &mut async_cx)
            .await
            .is_ok()
    );
    assert_eq!(
        child_thread.read_with(cx, |thread, cx| thread.delegation_for_child(cx)),
        DelegationAuthority::default()
    );
    let other_parent = agent.read_with(cx, |agent, _| agent.sessions[&other_id].thread.clone());
    let other_environment = NativeThreadEnvironment {
        agent: agent.downgrade(),
        thread: other_parent.downgrade(),
        acp_thread: other.downgrade(),
    };
    assert!(
        other_environment
            .resume_subagent_thread(child.id(), &mut async_cx)
            .await
            .is_err()
    );
}

/// expect: [P1] sibling host receives actual parent authority, not request-supplied grants.
#[gpui::test]
async fn delegation_sibling_host_uses_actual_parent(cx: &mut TestAppContext) {
    struct Host(Rc<std::cell::RefCell<Option<DelegationAuthority>>>);
    impl SiblingThreadHost for Host {
        fn create_sibling_thread(
            &self,
            request: SiblingThreadRequest,
            _: &mut AsyncApp,
        ) -> Task<Result<SiblingThreadInfo>> {
            *self.0.borrow_mut() = request.delegation_authority;
            Task::ready(Ok(SiblingThreadInfo {
                title: request.title,
                agent_id: "zed".into(),
                model: None,
                warning: None,
            }))
        }
        fn list_available_agents(&self, _: &mut App) -> Result<AvailableAgents> {
            Ok(AvailableAgents { agents: Vec::new() })
        }
    }
    init_test(cx);
    cx.update(|cx| LanguageModelRegistry::test(cx));
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs.clone(), [], cx).await;
    let store = cx.new(|cx| ThreadStore::new(cx));
    let agent = cx.update(|cx| NativeAgent::new(store, Templates::new(), fs, cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));
    let root = cx
        .update(|cx| connection.new_session(project, PathList::new(&[Path::new("")]), cx))
        .await
        .unwrap();
    let observed = Rc::new(std::cell::RefCell::new(None));
    let environment = cx.update(|cx| {
        agent.update(cx, |agent, _| {
            agent.set_sibling_thread_host(Rc::new(Host(observed.clone())))
        });
        let id = root.read(cx).session_id().clone();
        let thread = agent.read(cx).sessions[&id].thread.clone();
        thread.update(cx, |thread, cx| {
            thread.set_model(FakeLanguageModelProvider::default().model("fake"), cx);
            thread.restrict_delegation(DelegationAuthority::default(), cx);
        });
        NativeThreadEnvironment {
            agent: agent.downgrade(),
            thread: thread.downgrade(),
            acp_thread: root.downgrade(),
        }
    });
    environment
        .create_sibling_thread(
            SiblingThreadRequest {
                title: "child".into(),
                prompt: "task".into(),
                agent_id: None,
                model: None,
                use_new_worktree: false,
                worktree_name: None,
                base_ref: None,
                delegation_authority: Some(DelegationAuthority::from_mcp_tools(&[
                    "server/write".into()
                ])),
                private_inference_marked: false,
            },
            &mut cx.to_async(),
        )
        .await
        .unwrap();
    assert_eq!(*observed.borrow(), Some(DelegationAuthority::default()));
}

#[gpui::test]
async fn test_subagent_thread_inherits_parent_thread_properties(cx: &mut TestAppContext) {
    let fake = init_test(cx);

    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    let model = fake.model("fake");

    let parent_thread = cx.new(|cx| {
        Thread::new(
            project.clone(),
            project_context,
            context_server_registry,
            Templates::new(),
            Some(model.clone()),
            cx,
        )
    });

    let subagent_thread = cx.new(|cx| {
        Thread::new_subagent(
            &parent_thread,
            None,
            crate::harness_profile::PromptVariant::Full,
            false,
            cx,
        )
    });
    subagent_thread.update(cx, |subagent_thread, cx| {
        assert!(subagent_thread.is_subagent());
        assert_eq!(subagent_thread.depth(), 1);
        assert_eq!(
            subagent_thread.model().map(|model| model.id()),
            Some(model.id())
        );
        assert_eq!(
            subagent_thread.parent_thread_id(),
            Some(parent_thread.read(cx).id().clone())
        );

        let request = subagent_thread
            .build_completion_request(CompletionIntent::UserPrompt, cx)
            .unwrap();
        assert_eq!(request.intent, Some(CompletionIntent::Subagent));
    });
}

#[gpui::test]
async fn test_subagent_thread_model_selection(cx: &mut TestAppContext) {
    let fake = init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    let parent_model = fake.model("fake");
    let provider = Arc::new(FakeLanguageModelProvider::new(
        LanguageModelProviderId::from("fake-corp".to_string()),
        LanguageModelProviderName::from("Fake Corp".to_string()),
    ));
    let subagent_model = provider.update_model("subagent-model", |model| {
        model.name = LanguageModelName::from("Subagent Model".to_string());
        model.supports_thinking = true;
    });
    let explicit_model = provider.update_model("explicit-model", |model| {
        model.name = LanguageModelName::from("Explicit Model".to_string());
    });

    cx.update(|cx| {
        LanguageModelRegistry::global(cx).update(cx, |registry, cx| {
            registry.register_provider(provider, cx);
        });

        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.subagent_model = Some(LanguageModelSelection {
            provider: LanguageModelProviderSetting("fake-corp".to_string()),
            model: "subagent-model".to_string(),
            enable_thinking: true,
            effort: Some("high".to_string()),
            speed: None,
        });
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let parent_thread = cx.new(|cx| {
        Thread::new(
            project.clone(),
            project_context,
            context_server_registry,
            Templates::new(),
            Some(parent_model.clone()),
            cx,
        )
    });

    let subagent_thread = cx.new(|cx| {
        Thread::new_subagent(
            &parent_thread,
            None,
            crate::harness_profile::PromptVariant::Full,
            false,
            cx,
        )
    });
    let explicit_selection = LanguageModelSelection {
        provider: LanguageModelProviderSetting("fake-corp".to_string()),
        model: "explicit-model".to_string(),
        enable_thinking: false,
        effort: None,
        speed: None,
    };
    let explicit_subagent_thread = cx.new(|cx| {
        Thread::new_subagent(
            &parent_thread,
            Some(&explicit_selection),
            crate::harness_profile::PromptVariant::Full,
            false,
            cx,
        )
    });

    subagent_thread.read_with(cx, |subagent_thread, _cx| {
        assert_eq!(
            subagent_thread.model().map(|model| model.id()),
            Some(subagent_model.id())
        );
        assert!(subagent_thread.thinking_effort().is_some());
        assert_eq!(subagent_thread.thinking_effort(), Some(&"high".to_string()));
    });

    explicit_subagent_thread.read_with(cx, |subagent_thread, _cx| {
        assert_eq!(
            subagent_thread.model().map(|model| model.id()),
            Some(explicit_model.id())
        );
        assert_eq!(subagent_thread.thinking_effort(), None);
    });

    parent_thread.update(cx, |parent_thread, _cx| {
        parent_thread.register_running_subagent(subagent_thread.downgrade());
        parent_thread.register_running_subagent(explicit_subagent_thread.downgrade());
    });
    parent_thread.update(cx, |parent_thread, cx| {
        parent_thread.set_model(parent_model.clone(), cx);
        parent_thread.set_thinking_effort(None, cx);
    });

    subagent_thread.read_with(cx, |subagent_thread, _cx| {
        assert_eq!(
            subagent_thread.model().map(|model| model.id()),
            Some(subagent_model.id())
        );
        assert!(subagent_thread.thinking_effort().is_some());
        assert_eq!(subagent_thread.thinking_effort(), Some(&"high".to_string()));
    });
    explicit_subagent_thread.read_with(cx, |subagent_thread, _cx| {
        assert_eq!(
            subagent_thread.model().map(|model| model.id()),
            Some(explicit_model.id())
        );
        assert_eq!(subagent_thread.thinking_effort(), None);
    });
}

#[gpui::test]
async fn test_max_subagent_depth_prevents_tool_registration(cx: &mut TestAppContext) {
    let fake = init_test(cx);

    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    let model = fake.model("fake");
    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));

    let deep_parent_thread = cx.new(|cx| {
        let mut thread = Thread::new(
            project.clone(),
            project_context,
            context_server_registry,
            Templates::new(),
            Some(model.clone()),
            cx,
        );
        thread.set_subagent_context(SubagentContext {
            parent_thread_id: acp_v2::SessionId::new("parent-id"),
            depth: MAX_SUBAGENT_DEPTH - 1,
            outcomes: Vec::new(),
            approved_delegation: None,
        });
        thread
    });
    let deep_subagent_thread = cx.new(|cx| {
        let mut thread = Thread::new_subagent(
            &deep_parent_thread,
            None,
            crate::harness_profile::PromptVariant::Full,
            false,
            cx,
        );
        thread.add_default_tools(environment, cx);
        thread
    });

    deep_subagent_thread.read_with(cx, |thread, _| {
        assert_eq!(thread.depth(), MAX_SUBAGENT_DEPTH);
        assert!(
            !thread.has_registered_tool(SpawnAgentTool::NAME),
            "subagent tool should not be present at max depth"
        );
    });
}

/// zed-kask: pins the construction↔list seam of the four-gate tool
/// visibility chain (the gates are documented on the `tools!` macro).
/// `Thread::add_default_tools` and the macro's `ALL_TOOL_NAMES` are two
/// hand-kept lists; a tool constructed but missing from the macro silently
/// disappears from every macro consumer (the profile pin, the permission
/// UI) — the exact defect class that shipped `record_skill_feedback`
/// registered-but-invisible (D1). A macro entry with no construction site
/// is a dead entry. Both directions fail here instead of in a live session.
#[gpui::test]
async fn default_constructed_tools_and_macro_list_are_in_sync(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    let model = FakeLanguageModelProvider::default().model("fake");
    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));

    let thread = cx.new(|cx| {
        let mut thread = Thread::new(
            project,
            project_context,
            context_server_registry,
            Templates::new(),
            Some(model),
            cx,
        );
        thread.add_default_tools(environment, cx);
        thread
    });

    let registered: std::collections::HashSet<String> = thread.read_with(cx, |thread, _| {
        thread
            .registered_tool_names()
            .into_iter()
            .map(str::to_string)
            .collect()
    });

    // These tools are registered outside add_default_tools: status, the
    // Curator-only directive, log-clear and skill-evaluation tools in
    // NativeAgent::new_session, the skill
    // tool in register_session. Their separate session-path tests pin that
    // they reach (or, for native sessions, stay out of) model-visible requests.
    const SESSION_TOOLS: &[&str] = &[
        CuratorStatusTool::NAME,
        CuratorDirectiveTool::NAME,
        CuratorClearAlgedonicLogTool::NAME,
        SkillTool::NAME,
        RecordSkillFeedbackTool::NAME,
    ];

    for name in crate::ALL_TOOL_NAMES {
        if SESSION_TOOLS.contains(name) {
            continue;
        }
        assert!(
            registered.contains(*name),
            "ALL_TOOL_NAMES lists `{name}` but add_default_tools never constructs it — \
             a dead macro entry or a missing construction site"
        );
    }
    for name in &registered {
        // SandboxedTerminalTool surfaces under the canonical `terminal`
        // name, so the macro deliberately excludes it.
        if name.as_str() == SandboxedTerminalTool::NAME {
            continue;
        }
        assert!(
            crate::ALL_TOOL_NAMES.contains(&name.as_str()),
            "add_default_tools constructs `{name}` but the tools! macro does not list it — \
             the tool is invisible to every macro consumer (the record_skill_feedback \
             defect class, D1)"
        );
    }
}

#[gpui::test]
async fn test_lsp_and_rename_tools_enabled_for_all(cx: &mut TestAppContext) {
    let fake = init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    let model = fake.model("fake");
    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));

    let thread = cx.new(|cx| {
        let mut thread = Thread::new(
            project,
            project_context,
            context_server_registry,
            Templates::new(),
            Some(model.clone()),
            cx,
        );
        thread.add_default_tools(environment, cx);
        thread
    });

    let lsp_tool_names = [
        FindReferencesTool::NAME,
        GetCodeActionsTool::NAME,
        ApplyCodeActionTool::NAME,
        GoToDefinitionTool::NAME,
    ];

    // All LSP tools and the rename tool should be registered on the thread
    // regardless of the flag, since the feature flags only control exposure
    // to the model rather than registration.
    thread.read_with(cx, |thread, _| {
        for name in &lsp_tool_names {
            assert!(
                thread.has_registered_tool(name),
                "expected LSP tool {name} to be registered"
            );
        }
        assert!(
            thread.has_registered_tool(RenameTool::NAME),
            "expected rename tool to be registered"
        );
    });

    // zed-kask: LspToolFeatureFlag is enabled_for_all, so the tools stay
    // visible with empty server flags and an explicit `off` override. This
    // pins the release-path invariant: `enabled_for_all` is resolved before
    // local overrides, which are inert in non-staff release builds.
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, _| {
            store.register_setting::<feature_flags::FeatureFlagsSettings>();
        });
        cx.update_flags(false, vec![]);
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |content| {
                let overrides = content.feature_flags.get_or_insert_default();
                overrides.insert("lsp-tool".to_string(), "off".to_string());
                overrides.insert("rename-tool".to_string(), "off".to_string());
            });
        });
    });

    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    let tool_names = tool_names_for_completion(&completion);
    for name in &lsp_tool_names {
        assert!(
            tool_names.iter().any(|t| t == name),
            "expected LSP tool {name} to be exposed by enabled_for_all even \
             with an off override, but completion tools were: {tool_names:?}"
        );
    }
    assert!(
        tool_names.iter().any(|t| t == RenameTool::NAME),
        "expected rename tool to be exposed by enabled_for_all even with an \
         off override, but completion tools were: {tool_names:?}"
    );
    // Sanity check: a non-LSP default tool should still be exposed.
    assert!(
        tool_names.iter().any(|t| t == ReadFileTool::NAME),
        "expected non-LSP tools to still be exposed, got: {tool_names:?}"
    );
    fake.end_last(&model);
    cx.run_until_parked();
}

#[gpui::test]
async fn test_thread_tools_feature_gating(cx: &mut TestAppContext) {
    let fake = init_test(cx);

    // `CreateThreadToolFeatureFlag::enabled_for_staff()` returns true, which
    // means tests in debug builds resolve it to ON unless we explicitly
    // override it via `FeatureFlagsSettings`. Register the settings type and
    // install an (empty) `FeatureFlagStore` global so the `cx.has_flag` path
    // actually consults overrides instead of falling back to the
    // staff-debug-build default.
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, _| {
            store.register_setting::<feature_flags::FeatureFlagsSettings>();
        });
        cx.update_flags(false, vec![]);
    });

    fn set_flag_override(value: &str, cx: &mut TestAppContext) {
        cx.update(|cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |content| {
                    content
                        .feature_flags
                        .get_or_insert_default()
                        .insert("create-thread-tool".to_string(), value.to_string());
                });
            });
        });
    }

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    let model = fake.model("fake");
    let environment = Rc::new(cx.update(|cx| {
        FakeThreadEnvironment::default().with_terminal(FakeTerminalHandle::new_never_exits(cx))
    }));

    let thread = cx.new(|cx| {
        let mut thread = Thread::new(
            project,
            project_context,
            context_server_registry,
            Templates::new(),
            Some(model.clone()),
            cx,
        );
        thread.add_default_tools(environment, cx);
        thread
    });

    // Both tools are registered regardless of feature state. Only creating a
    // sibling thread is gated; model discovery is also used by subagents.
    thread.read_with(cx, |thread, _| {
        assert!(thread.has_registered_tool(CreateThreadTool::NAME));
        assert!(thread.has_registered_tool(ListAgentsAndModelsTool::NAME));
    });

    // Flag explicitly off: model discovery remains available.
    set_flag_override("off", cx);
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["hello"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    let tool_names = tool_names_for_completion(&completion);
    assert!(!tool_names.iter().any(|tool| tool == CreateThreadTool::NAME));
    assert!(
        tool_names
            .iter()
            .any(|tool| tool == ListAgentsAndModelsTool::NAME)
    );
    // Sanity check: an unrelated default tool should still be exposed.
    assert!(
        tool_names.iter().any(|t| t == ReadFileTool::NAME),
        "expected non-sibling-thread tools to still be exposed, got: {tool_names:?}"
    );
    fake.end_last(&model);
    cx.run_until_parked();

    // Flag explicitly on: the next completion request includes both tools.
    set_flag_override("on", cx);
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["hello again"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    let tool_names = tool_names_for_completion(&completion);
    assert!(tool_names.iter().any(|tool| tool == CreateThreadTool::NAME));
    assert!(
        tool_names
            .iter()
            .any(|tool| tool == ListAgentsAndModelsTool::NAME)
    );
}

#[gpui::test]
async fn test_parent_cancel_stops_subagent(cx: &mut TestAppContext) {
    let fake = init_test(cx);

    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({})).await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    let project_context = cx.new(|_cx| ProjectContext::default());
    let context_server_store = project.read_with(cx, |project, _| project.context_server_store());
    let context_server_registry =
        cx.new(|cx| ContextServerRegistry::new(context_server_store.clone(), cx));
    let model = fake.model("fake");

    let parent = cx.new(|cx| {
        Thread::new(
            project.clone(),
            project_context.clone(),
            context_server_registry.clone(),
            Templates::new(),
            Some(model.clone()),
            cx,
        )
    });

    let subagent = cx.new(|cx| {
        Thread::new_subagent(
            &parent,
            None,
            crate::harness_profile::PromptVariant::Full,
            false,
            cx,
        )
    });

    parent.update(cx, |thread, _cx| {
        thread.register_running_subagent(subagent.downgrade());
    });

    subagent
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Do work".to_string()], cx)
        })
        .unwrap();
    cx.run_until_parked();

    subagent.read_with(cx, |thread, _| {
        assert!(!thread.is_turn_complete(), "subagent should be running");
    });

    parent.update(cx, |thread, cx| {
        thread.cancel(cx).detach();
    });

    subagent.read_with(cx, |thread, _| {
        assert!(
            thread.is_turn_complete(),
            "subagent should be cancelled when parent cancels"
        );
    });
}

#[gpui::test]
async fn test_subagent_auto_compaction(cx: &mut TestAppContext) {
    let test = SubagentCompactionTest::new(cx).await;
    let send = test.send("subagent task prompt", cx);
    test.tool_round(900_000, cx);

    let request = test.compaction_request();
    assert_eq!(request.thread_id, Some(test.handle.id().to_string()));
    assert_eq!(
        request.messages.last().unwrap().string_contents(),
        COMPACTION_PROMPT
    );
    assert_eq!(
        request
            .messages
            .iter()
            .flat_map(|message| &message.content)
            .filter_map(|content| match content {
                MessageContent::ToolResult(result) => Some(result.text_contents()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec!["tool output"],
    );
    test.fail_compaction(
        http_client::StatusCode::SERVICE_UNAVAILABLE,
        Some(Duration::from_secs(3)),
        cx,
    );
    test.assert_running(cx);
    assert_eq!(test.fake.pending_completions(), Vec::new());
    cx.executor()
        .advance_clock(crate::maximum_retry_delay_with_jitter(Duration::from_secs(
            3,
        )));
    cx.run_until_parked();
    let retry_request = test.compaction_request();
    assert_eq!(retry_request.messages, request.messages);
    let request = retry_request;

    test.fake
        .send_text(&test.model, &request, "subagent summary");
    test.fake.end_stream(&test.model, &request);
    cx.run_until_parked();

    let request = test.fake.pending_completions().pop().unwrap();
    assert_eq!(request.intent, Some(CompletionIntent::ToolResults));
    assert_eq!(request.thread_id, Some(test.handle.id().to_string()));
    assert_eq!(
        request
            .messages
            .iter()
            .filter(|message| message.role != Role::System)
            .map(|message| message.string_contents())
            .collect::<Vec<_>>(),
        vec![
            "The previous conversation was compacted. Use this summary as context:\n\nsubagent summary",
            "subagent task prompt",
        ],
    );
    test.fake
        .send_text(&test.model, &request, "subagent answer");
    test.fake.end_stream(&test.model, &request);
    assert_eq!(send.await.unwrap(), "subagent answer");
    test.assert_stopped(cx);

    let mut async_cx = cx.to_async();
    let handle = test
        .environment
        .resume_subagent_thread(test.handle.id(), &mut async_cx)
        .await
        .unwrap();
    assert_eq!(handle.id(), test.handle.id());
    let send = cx.update(|cx| handle.send("follow-up task".to_string(), &cx.to_async()));
    cx.run_until_parked();
    let request = test.fake.pending_completions().pop().unwrap();
    assert_eq!(request.intent, Some(CompletionIntent::Subagent));
    assert_eq!(
        request.messages.last().unwrap().string_contents(),
        "follow-up task"
    );
    test.fake
        .send_text(&test.model, &request, "follow-up answer");
    test.fake.end_stream(&test.model, &request);
    assert_eq!(send.await.unwrap(), "follow-up answer");
    test.assert_stopped(cx);

    for use_tool in [false, true] {
        let send = test.send("refused follow-up", cx);
        if use_tool {
            test.tool_round(0, cx);
        }
        test.fake.send_last_event(
            &test.model,
            LanguageModelCompletionEvent::Stop(StopReason::Refusal(None)),
        );
        test.fake.end_last(&test.model);
        assert_eq!(
            send.await.unwrap_err().to_string(),
            "The agent refused to process that prompt. Try again."
        );
        test.assert_stopped(cx);
    }
}

#[gpui::test]
async fn test_subagent_context_window_warning(cx: &mut TestAppContext) {
    init_test(cx);
    let fake = cx.update(|cx| {
        let fake = LanguageModelRegistry::test(cx);
        let mut settings = AgentSettings::get_global(cx).clone();
        settings.auto_compact.enabled = false;
        AgentSettings::override_global(settings, cx);
        fake
    });
    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/",
        json!({
            "a": {
                "b.md": "Lorem"
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/a").as_ref()], cx).await;
    let thread_store = cx.new(|cx| ThreadStore::new(cx));
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store.clone(), Templates::new(), fs.clone(), cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));

    let acp_thread = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
    let thread = agent.read_with(cx, |agent, _| {
        agent.sessions.get(&session_id).unwrap().thread.clone()
    });
    let model = fake.model("fake");

    thread.update(cx, |thread, cx| {
        thread.set_model(model.clone(), cx);
    });
    cx.run_until_parked();

    // Start the parent turn
    let send = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["Prompt".into()], cx)
    });
    cx.run_until_parked();
    fake.send_last_text(&model, "spawning subagent");
    let subagent_tool_input = SpawnAgentToolInput {
        label: "label".to_string(),
        message: "subagent task prompt".to_string(),
        session_id: None,
        model: None,
        prompt_variant: crate::harness_profile::PromptVariant::Full,
        isolate_memory: false,
        report_contract: false,
        delegation_contract: None,
    };
    let subagent_tool_use = LanguageModelToolUse {
        id: "subagent_1".into(),
        name: SpawnAgentTool::NAME.into(),
        raw_input: serde_json::to_string(&subagent_tool_input).unwrap(),
        input: language_model::LanguageModelToolUseInput::Json(
            serde_json::to_value(&subagent_tool_input).unwrap(),
        ),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(subagent_tool_use),
    );
    fake.end_last(&model);

    cx.run_until_parked();

    // Verify subagent is running
    let subagent_session_id = thread.read_with(cx, |thread, cx| {
        thread
            .running_subagent_ids(cx)
            .get(0)
            .expect("subagent thread should be running")
            .clone()
    });

    // Send a usage update that crosses the warning threshold (80% of 1,000,000)
    fake.send_last_text(&model, "partial work");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
            input_tokens: 850_000,
            output_tokens: 0,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );

    cx.run_until_parked();

    // The subagent should no longer be running
    thread.read_with(cx, |thread, cx| {
        assert!(
            thread.running_subagent_ids(cx).is_empty(),
            "subagent should be stopped after context window warning"
        );
    });

    // The parent model should get a new completion request to respond to the
    // tool error. The mid-turn title generation races this follow-up on the
    // same registered fake — select by intent, not by list position.
    let parent_followup = fake
        .pending_completions_for(&model)
        .into_iter()
        .find(|request| request.intent == Some(CompletionIntent::ToolResults))
        .expect("parent follow-up after subagent warning");
    fake.send_text(&model, &parent_followup, "Response after warning");
    fake.end_stream(&model, &parent_followup);

    send.await.unwrap();

    // Verify the parent thread shows the warning error in the tool call
    let markdown = acp_thread.read_with(cx, |thread, cx| thread.to_markdown(cx));
    assert!(
        markdown.contains("nearing the end of its context window"),
        "tool output should contain context window warning message, got:\n{markdown}"
    );
    assert!(
        markdown.contains("Status: Failed"),
        "tool call should have Failed status, got:\n{markdown}"
    );

    // The subagent's AcpThread was released with the tool call's handle, so
    // the session is no longer resident. It must still be resumable from the
    // threads database.
    assert!(
        !agent.read_with(cx, |agent, _cx| agent
            .sessions
            .contains_key(&subagent_session_id)),
        "subagent session should be released with its last strong owner"
    );
    let environment = NativeThreadEnvironment {
        agent: agent.downgrade(),
        thread: thread.downgrade(),
        acp_thread: acp_thread.downgrade(),
    };
    let mut async_cx = cx.to_async();
    let handle = environment
        .resume_subagent_thread(subagent_session_id.clone(), &mut async_cx)
        .await
        .expect("subagent session should be resumable after release");
    assert_eq!(handle.id(), subagent_session_id);
}

#[gpui::test]
async fn test_subagent_no_context_window_warning_when_already_at_warning(cx: &mut TestAppContext) {
    init_test(cx);
    let fake = cx.update(|cx| {
        let fake = LanguageModelRegistry::test(cx);
        let mut settings = AgentSettings::get_global(cx).clone();
        settings.auto_compact.enabled = false;
        AgentSettings::override_global(settings, cx);
        fake
    });
    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/",
        json!({
            "a": {
                "b.md": "Lorem"
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/a").as_ref()], cx).await;
    let thread_store = cx.new(|cx| ThreadStore::new(cx));
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store.clone(), Templates::new(), fs.clone(), cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));

    let acp_thread = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
    let thread = agent.read_with(cx, |agent, _| {
        agent.sessions.get(&session_id).unwrap().thread.clone()
    });
    let model = fake.model("fake");

    thread.update(cx, |thread, cx| {
        thread.set_model(model.clone(), cx);
    });
    cx.run_until_parked();

    // === First turn: create subagent, trigger context window warning ===
    let send = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["First prompt".into()], cx)
    });
    cx.run_until_parked();
    fake.send_last_text(&model, "spawning subagent");
    let subagent_tool_input = SpawnAgentToolInput {
        label: "initial task".to_string(),
        message: "do the first task".to_string(),
        session_id: None,
        model: None,
        prompt_variant: crate::harness_profile::PromptVariant::Full,
        isolate_memory: false,
        report_contract: false,
        delegation_contract: None,
    };
    let subagent_tool_use = LanguageModelToolUse {
        id: "subagent_1".into(),
        name: SpawnAgentTool::NAME.into(),
        raw_input: serde_json::to_string(&subagent_tool_input).unwrap(),
        input: language_model::LanguageModelToolUseInput::Json(
            serde_json::to_value(&subagent_tool_input).unwrap(),
        ),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(subagent_tool_use),
    );
    fake.end_last(&model);

    cx.run_until_parked();

    let subagent_session_id = thread.read_with(cx, |thread, cx| {
        thread
            .running_subagent_ids(cx)
            .get(0)
            .expect("subagent thread should be running")
            .clone()
    });

    // Subagent sends a usage update that crosses the warning threshold.
    // This triggers Normal→Warning, stopping the subagent.
    fake.send_last_text(&model, "partial work");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
            input_tokens: 850_000,
            output_tokens: 0,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );

    cx.run_until_parked();

    // Verify the first turn was stopped with a context window warning
    thread.read_with(cx, |thread, cx| {
        assert!(
            thread.running_subagent_ids(cx).is_empty(),
            "subagent should be stopped after context window warning"
        );
    });

    // Parent model responds to complete first turn. The mid-turn title
    // generation races this follow-up on the same registered fake — select
    // by intent, not by list position.
    let parent_followup = fake
        .pending_completions_for(&model)
        .into_iter()
        .find(|request| request.intent == Some(CompletionIntent::ToolResults))
        .expect("parent follow-up after subagent warning");
    fake.send_text(&model, &parent_followup, "First response");
    fake.end_stream(&model, &parent_followup);

    send.await.unwrap();

    let markdown = acp_thread.read_with(cx, |thread, cx| thread.to_markdown(cx));
    assert!(
        markdown.contains("nearing the end of its context window"),
        "first turn should have context window warning, got:\n{markdown}"
    );

    // === Second turn: resume the same subagent (now at Warning level) ===
    let send2 = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["Follow up".into()], cx)
    });
    cx.run_until_parked();
    fake.send_last_text(&model, "resuming subagent");
    let resume_tool_input = SpawnAgentToolInput {
        label: "follow-up task".to_string(),
        message: "do the follow-up task".to_string(),
        session_id: Some(subagent_session_id.clone()),
        model: None,
        prompt_variant: crate::harness_profile::PromptVariant::Full,
        isolate_memory: false,
        report_contract: false,
        delegation_contract: None,
    };
    let resume_tool_use = LanguageModelToolUse {
        id: "subagent_2".into(),
        name: SpawnAgentTool::NAME.into(),
        raw_input: serde_json::to_string(&resume_tool_input).unwrap(),
        input: language_model::LanguageModelToolUseInput::Json(
            serde_json::to_value(&resume_tool_input).unwrap(),
        ),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(resume_tool_use),
    );
    fake.end_last(&model);

    cx.run_until_parked();

    // Subagent responds with tokens still at warning level (no worse).
    // Since ratio_before_prompt was already Warning, this should NOT
    // trigger the context window warning again.
    fake.send_last_text(&model, "follow-up task response");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
            input_tokens: 870_000,
            output_tokens: 0,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
        }),
    );
    fake.end_last(&model);

    cx.run_until_parked();

    // Parent model responds to complete second turn
    fake.send_last_text(&model, "Second response");
    fake.end_last(&model);

    send2.await.unwrap();

    // The resumed subagent should have completed normally since the ratio
    // didn't transition (it was Warning before and stayed at Warning)
    let markdown = acp_thread.read_with(cx, |thread, cx| thread.to_markdown(cx));
    assert!(
        markdown.contains("follow-up task response"),
        "resumed subagent should complete normally when already at warning, got:\n{markdown}"
    );
    // The second tool call should NOT have a context window warning
    let second_tool_pos = markdown
        .find("follow-up task")
        .expect("should find follow-up tool call");
    let after_second_tool = &markdown[second_tool_pos..];
    assert!(
        !after_second_tool.contains("nearing the end of its context window"),
        "should NOT contain context window warning for resumed subagent at same level, got:\n{after_second_tool}"
    );
}

#[gpui::test]
async fn test_subagent_compaction_respects_settings_and_context_window(cx: &mut TestAppContext) {
    for (enabled, max_tokens, max_output_tokens, input_tokens) in [
        (true, 1_000_000, None, 899_999),
        (false, 1_000_000, None, 799_999),
        (true, 79_999, None, 63_999),
        (true, 100_000, Some(20_001), 79_999),
    ] {
        let test = SubagentCompactionTest::new(cx).await;
        test.configure_compaction(enabled, max_tokens, max_output_tokens, cx);
        let send = test.send("subagent task prompt", cx);
        test.tool_round(input_tokens, cx);
        let request = test.fake.pending_completions().pop().unwrap();
        assert_eq!(request.intent, Some(CompletionIntent::ToolResults));
        test.assert_running(cx);
        test.fake
            .send_text(&test.model, &request, "subagent answer");
        test.fake.end_stream(&test.model, &request);
        assert_eq!(send.await.unwrap(), "subagent answer");
        test.assert_stopped(cx);
    }
}

#[gpui::test]
async fn test_subagent_context_limit_warning_when_compaction_unavailable(cx: &mut TestAppContext) {
    for (enabled, max_tokens, max_output_tokens, warning_tokens) in [
        (false, 1_000_000, None, 800_000),
        (true, 79_999, None, 64_000),
        (true, 100_000, Some(20_001), 80_000),
    ] {
        let test = SubagentCompactionTest::new(cx).await;
        test.configure_compaction(enabled, max_tokens, max_output_tokens, cx);
        let send = test.send("subagent task prompt", cx);
        let request = test.fake.pending_completions().pop().unwrap();
        test.fake.send_text(&test.model, &request, "partial work");
        test.update_usage(warning_tokens - 1, cx);
        test.assert_running(cx);
        assert!(!test.fake.is_stream_closed(&test.model, &request));
        test.update_usage(warning_tokens, cx);
        assert_eq!(
            send.await.unwrap_err().to_string(),
            format!(
                "{SUBAGENT_CONTEXT_LIMIT_WARNING}\n\nPartial subagent output (last 3 messages, up to 4096 characters each):\n\npartial work"
            ),
        );
        test.assert_stopped(cx);
        assert!(test.fake.is_stream_closed(&test.model, &request));
        test.fake.end_stream(&test.model, &request);
        assert_eq!(test.fake.pending_completions(), Vec::new());
        test.assert_no_compaction(cx).await;

        let send = test.send("wrap up", cx);
        let request = test.fake.pending_completions().pop().unwrap();
        test.fake.send_text(&test.model, &request, "wrapped up");
        test.update_usage(warning_tokens + 1, cx);
        test.assert_running(cx);
        test.fake.end_stream(&test.model, &request);
        assert_eq!(send.await.unwrap(), "wrapped up");
        test.assert_stopped(cx);
    }
}

#[gpui::test]
async fn test_subagent_context_limit_exceeded_without_partial_output(cx: &mut TestAppContext) {
    let test = SubagentCompactionTest::new(cx).await;
    test.configure_compaction(false, 1_000_000, None, cx);
    let send = test.send("subagent task prompt", cx);
    let request = test.fake.pending_completions().pop().unwrap();
    test.update_usage(1_000_000, cx);
    assert_eq!(
        send.await.unwrap_err().to_string(),
        SUBAGENT_CONTEXT_LIMIT_WARNING,
    );
    test.assert_stopped(cx);
    assert!(test.fake.is_stream_closed(&test.model, &request));
    test.fake.end_stream(&test.model, &request);
    assert_eq!(test.fake.pending_completions(), Vec::new());
}

#[gpui::test]
async fn test_native_subagent_reports_and_restores_each_runs_outcome(cx: &mut TestAppContext) {
    let test = SubagentCompactionTest::new(cx).await;
    test.configure_compaction(false, 1_000_000, None, cx);
    let session_id = test.handle.id();
    let subagent = test._agent.read_with(cx, |agent, _| {
        agent.sessions[&session_id].acp_thread.upgrade().unwrap()
    });
    subagent.read_with(cx, |subagent, _| {
        let association = subagent
            .subagent_association()
            .expect("a native subagent has an association");
        assert_eq!(association.title.as_deref(), Some("subagent"));
        assert!(association.can_cancel);
    });

    let send = test.send("first task", cx);
    let request = test.fake.pending_completions().pop().unwrap();
    test.fake.send_text(&test.model, &request, "done");
    test.fake.end_stream(&test.model, &request);
    assert_eq!(send.await.unwrap(), "done");
    let first_run_end = subagent.read_with(cx, |subagent, _| subagent.entries().len());

    // The run itself stops as cancelled, but its tool call reports a failure.
    let send = test.send("second task", cx);
    let request = test.fake.pending_completions().pop().unwrap();
    test.update_usage(1_000_000, cx);
    let error = send.await.unwrap_err().to_string();
    test.fake.end_stream(&test.model, &request);
    cx.run_until_parked();
    let second_run_end = subagent.read_with(cx, |subagent, _| subagent.entries().len());

    let mut failure = acp_v2::Error::internal_error();
    failure.message = error;
    let idle = |stop_reason: acp_v2::StopReason| {
        acp_v2::StateUpdate::Idle(acp_v2::IdleStateUpdate::new().stop_reason(stop_reason))
    };
    let expected = vec![
        SubagentOutcome {
            entry_count: first_run_end,
            stop_reason: acp_v2::StopReason::EndTurn,
        },
        SubagentOutcome {
            entry_count: second_run_end,
            stop_reason: acp_v2::StopReason::Error(acp_v2::ErrorStopReason::new().error(failure)),
        },
    ];
    let assert_reported = |subagent: &Entity<AcpThread>, cx: &mut TestAppContext| {
        subagent.read_with(cx, |subagent, _| {
            for (entry_ix, outcome) in [(0, &expected[0]), (first_run_end, &expected[1])] {
                assert_eq!(
                    subagent.subagent_outcome_after(entry_ix),
                    Some(&idle(outcome.stop_reason.clone())),
                    "the run starting at {entry_ix}"
                );
            }
            assert_eq!(
                subagent.foreground_state(),
                Some(&idle(expected[1].stop_reason.clone()))
            );
        });
    };
    test.thread.read_with(cx, |thread, _| {
        assert_eq!(thread.subagent_outcomes(), expected.as_slice())
    });
    assert_reported(&subagent, cx);

    let project = test
        .thread
        .read_with(cx, |thread, _| thread.project.clone());
    let SubagentCompactionTest {
        _agent: agent,
        _acp_thread,
        parent,
        thread,
        environment,
        handle,
        ..
    } = test;
    drop((_acp_thread, parent, thread, environment, handle, subagent));
    cx.run_until_parked();
    release_dropped_entities(cx);
    agent.read_with(cx, |agent, _| assert!(agent.sessions.is_empty()));

    let reloaded = agent
        .update(cx, |agent, cx| agent.open_thread(session_id, project, cx))
        .await
        .unwrap();
    reloaded.read_with(cx, |subagent, _| {
        assert_eq!(subagent.entries().len(), second_run_end);
        assert!(subagent.subagent_association().is_some());
    });
    assert_reported(&reloaded, cx);
}

#[gpui::test]
async fn test_native_subagent_restores_the_outcome_of_a_retry_from_its_own_view(
    cx: &mut TestAppContext,
) {
    let test = SubagentCompactionTest::new(cx).await;
    test.configure_compaction(false, 1_000_000, None, cx);
    let session_id = test.handle.id();
    let subagent = test._agent.read_with(cx, |agent, _| {
        agent.sessions[&session_id].acp_thread.upgrade().unwrap()
    });

    let send = test.send("task", cx);
    test.fake.send_last_error(
        &test.model,
        LanguageModelCompletionError::from_http_status(
            LanguageModelProviderName::new("test"),
            http_client::StatusCode::BAD_REQUEST,
            "request failed".to_string(),
            None,
        ),
    );
    test.fake.end_last(&test.model);
    let error = send.await.unwrap_err().to_string();
    let failed_run_end = subagent.read_with(cx, |subagent, _| subagent.entries().len());

    // A retry from the subagent's own view doesn't go through the parent's tool call.
    let retry = subagent.update(cx, |subagent, cx| subagent.retry(cx));
    cx.run_until_parked();
    test.fake.send_last_text(&test.model, "done");
    test.fake.end_last(&test.model);
    cx.run_until_parked();
    retry.await.unwrap();
    let run_end = subagent.read_with(cx, |subagent, _| subagent.entries().len() - 1);

    let mut failure = acp_v2::Error::internal_error();
    failure.message = error;
    test.thread.read_with(cx, |thread, _| {
        assert_eq!(
            thread.subagent_outcomes(),
            [
                SubagentOutcome {
                    entry_count: failed_run_end,
                    stop_reason: acp_v2::StopReason::Error(
                        acp_v2::ErrorStopReason::new().error(failure)
                    ),
                },
                SubagentOutcome {
                    entry_count: run_end + 1,
                    stop_reason: acp_v2::StopReason::EndTurn,
                },
            ]
        )
    });

    let done = acp_v2::StateUpdate::Idle(
        acp_v2::IdleStateUpdate::new().stop_reason(acp_v2::StopReason::EndTurn),
    );
    let assert_done = |subagent: &Entity<AcpThread>, cx: &mut TestAppContext| {
        subagent.read_with(cx, |subagent, _| {
            assert_eq!(subagent.subagent_outcome_between(0, run_end), Some(&done));
        });
    };
    assert_done(&subagent, cx);

    let project = test
        .thread
        .read_with(cx, |thread, _| thread.project.clone());
    let SubagentCompactionTest {
        _agent: agent,
        _acp_thread,
        parent,
        thread,
        environment,
        handle,
        ..
    } = test;
    drop((_acp_thread, parent, thread, environment, handle, subagent));
    cx.run_until_parked();
    release_dropped_entities(cx);
    agent.read_with(cx, |agent, _| assert!(agent.sessions.is_empty()));

    let reloaded = agent
        .update(cx, |agent, cx| agent.open_thread(session_id, project, cx))
        .await
        .unwrap();
    assert_done(&reloaded, cx);
}

#[gpui::test]
async fn test_subagent_context_limit_preserves_result_after_turn_completes(
    cx: &mut TestAppContext,
) {
    for provider_error in [false, true] {
        let test = SubagentCompactionTest::new(cx).await;
        test.configure_compaction(false, 1_000_000, None, cx);
        let send = test.send("subagent task prompt", cx);
        test.fake.send_last_text(&test.model, "partial work");
        // The final usage update crosses the limit as the turn ends, so the limit
        // signal fires while the finished turn's result is still on its way.
        test.fake.send_last_event(
            &test.model,
            LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
                input_tokens: 800_000,
                ..TokenUsage::default()
            }),
        );
        if provider_error {
            test.fake.send_last_error(
                &test.model,
                LanguageModelCompletionError::from_http_status(
                    LanguageModelProviderName::new("test"),
                    http_client::StatusCode::BAD_REQUEST,
                    "terminal provider error".to_string(),
                    None,
                ),
            );
        }
        test.fake.end_last(&test.model);

        if provider_error {
            assert_eq!(
                send.await.unwrap_err().to_string(),
                concat!(
                    "terminal provider error\n\n",
                    "Partial subagent output (last 3 messages, up to 4096 characters each):\n\n",
                    "partial work",
                ),
            );
        } else {
            assert_eq!(send.await.unwrap(), "partial work");
        }
        test.assert_stopped(cx);
        assert_eq!(test.fake.pending_completions(), Vec::new());
    }
}

#[gpui::test]
async fn test_subagent_compaction_exhausts_transient_retries(cx: &mut TestAppContext) {
    let test = SubagentCompactionTest::new(cx).await;
    let send = test.send("subagent task prompt", cx);
    test.tool_round(950_000, cx);
    for request_index in 0..5 {
        test.fail_compaction(
            http_client::StatusCode::SERVICE_UNAVAILABLE,
            Some(Duration::from_secs(3)),
            cx,
        );
        assert_eq!(test.fake.pending_completions(), Vec::new());
        if request_index < 4 {
            test.assert_running(cx);
            cx.executor()
                .advance_clock(crate::maximum_retry_delay_with_jitter(Duration::from_secs(
                    3,
                )));
            cx.run_until_parked();
        }
    }
    assert_eq!(
        send.await.unwrap_err().to_string(),
        concat!(
            "Automatic context compaction failed: compaction provider error\n\n",
            "Partial subagent output (last 3 messages, up to 4096 characters each):\n\n",
            "partial work",
        ),
    );
    test.assert_stopped(cx);
    test.assert_no_compaction(cx).await;
    cx.executor()
        .advance_clock(crate::maximum_retry_delay_with_jitter(Duration::from_secs(
            3,
        )));
    cx.run_until_parked();
    assert_eq!(test.fake.pending_completions(), Vec::new());
}

#[gpui::test]
async fn test_subagent_parent_cancellation_before_acceptance(cx: &mut TestAppContext) {
    let test = SubagentCompactionTest::new(cx).await;
    let send = cx.update(|cx| {
        test.handle
            .send("subagent task prompt".into(), &cx.to_async())
    });
    while test
        .parent
        .read_with(cx, |thread, cx| thread.running_subagent_ids(cx).is_empty())
    {
        assert!(cx.executor().tick(), "subagent registers with its parent");
    }
    assert!(
        test.thread
            .read_with(cx, |thread, _| thread.last_user_message_id().is_none())
    );
    test.parent.update(cx, |thread, cx| thread.cancel(cx)).await;
    cx.run_until_parked();
    assert!(
        test.fake.pending_completions().is_empty(),
        "cancelled child must not start a provider request"
    );
    assert_eq!(send.await.unwrap_err().to_string(), "User canceled");
    test.assert_stopped(cx);
}

#[gpui::test]
async fn test_subagent_compaction_parent_cancellation(cx: &mut TestAppContext) {
    let test = SubagentCompactionTest::new(cx).await;
    let send = test.send("subagent task prompt", cx);
    test.tool_round(950_000, cx);
    let request = test.compaction_request();
    test.fake
        .send_text(&test.model, &request, "partial summary");
    cx.run_until_parked();
    assert!(!test.fake.is_stream_closed(&test.model, &request));
    test.parent.update(cx, |thread, cx| thread.cancel(cx)).await;
    assert_eq!(send.await.unwrap_err().to_string(), "User canceled");
    cx.run_until_parked();
    assert!(test.fake.is_stream_closed(&test.model, &request));
    test.assert_stopped(cx);
    test.assert_no_compaction(cx).await;
    test.fake.end_stream(&test.model, &request);
    cx.run_until_parked();
    assert_eq!(test.fake.pending_completions(), Vec::new());
}

#[gpui::test]
async fn test_subagent_compaction_error_propagation(cx: &mut TestAppContext) {
    for provider_error in [false, true] {
        let test = SubagentCompactionTest::new(cx).await;
        let send = test.send("subagent task prompt", cx);
        test.tool_round(950_000, cx);
        let error = if provider_error {
            test.fail_compaction(http_client::StatusCode::BAD_REQUEST, None, cx);
            "compaction provider error"
        } else {
            test.fake
                .end_stream(&test.model, &test.compaction_request());
            "Compaction produced an empty summary"
        };
        assert_eq!(
            send.await.unwrap_err().to_string(),
            format!(
                "Automatic context compaction failed: {error}\n\n\
                 Partial subagent output (last 3 messages, up to 4096 characters each):\n\n\
                 partial work"
            )
        );
        test.assert_stopped(cx);
        test.assert_no_compaction(cx).await;
        assert_eq!(test.fake.pending_completions(), Vec::new());
    }
}

#[gpui::test]
async fn test_subagent_error_propagation(cx: &mut TestAppContext) {
    let fake = init_test(cx);
    cx.update(|cx| {
        let mut settings = AgentSettings::get_global(cx).clone();
        settings.auto_compact.enabled = false;
        AgentSettings::override_global(settings, cx);
    });
    cx.update(|cx| {
        cx.update_flags(true, vec!["subagents".to_string()]);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/",
        json!({
            "a": {
                "b.md": "Lorem"
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/a").as_ref()], cx).await;
    let thread_store = cx.new(|cx| ThreadStore::new(cx));
    let agent =
        cx.update(|cx| NativeAgent::new(thread_store.clone(), Templates::new(), fs.clone(), cx));
    let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));

    let acp_thread = cx
        .update(|cx| {
            connection
                .clone()
                .new_session(project.clone(), PathList::new(&[Path::new("")]), cx)
        })
        .await
        .unwrap();
    let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
    let thread = agent.read_with(cx, |agent, _| {
        agent.sessions.get(&session_id).unwrap().thread.clone()
    });
    let model = fake.model("thread");

    thread.update(cx, |thread, cx| {
        thread.set_model(model.clone(), cx);
    });
    cx.run_until_parked();

    // Start the parent turn
    let send = cx.update(|cx| {
        connection.send_and_wait_for_completion(acp_thread.clone(), vec!["Prompt".into()], cx)
    });
    cx.run_until_parked();
    let request = fake.pending_completions_for(&model).pop().unwrap();
    fake.send_text(&model, &request, "spawning subagent");
    let subagent_tool_input = SpawnAgentToolInput {
        label: "label".to_string(),
        message: "subagent task prompt".to_string(),
        session_id: None,
        model: None,
        prompt_variant: crate::harness_profile::PromptVariant::Full,
        isolate_memory: false,
        report_contract: false,
        delegation_contract: None,
    };
    let subagent_tool_use = LanguageModelToolUse {
        id: "subagent_1".into(),
        name: SpawnAgentTool::NAME.into(),
        raw_input: serde_json::to_string(&subagent_tool_input).unwrap(),
        input: language_model::LanguageModelToolUseInput::Json(
            serde_json::to_value(&subagent_tool_input).unwrap(),
        ),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_event(
        &model,
        &request,
        LanguageModelCompletionEvent::ToolUse(subagent_tool_use),
    );
    fake.end_stream(&model, &request);

    cx.run_until_parked();

    let subagent_session_id = thread.read_with(cx, |thread, cx| {
        let subagent_ids = thread.running_subagent_ids(cx);
        assert_eq!(subagent_ids.len(), 1);
        subagent_ids.into_iter().next().unwrap()
    });

    let request = fake.pending_completions_for(&model).pop().unwrap();
    fake.send_text(&model, &request, "partial work");
    fake.send_error(
        &model,
        &request,
        LanguageModelCompletionError::from_http_status(
            LanguageModelProviderName::new("test"),
            http_client::StatusCode::PAYLOAD_TOO_LARGE,
            "prompt too large".to_string(),
            None,
        ),
    );
    fake.end_stream(&model, &request);

    cx.run_until_parked();

    thread.read_with(cx, |thread, cx| {
        assert_eq!(
            thread.running_subagent_ids(cx),
            Vec::new(),
            "The subagent should no longer be running"
        );
    });

    let request = fake.pending_completions_for(&model).pop().unwrap();
    assert_eq!(request.intent, Some(CompletionIntent::ToolResults));
    let tool_results = request
        .messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|content| match content {
            MessageContent::ToolResult(result) => Some(result),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(tool_results.len(), 1);
    let tool_result = tool_results.first().unwrap();
    assert_eq!(tool_result.tool_use_id.to_string(), "subagent_1");
    assert_eq!(&*tool_result.tool_name, SpawnAgentTool::NAME);
    assert!(tool_result.is_error);
    assert_eq!(
        tool_result.text_contents(),
        json!({
            "session_id": subagent_session_id,
            "error": concat!(
                "prompt too large\n\n",
                "Partial subagent output (last 3 messages, up to 4096 characters each):\n\n",
                "partial work",
            ),
        })
        .to_string(),
    );
    fake.send_text(&model, &request, "Response after error");
    fake.end_stream(&model, &request);

    send.await.unwrap();
}

#[gpui::test]
async fn test_edit_file_tool_deny_rule_blocks_edit(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({"sensitive_config.txt": "secret data"}))
        .await;
    let project = Project::test(fs.clone(), ["/root".as_ref()], cx).await;

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            EditFileTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![agent_settings::CompiledRegex::new(r"sensitive", false).unwrap()],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let context_server_registry =
        cx.new(|cx| crate::ContextServerRegistry::new(project.read(cx).context_server_store(), cx));
    let language_registry = project.read_with(cx, |project, _cx| project.languages().clone());
    let templates = crate::Templates::new();
    let thread = cx.new(|cx| {
        crate::Thread::new(
            project.clone(),
            cx.new(|_cx| prompt_store::ProjectContext::default()),
            context_server_registry,
            templates.clone(),
            None,
            cx,
        )
    });
    let action_log = cx.update(|cx| thread.read(cx).action_log.clone());

    let tool = Arc::new(crate::EditFileTool::new(
        project.clone(),
        thread.downgrade(),
        action_log,
        language_registry,
    ));
    let (event_stream, _rx) = crate::ToolCallEventStream::test();

    let task = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(crate::EditFileToolInput {
                path: "root/sensitive_config.txt".into(),
                edits: vec![],
            }),
            event_stream,
            cx,
        )
    });

    let result = task.await;
    assert!(result.is_err(), "expected edit to be blocked");
    assert!(
        result.unwrap_err().to_string().contains("blocked"),
        "error should mention the edit was blocked"
    );
}

#[gpui::test]
async fn test_delete_path_tool_deny_rule_blocks_deletion(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({"important_data.txt": "critical info"}))
        .await;
    let project = Project::test(fs.clone(), ["/root".as_ref()], cx).await;

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            DeletePathTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![agent_settings::CompiledRegex::new(r"important", false).unwrap()],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let action_log = cx.new(|_cx| action_log::ActionLog::new(project.clone()));

    let tool = Arc::new(crate::DeletePathTool::new(project, action_log));
    let (event_stream, _rx) = crate::ToolCallEventStream::test();

    let task = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(crate::DeletePathToolInput {
                path: "root/important_data.txt".to_string(),
            }),
            event_stream,
            cx,
        )
    });

    let result = task.await;
    assert!(result.is_err(), "expected deletion to be blocked");
    assert!(
        result.unwrap_err().contains("blocked"),
        "error should mention the deletion was blocked"
    );
}

#[gpui::test]
async fn test_move_path_tool_denies_if_destination_denied(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/root",
        json!({
            "safe.txt": "content",
            "protected": {}
        }),
    )
    .await;
    let project = Project::test(fs.clone(), ["/root".as_ref()], cx).await;

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            MovePathTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![agent_settings::CompiledRegex::new(r"protected", false).unwrap()],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let tool = Arc::new(crate::MovePathTool::new(project));
    let (event_stream, _rx) = crate::ToolCallEventStream::test();

    let task = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(crate::MovePathToolInput {
                source_path: "root/safe.txt".to_string(),
                destination_path: "root/protected/safe.txt".to_string(),
            }),
            event_stream,
            cx,
        )
    });

    let result = task.await;
    assert!(
        result.is_err(),
        "expected move to be blocked due to destination path"
    );
    assert!(
        result.unwrap_err().contains("blocked"),
        "error should mention the move was blocked"
    );
}

#[gpui::test]
async fn test_move_path_tool_denies_if_source_denied(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/root",
        json!({
            "secret.txt": "secret content",
            "public": {}
        }),
    )
    .await;
    let project = Project::test(fs.clone(), ["/root".as_ref()], cx).await;

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            MovePathTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![agent_settings::CompiledRegex::new(r"secret", false).unwrap()],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let tool = Arc::new(crate::MovePathTool::new(project));
    let (event_stream, _rx) = crate::ToolCallEventStream::test();

    let task = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(crate::MovePathToolInput {
                source_path: "root/secret.txt".to_string(),
                destination_path: "root/public/not_secret.txt".to_string(),
            }),
            event_stream,
            cx,
        )
    });

    let result = task.await;
    assert!(
        result.is_err(),
        "expected move to be blocked due to source path"
    );
    assert!(
        result.unwrap_err().contains("blocked"),
        "error should mention the move was blocked"
    );
}

#[gpui::test]
async fn test_copy_path_tool_deny_rule_blocks_copy(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/root",
        json!({
            "confidential.txt": "confidential data",
            "dest": {}
        }),
    )
    .await;
    let project = Project::test(fs.clone(), ["/root".as_ref()], cx).await;

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            CopyPathTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![
                    agent_settings::CompiledRegex::new(r"confidential", false).unwrap(),
                ],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let tool = Arc::new(crate::CopyPathTool::new(project));
    let (event_stream, _rx) = crate::ToolCallEventStream::test();

    let task = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(crate::CopyPathToolInput {
                source_path: "root/confidential.txt".to_string(),
                destination_path: "root/dest/copy.txt".to_string(),
            }),
            event_stream,
            cx,
        )
    });

    let result = task.await;
    assert!(result.is_err(), "expected copy to be blocked");
    assert!(
        result.unwrap_err().contains("blocked"),
        "error should mention the copy was blocked"
    );
}

#[gpui::test]
async fn test_web_search_tool_deny_rule_blocks_search(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            WebSearchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![
                    agent_settings::CompiledRegex::new(r"internal\.company", false).unwrap(),
                ],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let tool = Arc::new(crate::WebSearchTool);
    let (event_stream, _rx) = crate::ToolCallEventStream::test();

    let input: crate::WebSearchToolInput =
        serde_json::from_value(json!({"query": "internal.company.com secrets"})).unwrap();

    let task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));

    let result = task.await;
    assert!(result.is_err(), "expected search to be blocked");
    match result.unwrap_err() {
        crate::WebSearchToolOutput::Error { error } => {
            assert!(
                error.contains("blocked"),
                "error should mention the search was blocked"
            );
        }
        other => panic!("expected Error variant, got: {other:?}"),
    }
}

#[gpui::test]
async fn test_edit_file_tool_allow_rule_skips_confirmation(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({"README.md": "# Hello"}))
        .await;
    let project = Project::test(fs.clone(), ["/root".as_ref()], cx).await;

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            EditFileTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Confirm),
                always_allow: vec![agent_settings::CompiledRegex::new(r"\.md$", false).unwrap()],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let context_server_registry =
        cx.new(|cx| crate::ContextServerRegistry::new(project.read(cx).context_server_store(), cx));
    let language_registry = project.read_with(cx, |project, _cx| project.languages().clone());
    let templates = crate::Templates::new();
    let thread = cx.new(|cx| {
        crate::Thread::new(
            project.clone(),
            cx.new(|_cx| prompt_store::ProjectContext::default()),
            context_server_registry,
            templates.clone(),
            None,
            cx,
        )
    });
    let action_log = thread.read_with(cx, |thread, _cx| thread.action_log().clone());

    let tool = Arc::new(crate::EditFileTool::new(
        project,
        thread.downgrade(),
        action_log,
        language_registry,
    ));
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();

    let _task = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(crate::EditFileToolInput {
                path: "root/README.md".into(),
                edits: vec![],
            }),
            event_stream,
            cx,
        )
    });

    cx.run_until_parked();

    let event = rx.try_recv();
    assert!(
        !matches!(event, Ok(Ok(ThreadEvent::ToolCallAuthorization(_)))),
        "expected no authorization request for allowed .md file"
    );
}

#[gpui::test]
async fn test_edit_file_tool_allow_still_prompts_for_local_settings(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/root",
        json!({
            ".zed": {
                "settings.json": "{}"
            },
            "README.md": "# Hello"
        }),
    )
    .await;
    let project = Project::test(fs.clone(), ["/root".as_ref()], cx).await;

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.default = settings::ToolPermissionMode::Allow;
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let context_server_registry =
        cx.new(|cx| crate::ContextServerRegistry::new(project.read(cx).context_server_store(), cx));
    let language_registry = project.read_with(cx, |project, _cx| project.languages().clone());
    let templates = crate::Templates::new();
    let thread = cx.new(|cx| {
        crate::Thread::new(
            project.clone(),
            cx.new(|_cx| prompt_store::ProjectContext::default()),
            context_server_registry,
            templates.clone(),
            None,
            cx,
        )
    });
    let action_log = thread.read_with(cx, |thread, _cx| thread.action_log().clone());

    let tool = Arc::new(crate::EditFileTool::new(
        project,
        thread.downgrade(),
        action_log,
        language_registry,
    ));

    // Editing a file inside .zed/ should still prompt even with global default: allow,
    // because local settings paths are sensitive and require confirmation regardless.
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();
    let _task = cx.update(|cx| {
        tool.run(
            ToolInput::resolved(crate::EditFileToolInput {
                path: "root/.zed/settings.json".into(),
                edits: vec![],
            }),
            event_stream,
            cx,
        )
    });

    let _update = rx.expect_update_fields().await;
    let _auth = rx.expect_authorization().await;
}

#[gpui::test]
async fn test_fetch_tool_deny_rule_blocks_url(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            FetchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![
                    agent_settings::CompiledRegex::new(r"internal\.company\.com", false).unwrap(),
                ],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let http_client = gpui::http_client::FakeHttpClient::with_200_response();

    let tool = Arc::new(crate::FetchTool::new(http_client));
    let (event_stream, _rx) = crate::ToolCallEventStream::test();

    let input: crate::FetchToolInput =
        serde_json::from_value(json!({"url": "https://internal.company.com/api"})).unwrap();

    let task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));

    let result = task.await;
    assert!(result.is_err(), "expected fetch to be blocked");
    assert!(
        result.unwrap_err().contains("blocked"),
        "error should mention the fetch was blocked"
    );
}

#[gpui::test]
async fn test_fetch_tool_allow_rule_skips_confirmation(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            FetchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Confirm),
                always_allow: vec![agent_settings::CompiledRegex::new(r"docs\.rs", false).unwrap()],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        // The fetch tool also gates on the shared per-host network grant, so
        // grant docs.rs to keep this URL fully silent.
        settings
            .sandbox_permissions
            .network_hosts
            .push("docs.rs".into());
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let http_client = gpui::http_client::FakeHttpClient::with_200_response();

    let tool = Arc::new(crate::FetchTool::new(http_client));
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();

    let input: crate::FetchToolInput =
        serde_json::from_value(json!({"url": "https://docs.rs/some-crate"})).unwrap();

    let _task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));

    cx.run_until_parked();

    let event = rx.try_recv();
    assert!(
        !matches!(event, Ok(Ok(ThreadEvent::ToolCallAuthorization(_)))),
        "expected no authorization request for allowed and granted docs.rs URL"
    );
}

/// A fetch to a host that hasn't been granted network access prompts for the
/// shared per-host sandbox grant, even when the tool itself is allowed.
#[gpui::test]
async fn test_fetch_tool_prompts_for_ungranted_host(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            FetchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let http_client = gpui::http_client::FakeHttpClient::with_200_response();

    let tool = Arc::new(crate::FetchTool::new(http_client));
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();

    let input: crate::FetchToolInput =
        serde_json::from_value(json!({"url": "https://example.com/page"})).unwrap();

    let _task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));

    cx.run_until_parked();

    let authorization = rx.expect_authorization().await;
    let details = acp_thread::sandbox_authorization_details_from_meta(
        &authorization.tool_call.meta.value().cloned(),
    )
    .expect("an ungranted host should request a sandbox network grant");
    assert_eq!(details.network_hosts, vec!["example.com".to_string()]);
    assert!(!details.network_all_hosts);
}

/// A host already present in the shared sandbox grants lets a fetch proceed
/// without any prompt — the same grant the terminal tool records and consults.
#[gpui::test]
async fn test_fetch_tool_granted_host_skips_prompt(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        // Allow the tool itself so only the shared per-host grant is under test.
        settings.tool_permissions.tools.insert(
            FetchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        settings
            .sandbox_permissions
            .network_hosts
            .push("example.com".into());
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let http_client = gpui::http_client::FakeHttpClient::with_200_response();

    let tool = Arc::new(crate::FetchTool::new(http_client));
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();

    let input: crate::FetchToolInput =
        serde_json::from_value(json!({"url": "https://example.com/page"})).unwrap();

    let _task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));

    cx.run_until_parked();

    let event = rx.try_recv();
    assert!(
        !matches!(event, Ok(Ok(ThreadEvent::ToolCallAuthorization(_)))),
        "expected no authorization request for an already-granted host"
    );
}

/// Loopback / IP-literal hosts can't be granted individually, so without
/// unsandboxed access a fetch to them is refused with guidance to grant it.
#[gpui::test]
async fn test_fetch_tool_refuses_loopback_without_unsandboxed(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        // Allow the tool itself so the request reaches the per-host gate.
        settings.tool_permissions.tools.insert(
            FetchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let http_client = gpui::http_client::FakeHttpClient::with_200_response();

    let tool = Arc::new(crate::FetchTool::new(http_client));
    let (event_stream, _rx) = crate::ToolCallEventStream::test();

    let input: crate::FetchToolInput =
        serde_json::from_value(json!({"url": "http://localhost:3000/api"})).unwrap();

    let task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));
    let result = task.await;
    assert!(result.is_err(), "expected a loopback fetch to be refused");
    assert!(
        result.unwrap_err().contains("unsandboxed"),
        "error should point at unsandboxed access as the way to reach loopback hosts"
    );
}

/// Granting unsandboxed access lifts every fetch restriction, matching the
/// terminal: even loopback hosts become reachable and no per-host prompt is
/// requested.
#[gpui::test]
async fn test_fetch_tool_unsandboxed_lifts_restrictions(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.sandbox_permissions.allow_unsandboxed = true;
        // Allow the tool itself so only the per-host gate is under test.
        settings.tool_permissions.tools.insert(
            FetchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let http_client = gpui::http_client::FakeHttpClient::with_200_response();

    let tool = Arc::new(crate::FetchTool::new(http_client));
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();

    // A loopback host that could never be granted individually is reachable,
    // and no per-host authorization is requested.
    let input: crate::FetchToolInput =
        serde_json::from_value(json!({"url": "http://localhost:3000/api"})).unwrap();

    let _task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));

    cx.run_until_parked();

    let event = rx.try_recv();
    assert!(
        !matches!(event, Ok(Ok(ThreadEvent::ToolCallAuthorization(_)))),
        "expected no authorization request when unsandboxed access is granted"
    );
}

/// A granted host that redirects to a loopback target must not have that
/// redirect followed: loopback hosts can't be granted individually, so the hop
/// is refused just like a direct loopback fetch. This is the redirect variant of
/// the SSRF protection — the approved domain can't be used to bounce the request
/// onto the local machine.
#[gpui::test]
async fn test_fetch_tool_refuses_redirect_to_loopback(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            FetchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        settings
            .sandbox_permissions
            .network_hosts
            .push("example.com".into());
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let http_client = gpui::http_client::FakeHttpClient::create(|req| async move {
        let uri = req.uri().to_string();
        assert!(
            uri.contains("example.com"),
            "the loopback redirect target must never be requested, but saw {uri}"
        );
        Ok(gpui::http_client::Response::builder()
            .status(302)
            .header("location", "http://localhost:3000/internal")
            .body("".into())
            .unwrap())
    });

    let tool = Arc::new(crate::FetchTool::new(http_client));
    let (event_stream, _rx) = crate::ToolCallEventStream::test();

    let input: crate::FetchToolInput =
        serde_json::from_value(json!({"url": "https://example.com/start"})).unwrap();

    let task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));
    let result = task.await;
    assert!(
        result.is_err(),
        "expected a redirect to a loopback host to be refused"
    );
    assert!(
        result.unwrap_err().contains("unsandboxed"),
        "error should point at unsandboxed access as the way to reach loopback hosts"
    );
}

/// A granted host that redirects to a *different*, ungranted host triggers a
/// fresh per-host authorization prompt for the redirect target — the redirect is
/// not silently followed to a host the user never approved.
#[gpui::test]
async fn test_fetch_tool_reauthorizes_redirect_to_new_host(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            FetchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        settings
            .sandbox_permissions
            .network_hosts
            .push("example.com".into());
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let http_client = gpui::http_client::FakeHttpClient::create(|req| async move {
        let uri = req.uri().to_string();
        assert!(
            uri.contains("example.com"),
            "the ungranted redirect target must not be requested before authorization, \
             but saw {uri}"
        );
        Ok(gpui::http_client::Response::builder()
            .status(302)
            .header("location", "https://redirect-target.example/landing")
            .body("".into())
            .unwrap())
    });

    let tool = Arc::new(crate::FetchTool::new(http_client));
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();

    let input: crate::FetchToolInput =
        serde_json::from_value(json!({"url": "https://example.com/start"})).unwrap();

    let _task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));

    cx.run_until_parked();

    let authorization = rx.expect_authorization().await;
    let details = acp_thread::sandbox_authorization_details_from_meta(
        &authorization.tool_call.meta.value().cloned(),
    )
    .expect("a redirect to an ungranted host should request a sandbox network grant");
    assert_eq!(
        details.network_hosts,
        vec!["redirect-target.example".to_string()]
    );
    assert!(!details.network_all_hosts);
}

/// Redirects between paths on an already-granted host are followed without any
/// additional prompt, so ordinary redirects (http→https upgrades, trailing-slash
/// canonicalization, etc.) keep working after the per-hop authorization change.
#[gpui::test]
async fn test_fetch_tool_follows_same_host_redirect(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            FetchTool::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        settings
            .sandbox_permissions
            .network_hosts
            .push("example.com".into());
        agent_settings::AgentSettings::override_global(settings, cx);
    });

    let http_client = gpui::http_client::FakeHttpClient::create(|req| async move {
        let uri = req.uri().to_string();
        if uri.ends_with("/start") {
            Ok(gpui::http_client::Response::builder()
                .status(302)
                .header("location", "https://example.com/final")
                .body("".into())
                .unwrap())
        } else if uri.ends_with("/final") {
            Ok(gpui::http_client::Response::builder()
                .status(200)
                .header("content-type", "text/plain")
                .body("final content".into())
                .unwrap())
        } else {
            panic!("unexpected request to {uri}");
        }
    });

    let tool = Arc::new(crate::FetchTool::new(http_client));
    let (event_stream, mut rx) = crate::ToolCallEventStream::test();

    let input: crate::FetchToolInput =
        serde_json::from_value(json!({"url": "https://example.com/start"})).unwrap();

    let task = cx.update(|cx| tool.run(ToolInput::resolved(input), event_stream, cx));
    let result = task.await;
    assert_eq!(
        result.expect("same-host redirect should succeed"),
        "final content"
    );

    let event = rx.try_recv();
    assert!(
        !matches!(event, Ok(Ok(ThreadEvent::ToolCallAuthorization(_)))),
        "expected no authorization prompt for a redirect to an already-granted host"
    );
}

/// Approving one pending tool call with "Always for <tool>" auto-resolves
/// sibling pending authorizations for the same tool in the same turn.
#[gpui::test]
async fn test_always_allow_resolves_pending_authorizations(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(ToolRequiringPermission);
            thread.send(ClientUserMessageId::new(), ["abc"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Two parallel tool calls, both require permission.
    for id in ["tool_id_1", "tool_id_2"] {
        fake.send_last_event(
            &model,
            LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
                id: id.into(),
                name: ToolRequiringPermission::NAME.into(),
                raw_input: "{}".into(),
                input: language_model::LanguageModelToolUseInput::Json(json!({})),
                is_input_complete: true,
                thought_signature: None,
            }),
        );
    }
    fake.end_last(&model);

    let tool_call_auth_1 = next_tool_call_authorization(&mut events).await;
    let tool_call_auth_2 = next_tool_call_authorization(&mut events).await;

    // Approve the first with "always allow" — this persists a setting that
    // makes the tool unconditionally allowed. The second pending
    // authorization should resolve without user interaction.
    tool_call_auth_1
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("always_allow:tool_requiring_permission"),
            acp_v2::PermissionOptionKind::AllowAlways,
        ))
        .unwrap();
    cx.run_until_parked();

    // The second tool's receiver was dropped by the auto-resolve path, so
    // sending a late response should fail.
    let late_send = tool_call_auth_2
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("allow"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ));
    assert!(
        late_send.is_err(),
        "expected tool 2's response receiver to be dropped after auto-resolve"
    );

    let completion = fake.pending_completions().pop().unwrap();
    let message = completion.messages.last().unwrap();
    let results: Vec<_> = message
        .content
        .iter()
        .filter_map(|c| match c {
            language_model::MessageContent::ToolResult(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(
        results.len(),
        2,
        "both tool calls should have produced results"
    );
    assert!(
        results.iter().all(|r| !r.is_error),
        "both results should be successful after auto-resolve, got: {:?}",
        results
    );
}

/// Externally editing settings (e.g. the user opening settings.json and
/// adding an `always_allow` rule) resolves pending authorization prompts
/// for tool calls that match the new rule.
#[gpui::test]
async fn test_external_settings_edit_resolves_pending_authorization(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(ToolRequiringPermission);
            thread.send(ClientUserMessageId::new(), ["abc"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_id_1".into(),
            name: ToolRequiringPermission::NAME.into(),
            raw_input: "{}".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    let tool_call_auth = next_tool_call_authorization(&mut events).await;

    // Simulate the user editing settings.json to globally allow the tool.
    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            ToolRequiringPermission::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Allow),
                always_allow: vec![],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });
    cx.run_until_parked();

    // The pending prompt auto-resolves without the user clicking anything.
    let late_send = tool_call_auth
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("allow"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ));
    assert!(
        late_send.is_err(),
        "response receiver should have been dropped after settings-driven auto-resolve"
    );

    let completion = fake.pending_completions().pop().unwrap();
    let message = completion.messages.last().unwrap();
    let result = message
        .content
        .iter()
        .find_map(|c| match c {
            language_model::MessageContent::ToolResult(r) => Some(r),
            _ => None,
        })
        .expect("expected a tool result");
    assert!(!result.is_error, "tool should have been auto-allowed");
}

/// Externally adding a deny rule to settings dismisses a pending
/// authorization prompt and returns the tool call as denied.
#[gpui::test]
async fn test_external_deny_rule_resolves_pending_authorization(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(ToolRequiringPermission);
            thread.send(ClientUserMessageId::new(), ["abc"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_id_1".into(),
            name: ToolRequiringPermission::NAME.into(),
            raw_input: "{}".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    let tool_call_auth = next_tool_call_authorization(&mut events).await;

    // Simulate the user adding a deny default for the tool.
    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.tool_permissions.tools.insert(
            ToolRequiringPermission::NAME.into(),
            agent_settings::ToolRules {
                default: Some(settings::ToolPermissionMode::Deny),
                always_allow: vec![],
                always_deny: vec![],
                always_confirm: vec![],
                invalid_patterns: vec![],
            },
        );
        agent_settings::AgentSettings::override_global(settings, cx);
    });
    cx.run_until_parked();

    let late_send = tool_call_auth
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("allow"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ));
    assert!(
        late_send.is_err(),
        "response receiver should have been dropped after deny auto-resolve"
    );

    let completion = fake.pending_completions().pop().unwrap();
    let message = completion.messages.last().unwrap();
    let result = message
        .content
        .iter()
        .find_map(|c| match c {
            language_model::MessageContent::ToolResult(r) => Some(r),
            _ => None,
        })
        .expect("expected a tool result");
    assert!(
        result.is_error,
        "tool should have been auto-denied by the new rule"
    );
}

/// Unrelated settings changes must not spuriously resolve pending
/// authorizations: if the re-check still returns `Confirm`, the prompt
/// stays visible and waits for the user.
#[gpui::test]
async fn test_unrelated_settings_change_does_not_resolve_pending_authorization(
    cx: &mut TestAppContext,
) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(ToolRequiringPermission);
            thread.send(ClientUserMessageId::new(), ["abc"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_id_1".into(),
            name: ToolRequiringPermission::NAME.into(),
            raw_input: "{}".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model);

    let tool_call_auth = next_tool_call_authorization(&mut events).await;

    // Touch SettingsStore with a change that doesn't affect tool
    // permissions; the pending authorization should remain pending.
    cx.update(|cx| {
        let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
        settings.single_file_review = !settings.single_file_review;
        agent_settings::AgentSettings::override_global(settings, cx);
    });
    cx.run_until_parked();

    // The user still has to act — resolve with an Allow Once.
    tool_call_auth
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("allow"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ))
        .expect("response receiver should still be alive");
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    let message = completion.messages.last().unwrap();
    let result = message
        .content
        .iter()
        .find_map(|c| match c {
            language_model::MessageContent::ToolResult(r) => Some(r),
            _ => None,
        })
        .expect("expected a tool result");
    assert!(!result.is_error);
}

/// Approving one pending tool call with "Always for <tool A>" must not
/// dismiss a sibling pending authorization for a *different* tool: the
/// persisted rule is scoped to tool A, so tool B's prompt stays visible
/// and waits for the user.
#[gpui::test]
async fn test_always_allow_does_not_resolve_unrelated_tool_authorization(cx: &mut TestAppContext) {
    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.add_tool(ToolRequiringPermission);
            thread.add_tool(ToolRequiringPermission2);
            thread.send(ClientUserMessageId::new(), ["abc"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Two parallel tool calls, each for a distinct tool with its own
    // permission scope.
    for (id, name) in [
        ("tool_id_1", ToolRequiringPermission::NAME),
        ("tool_id_2", ToolRequiringPermission2::NAME),
    ] {
        fake.send_last_event(
            &model,
            LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
                id: id.into(),
                name: name.into(),
                raw_input: "{}".into(),
                input: language_model::LanguageModelToolUseInput::Json(json!({})),
                is_input_complete: true,
                thought_signature: None,
            }),
        );
    }
    fake.end_last(&model);

    let auth_a = next_tool_call_authorization(&mut events).await;
    let auth_b = next_tool_call_authorization(&mut events).await;

    // Match prompts back to their originating tools via the authorization
    // context so the test doesn't depend on scheduling order.
    let (auth_for_tool_1, auth_for_tool_2) = {
        let a_name = auth_a
            .context
            .as_ref()
            .expect("settings-driven authorization must carry a context")
            .tool_name
            .clone();
        if a_name == ToolRequiringPermission::NAME {
            (auth_a, auth_b)
        } else {
            (auth_b, auth_a)
        }
    };

    // Approve tool 1 with "always allow". Only tool 1's rule is persisted.
    auth_for_tool_1
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("always_allow:tool_requiring_permission"),
            acp_v2::PermissionOptionKind::AllowAlways,
        ))
        .unwrap();
    cx.run_until_parked();

    // Tool 2's receiver must still be alive: its permission is unrelated
    // to the rule that was just added, so its prompt stays pending.
    auth_for_tool_2
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("allow"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ))
        .expect("tool 2's response receiver should still be alive");
    cx.run_until_parked();

    let completion = fake.pending_completions().pop().unwrap();
    let message = completion.messages.last().unwrap();
    let results: Vec<_> = message
        .content
        .iter()
        .filter_map(|c| match c {
            language_model::MessageContent::ToolResult(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(
        results.len(),
        2,
        "both tool calls should have produced results"
    );
    assert!(
        results.iter().all(|r| !r.is_error),
        "both results should be successful, got: {:?}",
        results
    );
}

#[gpui::test]
async fn test_queued_message_ends_turn_at_boundary(cx: &mut TestAppContext) {
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    // Add a tool so we can simulate tool calls
    thread.update(cx, |thread, _cx| {
        thread.add_tool(EchoTool);
    });

    // Start a turn by sending a message
    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Use the echo tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Simulate the model making a tool call
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_1".into(),
            name: "echo".into(),
            raw_input: r#"{"text": "hello"}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "hello"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::ToolUse),
    );

    // Request that the turn end at the next boundary (a "steering" queued message)
    thread.update(cx, |thread, _cx| {
        thread.set_end_turn_at_next_boundary(true);
    });

    // Now end the stream - tool will run, and the boundary check should see the queue
    fake.end_last(&model);

    // Collect all events until the turn stops
    let all_events = collect_events_until_stop(&mut events, cx).await;

    // Verify we received the tool call event
    let tool_call_ids: Vec<_> = all_events
        .iter()
        .filter_map(|e| match e {
            Ok(ThreadEvent::ToolCallUpdate(acp_thread::ToolCallUpdate::V2(tc)))
                if tc.status == MaybeUndefined::Value(acp_v2::ToolCallStatus::Pending) =>
            {
                Some(tc.tool_call_id.to_string())
            }
            _ => None,
        })
        .collect();
    // User message is index 0, so the tool call is scoped to index 1 (see
    // `scoped_tool_call_id`).
    assert_eq!(
        tool_call_ids,
        vec![scoped_tool_call_id(1, &"tool_1".into()).to_string()],
        "Should have received a tool call event for our echo tool"
    );

    // The turn should have stopped with EndTurn
    let stop_reasons = stop_events(all_events);
    assert_eq!(
        stop_reasons,
        vec![acp_v2::StopReason::EndTurn],
        "Turn should have ended after tool completion due to queued message"
    );

    // Verify the boundary flag is still set
    thread.update(cx, |thread, _cx| {
        assert!(
            thread.end_turn_at_next_boundary(),
            "Should still have the end-turn-at-boundary flag set"
        );
    });

    // Thread should be idle now
    thread.update(cx, |thread, _cx| {
        assert!(
            thread.is_turn_complete(),
            "Thread should not be running after turn ends"
        );
    });
}

#[gpui::test]
async fn test_queued_message_does_not_end_turn_without_boundary_flag(cx: &mut TestAppContext) {
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(EchoTool);
    });

    let mut events = thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["Use the echo tool"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_1".into(),
            name: "echo".into(),
            raw_input: r#"{"text": "hello"}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "hello"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::ToolUse),
    );

    // Default behavior: even though a message is conceptually queued, we do NOT
    // set the boundary flag, so the agent must keep going past the tool boundary
    // (running to completion) rather than ending the turn early.
    fake.end_last(&model);
    cx.run_until_parked();

    // The agent should have issued a fresh completion request with the tool
    // results instead of stopping — proof it continued past the boundary.
    let continuation = fake.pending_completions();
    assert_eq!(
        continuation.len(),
        1,
        "Without the boundary flag, the turn should continue with another completion request"
    );

    // Let the continuation finish the turn naturally.
    fake.send_last_text(&model, "All done");
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
    );
    fake.end_last(&model);

    let all_events = collect_events_until_stop(&mut events, cx).await;
    let stop_reasons = stop_events(all_events);
    assert_eq!(
        stop_reasons,
        vec![acp_v2::StopReason::EndTurn],
        "Turn should end only after the agent finishes, not at the tool boundary"
    );
}

#[gpui::test]
async fn test_sibling_failure_interrupts_stream_reports_interruption_not_user_cancel(
    cx: &mut TestAppContext,
) {
    // zed-kask: false-halt fix (card bd7dbf68). Live incident 2026-10-15: a
    // parallel batch (edit_file + grep + curator_semantic_search) returned
    // "Tool canceled by user" on calls the operator did not cancel. Mechanism:
    // a streaming tool (edit_file) errored while its input was still streaming
    // → the event loop `break` (thread.rs `is_error && is_still_streaming`)
    // abandoned the batch → the non-streaming sibling's partial tool_use sat in
    // the pending message, never started → `flush_pending_message` stamped it
    // TOOL_CANCELED_MESSAGE because no more specific interruption cause was
    // set. The user had canceled nothing.
    //
    // This test pins the honest attribution: the never-started sibling gets
    // the interrupted-by-sibling-failure message (naming the real cause and
    // telling the model to re-issue the call), never the user-cancellation
    // message. The failing streaming tool keeps its own real error result.
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(StreamingFailingEchoTool {
            receive_chunks_until_failure: 1,
        });
        thread.add_tool(EchoTool);
    });

    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(
                ClientUserMessageId::new(),
                ["Use the streaming_failing_echo tool and the echo tool"],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();

    // The streaming tool is dispatched immediately on its partial input and
    // fails after one chunk while still streaming.
    let failing_tool_use = LanguageModelToolUse {
        id: "call_1".into(),
        name: StreamingFailingEchoTool::NAME.into(),
        raw_input: "hello".into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({ "text": "hello" })),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(failing_tool_use.clone()),
    );

    // The non-streaming sibling's input is emitted next, while the streaming
    // sibling is still consuming its chunks: this tool_use lands in the pending
    // message (never started — EchoTool does not support input streaming and
    // is_input_complete is false), exactly the incident shape.
    let abandoned_tool_use = LanguageModelToolUse {
        id: "call_2".into(),
        name: EchoTool::NAME.into(),
        raw_input: r#"{"text": "partial"#.into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({ "text": "partial" })),
        is_input_complete: false,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(abandoned_tool_use.clone()),
    );
    cx.run_until_parked();

    // End the stream without ever completing either input. The failing
    // streaming tool's error breaks the loop while its input is still
    // streaming, abandoning the already-delivered sibling — no `end_last`
    // needed (the loop break is the stream's terminal event for this round,
    // as in `test_streaming_tool_error_breaks_stream_loop_immediately`).
    cx.run_until_parked();

    // The turn must have flushed a tool result for the never-started sibling,
    // and it must be the interruption message — not a user cancellation. The
    // agent message owning both tool uses is the one that owns call_1's tool
    // use; search the thread's messages rather than assume it is the last one
    // (a continuation round may follow).
    thread.read_with(cx, |thread, _| {
        let owning_message = thread
            .find_agent_message_with_tool_use(&failing_tool_use.id)
            .expect("the flushed agent message owning the interrupted batch must exist");
        let failing_result = owning_message
            .tool_results
            .get(&failing_tool_use.id)
            .expect("the failing streaming tool's real error result must be present");
        assert!(failing_result.is_error);
        assert_eq!(failing_result.text_contents(), "failed");

        let abandoned_result = owning_message
            .tool_results
            .get(&abandoned_tool_use.id)
            .expect("the never-started sibling's tool use must have a flushed result");
        assert!(
            abandoned_result.is_error,
            "the never-started sibling's result must be an error"
        );
        assert_eq!(
            abandoned_result.text_contents(),
            "Tool call was interrupted because a sibling tool call in the same batch failed while the stream was still emitting this call's input; the call never started. The user canceled nothing. Re-issue this tool call.",
            "the never-started sibling must be reported as interrupted-by-sibling-failure, \
             never as canceled by the user (card bd7dbf68)"
        );
    });

    // (i) drain-and-continue: the continuation request must carry both real
    // results — the failing sibling's error and the never-started call's
    // interruption message — so the model can re-issue the abandoned call.
    let completions = fake.pending_completions();
    let continuation = completions
        .get(1)
        .expect("a continuation request must follow the interrupted batch");
    let result_texts: Vec<String> = continuation
        .messages
        .iter()
        .flat_map(|message| message.content.iter())
        .filter_map(|c| match c {
            language_model::MessageContent::ToolResult(r) => Some(r.text_contents()),
            _ => None,
        })
        .collect();
    assert_eq!(
        result_texts.len(),
        2,
        "the continuation must carry both real results (the failing sibling's \
         error and the never-started call's interruption message), got: {result_texts:?}"
    );
    assert!(
        result_texts.contains(&"failed".to_string()),
        "the failing streaming tool's real error must reach the model"
    );
    assert!(
        result_texts
            .iter()
            .any(|t| t.contains("Re-issue this tool call")),
        "the interrupted-sibling message must reach the model so it can re-issue"
    );
}

#[gpui::test]
async fn test_streaming_tool_error_breaks_stream_loop_immediately(cx: &mut TestAppContext) {
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(StreamingFailingEchoTool {
            receive_chunks_until_failure: 1,
        });
    });

    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(
                ClientUserMessageId::new(),
                ["Use the streaming_failing_echo tool"],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();

    let tool_use = LanguageModelToolUse {
        id: "call_1".into(),
        name: StreamingFailingEchoTool::NAME.into(),
        raw_input: "hello".into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({})),
        is_input_complete: false,
        thought_signature: None,
    };

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(tool_use.clone()),
    );

    cx.run_until_parked();

    let completions = fake.pending_completions();
    let last_completion = completions.last().unwrap();

    assert_eq!(
        last_completion.messages[1..],
        vec![
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec!["Use the streaming_failing_echo tool".into()],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec![language_model::MessageContent::ToolUse(tool_use.clone())],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec![language_model::MessageContent::ToolResult(
                    LanguageModelToolResult {
                        tool_use_id: tool_use.id.clone(),
                        tool_name: tool_use.name,
                        is_error: true,
                        content: vec!["failed".into()],
                        output: Some("failed".into()),
                    }
                )],
                cache: true,
                reasoning_details: None,
            },
        ]
    );
}

#[gpui::test]
async fn test_streaming_tool_error_waits_for_prior_tools_to_complete(cx: &mut TestAppContext) {
    init_test(cx);
    always_allow_tools(cx);

    let ThreadTest {
        model,
        fake,
        thread,
        ..
    } = setup(cx, TestModel::Fake).await;

    let (complete_streaming_echo_tool_call_tx, complete_streaming_echo_tool_call_rx) =
        oneshot::channel();

    thread.update(cx, |thread, _cx| {
        thread.add_tool(
            StreamingEchoTool::new().with_wait_until_complete(complete_streaming_echo_tool_call_rx),
        );
        thread.add_tool(StreamingFailingEchoTool {
            receive_chunks_until_failure: 1,
        });
    });

    let _events = thread
        .update(cx, |thread, cx| {
            thread.send(
                ClientUserMessageId::new(),
                ["Use the streaming_echo tool and the streaming_failing_echo tool"],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();

    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "call_1".into(),
            name: StreamingEchoTool::NAME.into(),
            raw_input: "hello".into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({ "text": "hello" })),
            is_input_complete: false,
            thought_signature: None,
        }),
    );
    let first_tool_use = LanguageModelToolUse {
        id: "call_1".into(),
        name: StreamingEchoTool::NAME.into(),
        raw_input: "hello world".into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({ "text": "hello world" })),
        is_input_complete: true,
        thought_signature: None,
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(first_tool_use.clone()),
    );
    let second_tool_use = LanguageModelToolUse {
        name: StreamingFailingEchoTool::NAME.into(),
        raw_input: "hello".into(),
        input: language_model::LanguageModelToolUseInput::Json(json!({ "text": "hello" })),
        is_input_complete: false,
        thought_signature: None,
        id: "call_2".into(),
    };
    fake.send_last_event(
        &model,
        LanguageModelCompletionEvent::ToolUse(second_tool_use.clone()),
    );

    cx.run_until_parked();

    complete_streaming_echo_tool_call_tx.send(()).unwrap();

    cx.run_until_parked();

    let completions = fake.pending_completions();
    let last_completion = completions.last().unwrap();

    assert_eq!(
        last_completion.messages[1..],
        vec![
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec![
                    "Use the streaming_echo tool and the streaming_failing_echo tool".into()
                ],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec![
                    language_model::MessageContent::ToolUse(first_tool_use.clone()),
                    language_model::MessageContent::ToolUse(second_tool_use.clone())
                ],
                cache: false,
                reasoning_details: None,
            },
            LanguageModelRequestMessage {
                role: Role::User,
                content: vec![
                    language_model::MessageContent::ToolResult(LanguageModelToolResult {
                        tool_use_id: second_tool_use.id.clone(),
                        tool_name: second_tool_use.name,
                        is_error: true,
                        content: vec!["failed".into()],
                        output: Some("failed".into()),
                    }),
                    language_model::MessageContent::ToolResult(LanguageModelToolResult {
                        tool_use_id: first_tool_use.id.clone(),
                        tool_name: first_tool_use.name,
                        is_error: false,
                        content: vec!["hello world".into()],
                        output: Some("hello world".into()),
                    }),
                ],
                cache: true,
                reasoning_details: None,
            },
        ]
    );
}

#[gpui::test]
async fn test_mid_turn_model_and_settings_refresh(cx: &mut TestAppContext) {
    let ThreadTest {
        model: model_a,
        fake,
        thread,
        fs,
        ..
    } = setup(cx, TestModel::Fake).await;

    thread.update(cx, |thread, _cx| {
        thread.add_tool(EchoTool);
        thread.add_tool(DelayTool);
    });

    // Set up two profiles: profile-a has both tools, profile-b has only DelayTool.
    fs.insert_file(
        paths::settings_file(),
        json!({
            "agent": {
                "profiles": {
                    "profile-a": {
                        "name": "Profile A",
                        "tools": {
                            EchoTool::NAME: true,
                            DelayTool::NAME: true,
                        }
                    },
                    "profile-b": {
                        "name": "Profile B",
                        "tools": {
                            DelayTool::NAME: true,
                        }
                    }
                }
            }
        })
        .to_string()
        .into_bytes(),
    )
    .await;
    cx.run_until_parked();

    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("profile-a".into()), cx);
        thread.set_thinking_effort(false.then(|| "default".to_string()), cx);
    });

    // Send a message — first iteration starts with model A, profile-a, thinking off.
    thread
        .update(cx, |thread, cx| {
            thread.send(ClientUserMessageId::new(), ["test mid-turn refresh"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // Verify first request has both tools and thinking disabled.
    let completions = fake.pending_completions_for(&model_a);
    assert_eq!(completions.len(), 1);
    let first_tools = tool_names_for_completion(&completions[0]);
    assert_eq!(first_tools, vec![DelayTool::NAME, EchoTool::NAME]);
    assert!(!completions[0].thinking_allowed);

    // Model A responds with an echo tool call.
    fake.send_last_event(
        &model_a,
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: "tool_1".into(),
            name: "echo".into(),
            raw_input: r#"{"text":"hello"}"#.into(),
            input: language_model::LanguageModelToolUseInput::Json(json!({"text": "hello"})),
            is_input_complete: true,
            thought_signature: None,
        }),
    );
    fake.end_last(&model_a);

    // Before the next iteration runs, switch to profile-b (only DelayTool),
    // swap in a new model, and enable thinking.
    let model_b = fake.update_model("model-b", |model| {
        model.name = LanguageModelName::from("Model B".to_string());
        model.supports_thinking = true;
    });
    thread.update(cx, |thread, cx| {
        thread.set_profile(AgentProfileId("profile-b".into()), cx);
        thread.set_model(model_b.clone(), cx);
        // zed-kask: thinking is the explicit toggle in the merged design; an
        // effort alone no longer implies it (upstream's capability guard).
        thread.set_thinking_enabled(true, cx);
        thread.set_thinking_effort(true.then(|| "default".to_string()), cx);
    });

    // Run until parked — processes the echo tool call, loops back, picks up
    // the new model/profile/thinking, and makes a second request to model B.
    cx.run_until_parked();

    // The second request should have gone to model B.
    let model_b_completions = fake.pending_completions_for(&model_b);
    assert_eq!(
        model_b_completions.len(),
        1,
        "second request should go to model B"
    );

    // Profile-b only has DelayTool, so echo should be gone.
    let second_tools = tool_names_for_completion(&model_b_completions[0]);
    assert_eq!(second_tools, vec![DelayTool::NAME]);

    // Thinking should now be enabled.
    assert!(model_b_completions[0].thinking_allowed);
}

#[gpui::test]
async fn test_recv_returns_serde_error_not_generic_message(_cx: &mut TestAppContext) {
    #[derive(Debug, Deserialize)]
    struct ToolWithRequiredFields {
        _command: String,
        _cd: String,
    }

    let (mut sender, input): (ToolInputSender, ToolInput<ToolWithRequiredFields>) =
        ToolInput::test();

    sender.send_full(json!({"_command": "ls"}));

    let error = input
        .recv()
        .await
        .expect_err("should fail with missing field");
    let error_message = error.to_string();

    assert!(
        error_message.contains("missing field"),
        "Expected serde error about missing field, got: {error_message}"
    );
    assert!(
        !error_message.contains("tool input was not fully received"),
        "Should not contain generic error message, got: {error_message}"
    );
}

#[gpui::test]
async fn test_next_returns_serde_error_for_streaming_tools(_cx: &mut TestAppContext) {
    #[derive(Debug, Deserialize)]
    struct StreamingToolInput {
        _text: String,
        _count: u32,
    }

    let (mut sender, mut input): (ToolInputSender, ToolInput<StreamingToolInput>) =
        ToolInput::test();

    sender.send_partial(json!({"_text": "hello"}));
    sender.send_full(json!({"_text": "hello"}));

    let partial = input.next().await.expect("partial should succeed");
    assert!(matches!(partial, ToolInputPayload::Partial(_)));

    let error_message = input
        .next()
        .await
        .err()
        .expect("full with missing field should fail")
        .to_string();

    assert!(
        error_message.contains("missing field"),
        "Expected serde error about missing field, got: {error_message}"
    );
}

#[gpui::test]
async fn test_recv_still_reports_channel_closed_when_no_data(_cx: &mut TestAppContext) {
    #[derive(Debug, Deserialize)]
    struct AnyInput {
        _value: String,
    }

    let (sender, input): (ToolInputSender, ToolInput<AnyInput>) = ToolInput::test();

    drop(sender);

    let error = input
        .recv()
        .await
        .expect_err("should fail when channel closes");
    let error_message = error.to_string();

    assert!(
        error_message.contains("tool input was not fully received"),
        "Expected channel-closed error, got: {error_message}"
    );
}

const SUBAGENT_CONTEXT_LIMIT_WARNING: &str = "The agent is nearing the end of its context window and has been stopped. You can prompt the thread again to have the agent wrap up or hand off its work.";

struct SubagentCompactionTest {
    _agent: Entity<NativeAgent>,
    _acp_thread: Entity<AcpThread>,
    parent: Entity<Thread>,
    thread: Entity<Thread>,
    environment: NativeThreadEnvironment,
    handle: Rc<dyn SubagentHandle>,
    fake: Arc<FakeLanguageModelProvider>,
    /// The model the subagent thread sends to.
    model: LanguageModel,
}

impl SubagentCompactionTest {
    async fn new(cx: &mut TestAppContext) -> Self {
        Self::new_with_files(json!({}), cx).await
    }

    async fn new_with_files(files: serde_json::Value, cx: &mut TestAppContext) -> Self {
        let fake = init_test(cx);
        cx.update(|cx| {
            let mut settings = AgentSettings::get_global(cx).clone();
            settings.auto_compact.enabled = true;
            settings.auto_compact.threshold = AutoCompactThreshold::Percentage(0.9);
            for profile in settings.profiles.values_mut() {
                profile
                    .tools
                    .insert(EchoTool::NAME.to_string().into(), true);
            }
            AgentSettings::override_global(settings, cx);
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/test"), files).await;
        let project = Project::test(fs.clone(), [path!("/test").as_ref()], cx).await;
        let store = cx.new(ThreadStore::new);
        let agent = cx.update(|cx| NativeAgent::new(store, Templates::new(), fs, cx));
        let connection = Rc::new(NativeAgentConnection(agent.clone(), ZED_AGENT_ID.clone()));
        let acp_thread = cx
            .update(|cx| connection.new_session(project, PathList::new(&[Path::new("")]), cx))
            .await
            .unwrap();
        let session_id = acp_thread.read_with(cx, |thread, _| thread.session_id().clone());
        let parent = agent.read_with(cx, |agent, _| {
            agent.sessions.get(&session_id).unwrap().thread.clone()
        });
        let model = fake.model("fake");
        parent.update(cx, |thread, cx| {
            thread.set_model(model.clone(), cx);
            // The child receives a snapshot of the parent's enabled tool
            // authority (delegation_for_child), so the parent must hold the
            // tool for the subagent to be allowed to use it.
            thread.add_tool(EchoTool);
        });
        let environment = NativeThreadEnvironment {
            agent: agent.downgrade(),
            thread: parent.downgrade(),
            acp_thread: acp_thread.downgrade(),
        };
        let handle = cx
            .update(|cx| {
                environment.create_subagent_thread(
                    "subagent".to_string(),
                    None,
                    crate::harness_profile::PromptVariant::Full,
                    false,
                    cx,
                )
            })
            .unwrap();
        let thread = agent.read_with(cx, |agent, _| {
            agent.sessions.get(&handle.id()).unwrap().thread.clone()
        });
        thread.update(cx, |thread, _| thread.add_tool(EchoTool));
        cx.run_until_parked();
        Self {
            _agent: agent,
            _acp_thread: acp_thread,
            parent,
            thread,
            environment,
            handle,
            fake,
            model,
        }
    }

    fn configure_compaction(
        &self,
        enabled: bool,
        max_tokens: u64,
        max_output_tokens: Option<u64>,
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            let mut settings = AgentSettings::get_global(cx).clone();
            settings.auto_compact.enabled = enabled;
            AgentSettings::override_global(settings, cx);
        });
        let model = self.fake.update_model("fake", |model| {
            model.max_token_count = max_tokens;
            model.max_input_tokens = max_tokens;
            model.max_output_tokens = max_output_tokens;
        });
        self.thread
            .update(cx, |thread, cx| thread.set_model(model, cx));
    }

    fn send(&self, message: &str, cx: &mut TestAppContext) -> Task<Result<String>> {
        let send = cx.update(|cx| self.handle.send(message.to_string(), &cx.to_async()));
        cx.run_until_parked();
        send
    }

    fn update_usage(&self, input_tokens: u64, cx: &mut TestAppContext) {
        self.fake.send_last_event(
            &self.model,
            LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
                input_tokens,
                ..TokenUsage::default()
            }),
        );
        cx.run_until_parked();
    }

    fn tool_round(&self, input_tokens: u64, cx: &mut TestAppContext) {
        self.fake.send_last_text(&self.model, "partial work");
        self.update_usage(input_tokens, cx);
        self.assert_running(cx);
        self.fake.send_last_event(
            &self.model,
            LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
                id: "echo_1".into(),
                name: EchoTool::NAME.into(),
                raw_input: r#"{"text":"tool output"}"#.to_string(),
                input: language_model::LanguageModelToolUseInput::Json(
                    json!({"text": "tool output"}),
                ),
                is_input_complete: true,
                thought_signature: None,
            }),
        );
        self.fake.end_last(&self.model);
        cx.run_until_parked();
    }

    fn compaction_request(&self) -> LanguageModelRequest {
        let mut requests = self.fake.pending_completions();
        assert_eq!(requests.len(), 1);
        let request = requests.pop().unwrap();
        assert_eq!(
            request.intent,
            Some(CompletionIntent::ThreadContextSummarization)
        );
        request
    }

    fn fail_compaction(
        &self,
        status: http_client::StatusCode,
        retry_after: Option<Duration>,
        cx: &mut TestAppContext,
    ) {
        let request = self.compaction_request();
        self.fake.send_text(&self.model, &request, "failed summary");
        self.fake.send_error(
            &self.model,
            &request,
            LanguageModelCompletionError::from_http_status(
                LanguageModelProviderName::new("test"),
                status,
                "compaction provider error".to_string(),
                retry_after,
            ),
        );
        self.fake.end_stream(&self.model, &request);
        cx.run_until_parked();
    }

    async fn assert_no_compaction(&self, cx: &mut TestAppContext) {
        let saved = self
            .thread
            .read_with(cx, |thread, cx| thread.to_db(cx))
            .await;
        assert_eq!(
            saved
                .messages
                .iter()
                .filter(|message| matches!(&***message, Message::Compaction(_)))
                .count(),
            0
        );
    }

    fn assert_running(&self, cx: &mut TestAppContext) {
        self.parent.read_with(cx, |thread, cx| {
            assert_eq!(thread.running_subagent_ids(cx), vec![self.handle.id()])
        });
        self.thread
            .read_with(cx, |thread, _| assert!(!thread.is_turn_complete()));
    }

    fn assert_stopped(&self, cx: &mut TestAppContext) {
        self.parent.read_with(cx, |thread, cx| {
            assert_eq!(thread.running_subagent_ids(cx), Vec::new())
        });
        self.thread
            .read_with(cx, |thread, _| assert!(thread.is_turn_complete()));
    }
}

/// expect: skill-use issue capture is always on and mechanical — a tool that
/// fails after the model activated a skill in the same thread is recorded
/// against that skill and its invoker, with no model report; a failure with
/// no active skill is not attributed to any skill.
/// [P9] Motivating: the learning loop's observe stage cannot depend on the
/// model remembering to report.
#[gpui::test]
async fn test_tool_failure_under_active_skill_is_recorded(cx: &mut TestAppContext) {
    let ThreadTest {
        fake,
        model,
        thread,
        fs: settings_fs,
        ..
    } = setup(cx, TestModel::Fake).await;
    always_allow_tools(cx);
    settings_fs
        .insert_file(
            paths::settings_file(),
            json!({
                "agent": {
                    "profiles": {
                        "skill-probe": {
                            "name": "Skill probe",
                            "tools": {
                                crate::SkillTool::NAME: true,
                                StreamingFailingEchoTool::NAME: true,
                            }
                        }
                    }
                },
                "tool_permissions": { "default": "allow" }
            })
            .to_string()
            .into_bytes(),
        )
        .await;
    cx.run_until_parked();

    let recorded = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = recorded.clone();
    let _recorder = crate::SKILL_TOOL_FAILURE_RECORDER.scoped_for_test(Arc::new(
        move |skill, invoker, tool, error| {
            if let Ok(mut entries) = captured.lock() {
                entries.push((
                    skill.to_string(),
                    invoker.to_string(),
                    tool.to_string(),
                    error.to_string(),
                ));
            }
        },
    ));

    let fs = fs::FakeFs::new(cx.executor());
    let content = "---\nname: probe-skill\ndescription: Probe\n---\n\nbody";
    fs.insert_tree("/skills", json!({ "probe-skill": { "SKILL.md": content } }))
        .await;
    let skill = agent_skills::parse_skill_frontmatter(
        Path::new("/skills/probe-skill/SKILL.md"),
        content,
        agent_skills::SkillSource::Global,
    )
    .expect("probe skill");
    // Core skills are pre-authorized, so the probe does not wait on a prompt.
    let skill = agent_skills::Skill {
        core: true,
        ..skill
    };
    let skills = Arc::new(vec![skill]);
    let fs_for_body = fs.clone();
    thread.update(cx, |thread, _cx| {
        thread.add_tool(StreamingFailingEchoTool {
            receive_chunks_until_failure: 0,
        });
        thread.add_tool(crate::SkillTool::with_body_resolver(
            move |_cx| skills.clone(),
            move |skill, cx| {
                let fs = fs_for_body.clone();
                cx.spawn(async move |_| {
                    Ok(agent_skills::read_skill_body(fs.as_ref(), &skill.skill_file_path).await?)
                })
            },
        ));
    });

    let tool_use = |id: &str, name: &str, input: serde_json::Value| {
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: id.into(),
            name: name.into(),
            raw_input: input.to_string(),
            input: language_model::LanguageModelToolUseInput::Json(input),
            is_input_complete: true,
            thought_signature: None,
        })
    };

    let _events = thread
        .update(cx, |thread, cx| {
            thread.set_profile(AgentProfileId("skill-probe".into()), cx);
            thread.send(ClientUserMessageId::new(), ["go"], cx)
        })
        .unwrap();
    cx.run_until_parked();

    // A failure before any skill is active is not a skill-use issue.
    fake.send_last_event(
        &model,
        tool_use("t0", StreamingFailingEchoTool::NAME, json!({ "text": "x" })),
    );
    fake.end_last(&model);
    cx.run_until_parked();
    assert!(recorded.lock().expect("lock").is_empty());

    fake.send_last_event(
        &model,
        tool_use("t1", "skill", json!({ "name": "probe-skill" })),
    );
    fake.end_last(&model);
    cx.run_until_parked();
    fake.send_last_event(
        &model,
        tool_use("t2", StreamingFailingEchoTool::NAME, json!({ "text": "x" })),
    );
    fake.end_last(&model);
    cx.run_until_parked();

    let entries = recorded.lock().expect("lock").clone();
    assert_eq!(
        entries.len(),
        1,
        "exactly the post-activation failure: {entries:?}"
    );
    let (skill, invoker, tool, error) = &entries[0];
    assert_eq!(skill, "probe-skill");
    assert_eq!(invoker, "Zed Agent");
    assert_eq!(tool, StreamingFailingEchoTool::NAME);
    assert!(error.contains("failed"), "error text: {error}");
}

mod elicitation_hold_barrier {
    use super::*;
    use crate::tools::{
        GoalCloseTool, NativeGoalDecision, NativeGoalEvidence, NativeGoalHost, NativeGoalPrompt,
        NativeGoalSubmission,
    };
    use collections::HashMap;
    use pretty_assertions::assert_eq;
    use std::sync::{Mutex, OnceLock};

    #[derive(Default)]
    struct TestNativeGoalHost {
        submissions: Mutex<Vec<(String, NativeGoalDecision)>>,
    }

    impl TestNativeGoalHost {
        fn recorded_goal_ids_with_prefix(&self, prefix: &str) -> Vec<String> {
            self.submissions
                .lock()
                .unwrap()
                .iter()
                .filter(|(goal_id, _)| goal_id.starts_with(prefix))
                .map(|(goal_id, _)| goal_id.clone())
                .collect()
        }
    }

    impl NativeGoalHost for TestNativeGoalHost {
        fn prepare(
            &self,
            goal_id: &str,
            _actor: hkask_types::WebID,
            _evidence: &[NativeGoalEvidence],
            _correction: bool,
        ) -> std::result::Result<NativeGoalPrompt, String> {
            Ok(NativeGoalPrompt {
                spec_digest: format!("sha256:{:064x}", goal_id.len()),
                message: format!("Close goal {goal_id}?"),
                supersedes_event_id: None,
            })
        }

        fn submit(
            &self,
            submission: NativeGoalSubmission,
        ) -> std::result::Result<serde_json::Value, String> {
            self.submissions
                .lock()
                .unwrap()
                .push((submission.goal_id.clone(), submission.decision));
            Ok(json!({
                "id": submission.goal_id,
                "status": "closed"
            }))
        }
    }

    fn install_shared_goal_host() -> Arc<TestNativeGoalHost> {
        static SHARED_HOST: OnceLock<Arc<TestNativeGoalHost>> = OnceLock::new();
        let host = SHARED_HOST
            .get_or_init(|| {
                let host = Arc::new(TestNativeGoalHost::default());
                crate::set_native_goal_host(Some(host.clone()));
                host
            })
            .clone();
        host
    }

    #[derive(JsonSchema, Serialize, Deserialize)]
    struct CancellableDecisionInput {
        id: String,
    }

    struct CancellableDecisionTool {
        cancel_receivers: Arc<Mutex<HashMap<String, oneshot::Receiver<()>>>>,
    }

    impl AgentTool for CancellableDecisionTool {
        type Input = CancellableDecisionInput;
        type Output = String;

        const NAME: &'static str = "cancellable_decision";

        fn kind() -> acp_v2::ToolKind {
            acp_v2::ToolKind::Other
        }

        fn initial_title(
            &self,
            _input: std::result::Result<Self::Input, serde_json::Value>,
            _cx: &mut App,
        ) -> gpui::SharedString {
            "Cancellable Decision".into()
        }

        fn run(
            self: Arc<Self>,
            input: ToolInput<Self::Input>,
            event_stream: ToolCallEventStream,
            cx: &mut App,
        ) -> Task<std::result::Result<Self::Output, Self::Output>> {
            let cancel_receivers = self.cancel_receivers.clone();
            cx.spawn(async move |cx| {
                let input = input.recv().await.map_err(|e| e.to_string())?;
                let cancel_rx = cancel_receivers.lock().unwrap().remove(&input.id);
                let decision_task = cx.update(|cx| {
                    event_stream.prompt_for_decision(
                        Some(format!("Decision {}", input.id)),
                        Some(format!("Confirm {}", input.id)),
                        vec![acp_v2::PermissionOption::new(
                            acp_v2::PermissionOptionId::new("proceed"),
                            "Proceed",
                            acp_v2::PermissionOptionKind::AllowOnce,
                        )],
                        cx,
                    )
                });

                if let Some(cancel_rx) = cancel_rx {
                    let mut decision_task = decision_task.fuse();
                    futures::select_biased! {
                        _ = cancel_rx.fuse() => {
                            Err(format!("cancelled:{}", input.id))
                        }
                        outcome = decision_task => {
                            let selected = outcome.map_err(|e| e.to_string())?;
                            Ok(format!("{}:{}", input.id, selected.0))
                        }
                    }
                } else {
                    let selected = decision_task.await.map_err(|e| e.to_string())?;
                    Ok(format!("{}:{}", input.id, selected.0))
                }
            })
        }
    }

    fn drain_ready_events(events: &mut UnboundedReceiver<Result<ThreadEvent>>) -> Vec<ThreadEvent> {
        let mut drained = Vec::new();
        while let Ok(event) = events.try_recv() {
            drained.push(event.expect("thread event must not error"));
        }
        drained
    }

    fn make_tool_use(
        id: &str,
        name: &str,
        input: serde_json::Value,
    ) -> LanguageModelCompletionEvent {
        LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
            id: id.into(),
            name: name.into(),
            raw_input: input.to_string(),
            input: language_model::LanguageModelToolUseInput::Json(input),
            is_input_complete: true,
            thought_signature: None,
        })
    }

    #[gpui::test]
    async fn fb_1_dual_parallel_prompt_for_decision_serialization(cx: &mut TestAppContext) {
        let host = install_shared_goal_host();

        let ThreadTest {
            model,
            fake,
            thread,
            fs,
            ..
        } = setup(cx, TestModel::Fake).await;

        fs.insert_file(
            paths::settings_file(),
            json!({
                "agent": {
                    "profiles": {
                        "elicitation-fb1": {
                            "name": "Elicitation FB1",
                            "tools": {
                                GoalCloseTool::NAME: true,
                            }
                        }
                    }
                }
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        cx.run_until_parked();

        let mut events = thread
            .update(cx, |thread, cx| {
                thread.set_profile(AgentProfileId("elicitation-fb1".into()), cx);
                thread.add_tool(GoalCloseTool);
                thread.send(ClientUserMessageId::new(), ["Close both goals"], cx)
            })
            .unwrap();
        cx.run_until_parked();

        fake.send_last_event(
            &model,
            make_tool_use(
                "call_1",
                GoalCloseTool::NAME,
                json!({ "goal_id": "goal-fb1-alpha" }),
            ),
        );
        fake.send_last_event(
            &model,
            make_tool_use(
                "call_2",
                GoalCloseTool::NAME,
                json!({ "goal_id": "goal-fb1-beta" }),
            ),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        let mut active_prompts: Vec<ToolCallAuthorization> = Vec::new();
        let mut max_concurrent_active_prompts = 0usize;
        let mut resolved_count = 0usize;

        while resolved_count < 2 {
            for event in drain_ready_events(&mut events) {
                if let ThreadEvent::ToolCallAuthorization(auth) = event {
                    assert_eq!(auth.kind, acp_thread::AuthorizationKind::ActionChoice);
                    active_prompts.push(auth);
                }
            }
            max_concurrent_active_prompts = max_concurrent_active_prompts.max(active_prompts.len());
            assert!(
                !active_prompts.is_empty(),
                "expected at least one pending ActionChoice prompt after resolved_count={resolved_count}"
            );

            let next_auth = active_prompts.remove(0);
            next_auth
                .response
                .send(acp_thread::SelectedPermissionOutcome::new(
                    acp_v2::PermissionOptionId::new("accomplished_achieved"),
                    acp_v2::PermissionOptionKind::AllowOnce,
                ))
                .expect("ActionChoice receiver should be open");
            resolved_count += 1;
            cx.run_until_parked();
        }

        fake.send_last_text(&model, "Both goals closed.");
        fake.send_last_event(
            &model,
            LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        let recorded = host.recorded_goal_ids_with_prefix("goal-fb1-");
        eprintln!(
            "[ELICITATION_METRIC] fixture=fb_1 max_concurrent_active_prompts={max_concurrent_active_prompts} recorded={recorded:?}"
        );

        assert_eq!(
            recorded,
            vec!["goal-fb1-alpha".to_string(), "goal-fb1-beta".to_string()]
        );
        assert_eq!(
            max_concurrent_active_prompts, 1,
            "dual parallel prompt_for_decision calls must never exceed 1 active modal"
        );
    }

    #[gpui::test]
    async fn fb_2_goal_close_action_choice_holds_sibling_edit_mutation(cx: &mut TestAppContext) {
        let _host = install_shared_goal_host();

        let ThreadTest {
            model,
            fake,
            thread,
            fs,
            ..
        } = setup(cx, TestModel::Fake).await;
        always_allow_tools(cx);

        fs.insert_tree(
            path!("/test"),
            json!({
                "readme.md": "reference note\n",
                "target.txt": "state-0\n"
            }),
        )
        .await;
        fs.insert_file(
            paths::settings_file(),
            json!({
                "agent": {
                    "profiles": {
                        "elicitation-fb2": {
                            "name": "Elicitation FB2",
                            "tools": {
                                GoalCloseTool::NAME: true,
                                crate::EditFileTool::NAME: true,
                                crate::ReadFileTool::NAME: true,
                            }
                        }
                    },
                    "tool_permissions": { "default": "allow" }
                }
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        cx.run_until_parked();

        let env: Rc<dyn crate::ThreadEnvironment> = Rc::new(FakeThreadEnvironment::default());
        let mut events = thread
            .update(cx, |thread, cx| {
                thread.set_profile(AgentProfileId("elicitation-fb2".into()), cx);
                thread.add_default_tools(env, cx);
                thread.send(ClientUserMessageId::new(), ["Close goal and edit file"], cx)
            })
            .unwrap();
        cx.run_until_parked();

        // Batch 1: edit_file emitted BEFORE kanban_goal_close alongside read-only read_file.
        fake.send_last_event(
            &model,
            make_tool_use(
                "edit_1",
                crate::EditFileTool::NAME,
                json!({
                    "path": "test/target.txt",
                    "edits": [{ "old_text": "state-0", "new_text": "state-1" }]
                }),
            ),
        );
        fake.send_last_event(
            &model,
            make_tool_use(
                "goal_1",
                GoalCloseTool::NAME,
                json!({ "goal_id": "goal-fb2-turn1" }),
            ),
        );
        fake.send_last_event(
            &model,
            make_tool_use(
                "read_1",
                crate::ReadFileTool::NAME,
                json!({ "path": "test/readme.md" }),
            ),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        let mut pending_auth = None;
        for event in drain_ready_events(&mut events) {
            if let ThreadEvent::ToolCallAuthorization(auth) = event {
                pending_auth = Some(auth);
            }
        }
        let auth_1 = pending_auth.expect("expected ActionChoice prompt for goal_1");

        // Check whether read-only sibling completed while ActionChoice hold is active.
        let req_while_held_1 = thread
            .update(cx, |thread, cx| {
                thread.build_completion_request(CompletionIntent::ToolResults, cx)
            })
            .unwrap();
        let readonly_completed_1 = req_while_held_1.messages.iter().any(|msg| {
            msg.content.iter().any(|c| {
                matches!(
                    c,
                    MessageContent::ToolResult(r)
                        if r.tool_use_id == LanguageModelToolUseId::from("read_1") && !r.is_error
                )
            })
        });

        let disk_while_held_1 = fs
            .load(path!("/test/target.txt").as_ref())
            .await
            .expect("target.txt exists");
        let mutated_while_held_1 = disk_while_held_1 != "state-0\n";

        auth_1
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new("accomplished_achieved"),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .unwrap();
        cx.run_until_parked();

        let disk_after_release_1 = fs
            .load(path!("/test/target.txt").as_ref())
            .await
            .expect("target.txt exists");
        assert_eq!(disk_after_release_1, "state-1\n");

        // Batch 2 (continuation): kanban_goal_close emitted BEFORE edit_file alongside read_file.
        fake.send_last_event(
            &model,
            make_tool_use(
                "goal_2",
                GoalCloseTool::NAME,
                json!({ "goal_id": "goal-fb2-turn2" }),
            ),
        );
        fake.send_last_event(
            &model,
            make_tool_use(
                "edit_2",
                crate::EditFileTool::NAME,
                json!({
                    "path": "test/target.txt",
                    "edits": [{ "old_text": "state-1", "new_text": "state-2" }]
                }),
            ),
        );
        fake.send_last_event(
            &model,
            make_tool_use(
                "read_2",
                crate::ReadFileTool::NAME,
                json!({ "path": "test/readme.md" }),
            ),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        let mut pending_auth_2 = None;
        for event in drain_ready_events(&mut events) {
            if let ThreadEvent::ToolCallAuthorization(auth) = event {
                pending_auth_2 = Some(auth);
            }
        }
        let auth_2 = pending_auth_2.expect("expected ActionChoice prompt for goal_2");

        let req_while_held_2 = thread
            .update(cx, |thread, cx| {
                thread.build_completion_request(CompletionIntent::ToolResults, cx)
            })
            .unwrap();
        let readonly_completed_2 = req_while_held_2.messages.iter().any(|msg| {
            msg.content.iter().any(|c| {
                matches!(
                    c,
                    MessageContent::ToolResult(r)
                        if r.tool_use_id == LanguageModelToolUseId::from("read_2") && !r.is_error
                )
            })
        });

        let disk_while_held_2 = fs
            .load(path!("/test/target.txt").as_ref())
            .await
            .expect("target.txt exists");
        let mutated_while_held_2 = disk_while_held_2 != "state-1\n";

        auth_2
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new("accomplished_achieved"),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .unwrap();
        cx.run_until_parked();

        let disk_after_release_2 = fs
            .load(path!("/test/target.txt").as_ref())
            .await
            .expect("target.txt exists");
        assert_eq!(disk_after_release_2, "state-2\n");

        fake.send_last_text(&model, "Done.");
        fake.send_last_event(
            &model,
            LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        eprintln!(
            "[ELICITATION_METRIC] fixture=fb_2 mutated_while_held_1={mutated_while_held_1} mutated_while_held_2={mutated_while_held_2} readonly_completed_1={readonly_completed_1} readonly_completed_2={readonly_completed_2}"
        );

        assert!(
            readonly_completed_1 && readonly_completed_2,
            "read-only sibling read_file must complete without blocking while ActionChoice is held"
        );
        assert!(
            !mutated_while_held_1 && !mutated_while_held_2,
            "mutating sibling edit_file must not write while ActionChoice hold is unresolved (batch1={mutated_while_held_1}, batch2={mutated_while_held_2})"
        );
    }

    #[gpui::test]
    async fn fb_3_cancelled_elicitation_drops_guard_and_unblocks_waiter(cx: &mut TestAppContext) {
        let ThreadTest {
            model,
            fake,
            thread,
            fs,
            ..
        } = setup(cx, TestModel::Fake).await;

        fs.insert_file(
            paths::settings_file(),
            json!({
                "agent": {
                    "profiles": {
                        "elicitation-fb3": {
                            "name": "Elicitation FB3",
                            "tools": {
                                CancellableDecisionTool::NAME: true,
                            }
                        }
                    }
                }
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        cx.run_until_parked();

        let (cancel_tx_1, cancel_rx_1) = oneshot::channel::<()>();
        let cancel_map = Arc::new(Mutex::new(HashMap::default()));
        cancel_map
            .lock()
            .unwrap()
            .insert("first".to_string(), cancel_rx_1);

        let mut events = thread
            .update(cx, |thread, cx| {
                thread.set_profile(AgentProfileId("elicitation-fb3".into()), cx);
                thread.add_tool(CancellableDecisionTool {
                    cancel_receivers: cancel_map.clone(),
                });
                thread.send(ClientUserMessageId::new(), ["Run two decisions"], cx)
            })
            .unwrap();
        cx.run_until_parked();

        fake.send_last_event(
            &model,
            make_tool_use(
                "d1",
                CancellableDecisionTool::NAME,
                json!({ "id": "first" }),
            ),
        );
        fake.send_last_event(
            &model,
            make_tool_use(
                "d2",
                CancellableDecisionTool::NAME,
                json!({ "id": "second" }),
            ),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        let mut pre_cancel_prompts = Vec::new();
        for event in drain_ready_events(&mut events) {
            if let ThreadEvent::ToolCallAuthorization(auth) = event {
                pre_cancel_prompts.push(auth);
            }
        }
        let initial_prompts_before_cancel = pre_cancel_prompts.len();

        // Cancel the first decision task mid-await! Its RAII hold guard must drop
        // and unblock the queued second decision without deadlock.
        cancel_tx_1.send(()).unwrap();
        cx.run_until_parked();

        let mut post_cancel_prompts = Vec::new();
        for event in drain_ready_events(&mut events) {
            if let ThreadEvent::ToolCallAuthorization(auth) = event {
                post_cancel_prompts.push(auth);
            }
        }
        let post_cancel_prompts_len = post_cancel_prompts.len();

        // Resolve the second decision whether it arrived pre-cancel (unguarded baseline)
        // or post-cancel (guarded challenger) so the turn terminates cleanly.
        let second_auth = if let Some(auth) = post_cancel_prompts.pop() {
            auth
        } else {
            pre_cancel_prompts
                .into_iter()
                .find(|auth| auth.tool_call.tool_call_id.0.as_ref().ends_with("d2"))
                .expect("second decision prompt must be reachable")
        };

        second_auth
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new("proceed"),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("second decision receiver must remain open");
        cx.run_until_parked();

        let completion = fake
            .pending_completions()
            .pop()
            .expect("turn must advance to next completion without deadlocking");
        let last_msg = completion.messages.last().unwrap();
        let d2_succeeded = last_msg.content.iter().any(|c| {
            matches!(
                c,
                MessageContent::ToolResult(r)
                    if r.tool_use_id == LanguageModelToolUseId::from("d2") && !r.is_error
            )
        });

        eprintln!(
            "[ELICITATION_METRIC] fixture=fb_3 initial_prompts_before_cancel={initial_prompts_before_cancel} post_cancel_prompts_len={post_cancel_prompts_len} d2_succeeded={d2_succeeded}"
        );

        assert!(
            d2_succeeded,
            "second decision must unblock and succeed after first cancels"
        );
        assert_eq!(
            initial_prompts_before_cancel, 1,
            "waiter must remain held until active elicitation drops; observed {initial_prompts_before_cancel} prompts before cancel"
        );
    }

    #[derive(JsonSchema, Serialize, Deserialize)]
    struct ConcurrentReadProbeInput {
        slot: String,
    }

    struct ConcurrentReadProbeTool {
        in_flight: Arc<AtomicUsize>,
        max_in_flight: Arc<AtomicUsize>,
        release_rx: watch::Receiver<bool>,
    }

    impl AgentTool for ConcurrentReadProbeTool {
        type Input = ConcurrentReadProbeInput;
        type Output = String;

        const NAME: &'static str = "concurrent_read_probe";

        fn kind() -> acp_v2::ToolKind {
            acp_v2::ToolKind::Read
        }

        fn initial_title(
            &self,
            _input: std::result::Result<Self::Input, serde_json::Value>,
            _cx: &mut App,
        ) -> gpui::SharedString {
            "Concurrent Read Probe".into()
        }

        fn run(
            self: Arc<Self>,
            input: ToolInput<Self::Input>,
            _event_stream: ToolCallEventStream,
            cx: &mut App,
        ) -> Task<std::result::Result<Self::Output, Self::Output>> {
            let in_flight = self.in_flight.clone();
            let max_in_flight = self.max_in_flight.clone();
            let mut release_rx = self.release_rx.clone();
            cx.spawn(async move |_cx| {
                let input = input.recv().await.map_err(|e| e.to_string())?;
                let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                max_in_flight.fetch_max(now, Ordering::SeqCst);
                while !*release_rx.borrow() {
                    if release_rx.changed().await.is_err() {
                        break;
                    }
                }
                in_flight.fetch_sub(1, Ordering::SeqCst);
                Ok(format!("read_ok:{}", input.slot))
            })
        }
    }

    #[gpui::test]
    async fn ho_1_mixed_permission_grant_and_request_elicitation_fifo_order(
        cx: &mut TestAppContext,
    ) {
        let ThreadTest {
            model,
            fake,
            thread,
            fs,
            ..
        } = setup(cx, TestModel::Fake).await;

        fs.insert_file(
            paths::settings_file(),
            json!({
                "agent": {
                    "profiles": {
                        "elicitation-ho1": {
                            "name": "Elicitation HO1",
                            "tools": {
                                ToolRequiringPermission::NAME: true,
                                crate::AskUserTool::NAME: true,
                            }
                        }
                    },
                    "tool_permissions": { "default": "confirm" }
                }
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        cx.run_until_parked();

        let env: Rc<dyn crate::ThreadEnvironment> = Rc::new(FakeThreadEnvironment::default());
        let mut events = thread
            .update(cx, |thread, cx| {
                thread.set_profile(AgentProfileId("elicitation-ho1".into()), cx);
                thread.add_default_tools(env, cx);
                thread.add_tool(ToolRequiringPermission);
                thread.send(ClientUserMessageId::new(), ["Mixed prompts"], cx)
            })
            .unwrap();
        cx.run_until_parked();

        // Round 1: PermissionGrant first, Elicitation second.
        fake.send_last_event(
            &model,
            make_tool_use("perm_1", ToolRequiringPermission::NAME, json!({})),
        );
        fake.send_last_event(
            &model,
            make_tool_use(
                "ask_1",
                crate::AskUserTool::NAME,
                json!({
                    "question": "Pick option A or B",
                    "options": ["Option A", "Option B"]
                }),
            ),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        let mut max_concurrent_modals = 0usize;
        let mut round1_order: Vec<&'static str> = Vec::new();

        let step1_events = drain_ready_events(&mut events);
        let mut step1_auths = Vec::new();
        let mut step1_elicits = Vec::new();
        for ev in step1_events {
            match ev {
                ThreadEvent::ToolCallAuthorization(a) => step1_auths.push(a),
                ThreadEvent::Elicitation(e) => step1_elicits.push(e),
                _ => {}
            }
        }
        max_concurrent_modals = max_concurrent_modals.max(step1_auths.len() + step1_elicits.len());
        assert_eq!(step1_auths.len(), 1, "PermissionGrant must arrive first");
        assert_eq!(
            step1_elicits.len(),
            0,
            "Elicitation must wait while PermissionGrant is unresolved"
        );
        round1_order.push("PermissionGrant");

        step1_auths
            .pop()
            .unwrap()
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new("allow"),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .unwrap();
        cx.run_until_parked();

        let step2_events = drain_ready_events(&mut events);
        let mut step2_auths = Vec::new();
        let mut step2_elicits = Vec::new();
        for ev in step2_events {
            match ev {
                ThreadEvent::ToolCallAuthorization(a) => step2_auths.push(a),
                ThreadEvent::Elicitation(e) => step2_elicits.push(e),
                _ => {}
            }
        }
        max_concurrent_modals = max_concurrent_modals.max(step2_auths.len() + step2_elicits.len());
        assert_eq!(step2_auths.len(), 0);
        assert_eq!(
            step2_elicits.len(),
            1,
            "Elicitation must activate immediately after PermissionGrant resolves"
        );
        round1_order.push("Elicitation");

        let mut content_map = agent_client_protocol::schema::IndexMap::new();
        content_map.insert(
            "choice".to_string(),
            acp_v2::ElicitationContentValue::String("Option A".to_string()),
        );
        step2_elicits
            .pop()
            .unwrap()
            .response
            .send(acp_v2::CreateElicitationResponse::new(
                acp_v2::ElicitationAction::Accept(
                    acp_v2::ElicitationAcceptAction::new().content(content_map),
                ),
            ))
            .unwrap();
        cx.run_until_parked();

        // Round 2: Elicitation first, PermissionGrant second.
        fake.send_last_event(
            &model,
            make_tool_use(
                "ask_2",
                crate::AskUserTool::NAME,
                json!({
                    "question": "Pick option C or D",
                    "options": ["Option C", "Option D"]
                }),
            ),
        );
        fake.send_last_event(
            &model,
            make_tool_use("perm_2", ToolRequiringPermission::NAME, json!({})),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        let mut round2_order: Vec<&'static str> = Vec::new();
        let step3_events = drain_ready_events(&mut events);
        let mut step3_auths = Vec::new();
        let mut step3_elicits = Vec::new();
        for ev in step3_events {
            match ev {
                ThreadEvent::ToolCallAuthorization(a) => step3_auths.push(a),
                ThreadEvent::Elicitation(e) => step3_elicits.push(e),
                _ => {}
            }
        }
        max_concurrent_modals = max_concurrent_modals.max(step3_auths.len() + step3_elicits.len());
        assert_eq!(
            step3_elicits.len(),
            1,
            "Elicitation must arrive first in round 2"
        );
        assert_eq!(
            step3_auths.len(),
            0,
            "PermissionGrant must wait behind active Elicitation"
        );
        round2_order.push("Elicitation");

        let mut content_map_2 = agent_client_protocol::schema::IndexMap::new();
        content_map_2.insert(
            "choice".to_string(),
            acp_v2::ElicitationContentValue::String("Option C".to_string()),
        );
        step3_elicits
            .pop()
            .unwrap()
            .response
            .send(acp_v2::CreateElicitationResponse::new(
                acp_v2::ElicitationAction::Accept(
                    acp_v2::ElicitationAcceptAction::new().content(content_map_2),
                ),
            ))
            .unwrap();
        cx.run_until_parked();

        let step4_events = drain_ready_events(&mut events);
        let mut step4_auths = Vec::new();
        let mut step4_elicits = Vec::new();
        for ev in step4_events {
            match ev {
                ThreadEvent::ToolCallAuthorization(a) => step4_auths.push(a),
                ThreadEvent::Elicitation(e) => step4_elicits.push(e),
                _ => {}
            }
        }
        max_concurrent_modals = max_concurrent_modals.max(step4_auths.len() + step4_elicits.len());
        assert_eq!(step4_elicits.len(), 0);
        assert_eq!(
            step4_auths.len(),
            1,
            "PermissionGrant must activate in FIFO order after Elicitation resolves"
        );
        round2_order.push("PermissionGrant");

        step4_auths
            .pop()
            .unwrap()
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new("allow"),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .unwrap();
        cx.run_until_parked();

        fake.send_last_text(&model, "Completed mixed rounds.");
        fake.send_last_event(
            &model,
            LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        eprintln!(
            "[ELICITATION_METRIC] fixture=ho_1 max_concurrent_modals={max_concurrent_modals} round1_order={round1_order:?} round2_order={round2_order:?}"
        );

        assert_eq!(max_concurrent_modals, 1);
        assert_eq!(round1_order, vec!["PermissionGrant", "Elicitation"]);
        assert_eq!(round2_order, vec!["Elicitation", "PermissionGrant"]);
    }

    #[gpui::test]
    async fn ho_2_parallel_readonly_non_eliciting_batch_concurrency_parity(
        cx: &mut TestAppContext,
    ) {
        let ThreadTest {
            model,
            fake,
            thread,
            fs,
            ..
        } = setup(cx, TestModel::Fake).await;
        always_allow_tools(cx);

        fs.insert_tree(
            path!("/test"),
            json!({ "doc.txt": "parallel read payload\n" }),
        )
        .await;
        fs.insert_file(
            paths::settings_file(),
            json!({
                "agent": {
                    "profiles": {
                        "elicitation-ho2": {
                            "name": "Elicitation HO2",
                            "tools": {
                                ConcurrentReadProbeTool::NAME: true,
                                crate::ReadFileTool::NAME: true,
                            }
                        }
                    },
                    "tool_permissions": { "default": "allow" }
                }
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        cx.run_until_parked();

        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let (mut release_tx, release_rx) = watch::channel(false);

        let env: Rc<dyn crate::ThreadEnvironment> = Rc::new(FakeThreadEnvironment::default());
        let _events = thread
            .update(cx, |thread, cx| {
                thread.set_profile(AgentProfileId("elicitation-ho2".into()), cx);
                thread.add_default_tools(env, cx);
                thread.add_tool(ConcurrentReadProbeTool {
                    in_flight: in_flight.clone(),
                    max_in_flight: max_in_flight.clone(),
                    release_rx,
                });
                thread.send(
                    ClientUserMessageId::new(),
                    ["Read everything in parallel"],
                    cx,
                )
            })
            .unwrap();
        cx.run_until_parked();

        for slot in ["p1", "p2", "p3"] {
            fake.send_last_event(
                &model,
                make_tool_use(slot, ConcurrentReadProbeTool::NAME, json!({ "slot": slot })),
            );
        }
        fake.send_last_event(
            &model,
            make_tool_use(
                "rf1",
                crate::ReadFileTool::NAME,
                json!({ "path": "test/doc.txt" }),
            ),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        let observed_simultaneous_in_flight = max_in_flight.load(Ordering::SeqCst);
        let req_mid_batch = thread
            .update(cx, |thread, cx| {
                thread.build_completion_request(CompletionIntent::ToolResults, cx)
            })
            .unwrap();
        let read_file_completed_mid_batch = req_mid_batch.messages.iter().any(|msg| {
            msg.content.iter().any(|c| {
                matches!(
                    c,
                    MessageContent::ToolResult(r)
                        if r.tool_use_id == LanguageModelToolUseId::from("rf1") && !r.is_error
                )
            })
        });

        release_tx.send(true).unwrap();
        cx.run_until_parked();

        fake.send_last_text(&model, "All reads completed.");
        fake.send_last_event(
            &model,
            LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        eprintln!(
            "[ELICITATION_METRIC] fixture=ho_2 observed_simultaneous_in_flight={observed_simultaneous_in_flight} read_file_completed_mid_batch={read_file_completed_mid_batch}"
        );

        assert_eq!(
            observed_simultaneous_in_flight, 3,
            "all 3 read-only probes must execute concurrently without serialization"
        );
        assert!(
            read_file_completed_mid_batch,
            "sibling read_file must complete immediately while peer read probes are parked"
        );
    }

    #[gpui::test]
    async fn ho_3_panicked_or_closed_channel_elicitation_releases_barrier(cx: &mut TestAppContext) {
        // Leg A: panic unwind while holding an active Exclusive guard must not
        // poison or wedge the barrier.
        let barrier = crate::kask_thread_state::ElicitationHoldBarrier::new();
        let unwind_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _active_ticket = barrier.enqueue_prompt(
                crate::kask_thread_state::ElicitationPromptMode::Exclusive,
                None,
            );
            panic!("simulated panic while holding elicitation guard");
        }));
        assert!(unwind_result.is_err());

        let post_panic_ticket = barrier.enqueue_prompt(
            crate::kask_thread_state::ElicitationPromptMode::Exclusive,
            None,
        );
        let recovered_immediately = matches!(
            post_panic_ticket,
            crate::kask_thread_state::ElicitationTicket::Active(_)
        );
        drop(post_panic_ticket);
        barrier.wait_while_held().await;

        // Leg B: closed authorization channel (dropping `response_tx` without
        // sending) releases the active guard, promotes the next queued FIFO
        // prompt while continuing to hold mutating `edit_file`, and then
        // unblocks `edit_file` once the survivor prompt resolves.
        let host = install_shared_goal_host();

        let ThreadTest {
            model,
            fake,
            thread,
            fs,
            ..
        } = setup(cx, TestModel::Fake).await;
        always_allow_tools(cx);

        fs.insert_tree(path!("/test"), json!({ "ho3.txt": "before-close\n" }))
            .await;
        fs.insert_file(
            paths::settings_file(),
            json!({
                "agent": {
                    "profiles": {
                        "elicitation-ho3": {
                            "name": "Elicitation HO3",
                            "tools": {
                                GoalCloseTool::NAME: true,
                                crate::EditFileTool::NAME: true,
                            }
                        }
                    },
                    "tool_permissions": { "default": "allow" }
                }
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        cx.run_until_parked();

        let env: Rc<dyn crate::ThreadEnvironment> = Rc::new(FakeThreadEnvironment::default());
        let mut events = thread
            .update(cx, |thread, cx| {
                thread.set_profile(AgentProfileId("elicitation-ho3".into()), cx);
                thread.add_default_tools(env, cx);
                thread.send(ClientUserMessageId::new(), ["Close goals and edit"], cx)
            })
            .unwrap();
        cx.run_until_parked();

        fake.send_last_event(
            &model,
            make_tool_use(
                "g_drop",
                GoalCloseTool::NAME,
                json!({ "goal_id": "goal-ho3-dropped" }),
            ),
        );
        fake.send_last_event(
            &model,
            make_tool_use(
                "g_survive",
                GoalCloseTool::NAME,
                json!({ "goal_id": "goal-ho3-survivor" }),
            ),
        );
        fake.send_last_event(
            &model,
            make_tool_use(
                "e_after",
                crate::EditFileTool::NAME,
                json!({
                    "path": "test/ho3.txt",
                    "edits": [{ "old_text": "before-close", "new_text": "after-close" }]
                }),
            ),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        let mut first_prompts = Vec::new();
        for ev in drain_ready_events(&mut events) {
            if let ThreadEvent::ToolCallAuthorization(a) = ev {
                first_prompts.push(a);
            }
        }
        assert_eq!(
            first_prompts.len(),
            1,
            "only first goal prompt should be active"
        );

        // Close the first prompt's oneshot channel without answering!
        drop(first_prompts.pop().unwrap().response);
        cx.run_until_parked();

        // Second goal prompt must promote in FIFO order while edit_file is STILL held!
        let mut second_prompts = Vec::new();
        for ev in drain_ready_events(&mut events) {
            if let ThreadEvent::ToolCallAuthorization(a) = ev {
                second_prompts.push(a);
            }
        }
        assert_eq!(
            second_prompts.len(),
            1,
            "survivor goal prompt must promote after first prompt channel closes"
        );
        let disk_during_survivor_hold = fs
            .load(path!("/test/ho3.txt").as_ref())
            .await
            .expect("ho3.txt exists");
        let mutated_between_prompts = disk_during_survivor_hold != "before-close\n";

        second_prompts
            .pop()
            .unwrap()
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new("accomplished_achieved"),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .unwrap();
        cx.run_until_parked();

        let disk_after_survivor = fs
            .load(path!("/test/ho3.txt").as_ref())
            .await
            .expect("ho3.txt exists");

        fake.send_last_text(&model, "Recovered cleanly.");
        fake.send_last_event(
            &model,
            LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
        );
        fake.end_last(&model);
        cx.run_until_parked();

        eprintln!(
            "[ELICITATION_METRIC] fixture=ho_3 recovered_after_panic={recovered_immediately} mutated_between_prompts={mutated_between_prompts} disk_after_survivor={:?}",
            disk_after_survivor.trim()
        );

        assert!(
            recovered_immediately,
            "barrier must recover immediately after panic unwind"
        );
        assert!(
            !mutated_between_prompts,
            "mutating sibling must remain held across back-to-back queued prompt handoff"
        );
        assert_eq!(disk_after_survivor, "after-close\n");
        assert_eq!(
            host.recorded_goal_ids_with_prefix("goal-ho3-"),
            vec!["goal-ho3-survivor".to_string()]
        );
    }
}

async fn setup_lsp_tool_project(
    cx: &mut TestAppContext,
    source: &str,
    capabilities: Option<lsp::ServerCapabilities>,
) -> (
    Entity<Project>,
    Option<lsp::FakeLanguageServer>,
    Option<project::lsp_store::OpenLspBufferHandle>,
) {
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"src": {"main.rs": source}}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    project.read_with(cx, |project, _| {
        project.languages().add(language::rust_lang())
    });

    let (fake_server, lsp_handle) = if let Some(capabilities) = capabilities {
        let mut fake_servers = project.read_with(cx, |project, _| {
            project.languages().register_fake_lsp(
                "Rust",
                language::FakeLspAdapter {
                    capabilities,
                    ..Default::default()
                },
            )
        });
        let project_path = project
            .read_with(cx, |project, cx| {
                project.find_project_path("src/main.rs", cx)
            })
            .expect("src/main.rs should be in the project");
        let (_buffer, lsp_handle) = project
            .update(cx, |project, cx| {
                project.open_buffer_with_lsp(project_path, cx)
            })
            .await
            .expect("buffer should open");
        let fake_server = fake_servers.next().await.expect("fake server should start");
        cx.run_until_parked();
        (Some(fake_server), Some(lsp_handle))
    } else {
        (None, None)
    };

    (project, fake_server, lsp_handle)
}

fn find_references_input(symbol_name: &str, line: u32) -> crate::FindReferencesToolInput {
    crate::FindReferencesToolInput {
        symbol: Some(crate::SymbolLocator {
            file_path: "src/main.rs".to_string(),
            line,
            symbol_name: symbol_name.to_string(),
        }),
        symbol_name: None,
        file_path: None,
        direction: crate::ReferencesDirection::References,
    }
}

fn go_to_definition_input(symbol_name: &str, line: u32) -> crate::GoToDefinitionToolInput {
    crate::GoToDefinitionToolInput {
        symbol: Some(crate::SymbolLocator {
            file_path: "src/main.rs".to_string(),
            line,
            symbol_name: symbol_name.to_string(),
        }),
        symbol_name: None,
        file_path: None,
    }
}

#[gpui::test]
async fn test_find_references_true_empty_stays_clean(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, fake_server, _lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() {}\n",
        Some(lsp::ServerCapabilities {
            references_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        }),
    )
    .await;
    let fake_server = fake_server.unwrap();
    fake_server.set_request_handler::<lsp::request::References, _, _>(|_, _| async move {
        Ok(Some(Vec::new()))
    });

    let tool = Arc::new(crate::FindReferencesTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(find_references_input("main", 1)),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert_eq!(result, "No references found for 'main'.");
}

#[gpui::test]
async fn test_find_references_registers_buffer_opened_by_tool(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, fake_server, lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() {}\n",
        Some(lsp::ServerCapabilities {
            references_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        }),
    )
    .await;
    let fake_server = fake_server.unwrap();
    fake_server.set_request_handler::<lsp::request::References, _, _>(|_, _| async move {
        Ok(Some(Vec::new()))
    });

    // Release the test fixture's registration so the tool must establish its
    // own buffer-to-language-server attachment before requesting references.
    drop(lsp_handle);
    cx.run_until_parked();

    let tool = Arc::new(crate::FindReferencesTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(find_references_input("main", 1)),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert_eq!(result, "No references found for 'main'.");
}

#[gpui::test]
async fn test_find_references_unavailable_server_is_not_empty(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, _fake_server, _lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() {}\n",
        Some(lsp::ServerCapabilities::default()),
    )
    .await;

    let tool = Arc::new(crate::FindReferencesTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(find_references_input("main", 1)),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert!(
        result.contains("No language server"),
        "expected an unavailable-server message, got: {result}"
    );
    assert_ne!(result, "No references found for 'main'.");
}

#[gpui::test]
async fn test_go_to_definition_registers_buffer_opened_by_tool(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, fake_server, lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() {}\n",
        Some(lsp::ServerCapabilities {
            definition_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        }),
    )
    .await;
    let fake_server = fake_server.unwrap();
    fake_server
        .set_request_handler::<lsp::request::GotoDefinition, _, _>(|_, _| async move { Ok(None) });

    drop(lsp_handle);
    cx.run_until_parked();

    let tool = Arc::new(crate::GoToDefinitionTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(go_to_definition_input("main", 1)),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert_eq!(result, "No definition found for 'main'.");
}

#[gpui::test]
async fn test_go_to_definition_true_empty_stays_clean(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, fake_server, _lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() {}\n",
        Some(lsp::ServerCapabilities {
            definition_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        }),
    )
    .await;
    let fake_server = fake_server.unwrap();
    fake_server
        .set_request_handler::<lsp::request::GotoDefinition, _, _>(|_, _| async move { Ok(None) });

    let tool = Arc::new(crate::GoToDefinitionTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(go_to_definition_input("main", 1)),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert_eq!(result, "No definition found for 'main'.");
}

#[gpui::test]
async fn test_go_to_definition_unavailable_server_is_not_empty(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, _fake_server, _lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() {}\n",
        Some(lsp::ServerCapabilities::default()),
    )
    .await;

    let tool = Arc::new(crate::GoToDefinitionTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(go_to_definition_input("main", 1)),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert!(
        result.contains("No language server"),
        "expected an unavailable-server message, got: {result}"
    );
    assert_ne!(result, "No definition found for 'main'.");
}

fn workspace_symbol(
    name: &str,
    uri: lsp::Uri,
    line: u32,
    character: u32,
) -> lsp::SymbolInformation {
    #[allow(deprecated)]
    lsp::SymbolInformation {
        name: name.to_string(),
        kind: lsp::SymbolKind::FUNCTION,
        tags: None,
        deprecated: None,
        location: lsp::Location {
            uri,
            range: lsp::Range::new(
                lsp::Position::new(line, character),
                lsp::Position::new(line, character + 4),
            ),
        },
        container_name: None,
    }
}

#[gpui::test]
async fn test_find_references_name_only_resolves_symbol(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, fake_server, _lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() { helper(); }\nfn helper() {}\n",
        Some(lsp::ServerCapabilities {
            references_provider: Some(lsp::OneOf::Left(true)),
            workspace_symbol_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        }),
    )
    .await;
    let fake_server = fake_server.unwrap();
    let uri = lsp::Uri::from_file_path(path!("/test/src/main.rs")).unwrap();
    fake_server.set_request_handler::<lsp::request::WorkspaceSymbolRequest, _, _>({
        let uri = uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move {
                Ok(Some(lsp::WorkspaceSymbolResponse::Flat(vec![
                    workspace_symbol("helper", uri, 1, 4),
                ])))
            }
        }
    });
    fake_server.set_request_handler::<lsp::request::References, _, _>(move |_, _| {
        let uri = uri.clone();
        async move {
            Ok(Some(vec![lsp::Location {
                uri,
                range: lsp::Range::new(lsp::Position::new(0, 12), lsp::Position::new(0, 18)),
            }]))
        }
    });

    let tool = Arc::new(crate::FindReferencesTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(crate::FindReferencesToolInput {
                    symbol: None,
                    symbol_name: Some("helper".to_string()),
                    file_path: None,
                    direction: crate::ReferencesDirection::References,
                }),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert!(
        result.contains("Found 1 references to `helper`"),
        "expected name-only resolution to reach references, got: {result}"
    );
}

#[gpui::test]
async fn test_find_references_name_only_ambiguous_returns_candidates(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, fake_server, _lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() {}\nfn helper() {}\nfn helper() {}\n",
        Some(lsp::ServerCapabilities {
            references_provider: Some(lsp::OneOf::Left(true)),
            workspace_symbol_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        }),
    )
    .await;
    let fake_server = fake_server.unwrap();
    let uri = lsp::Uri::from_file_path(path!("/test/src/main.rs")).unwrap();
    fake_server.set_request_handler::<lsp::request::WorkspaceSymbolRequest, _, _>({
        let uri = uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move {
                Ok(Some(lsp::WorkspaceSymbolResponse::Flat(vec![
                    workspace_symbol("helper", uri.clone(), 1, 4),
                    workspace_symbol("helper", uri, 2, 4),
                ])))
            }
        }
    });
    fake_server.set_request_handler::<lsp::request::References, _, _>(|_, _| async move {
        panic!("references must not be requested for an ambiguous name")
    });

    let tool = Arc::new(crate::FindReferencesTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(crate::FindReferencesToolInput {
                    symbol: None,
                    symbol_name: Some("helper".to_string()),
                    file_path: None,
                    direction: crate::ReferencesDirection::References,
                }),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert!(
        result.contains("Multiple symbols match 'helper'"),
        "expected a candidate list, got: {result}"
    );
    assert!(result.contains("src/main.rs:2"));
    assert!(result.contains("src/main.rs:3"));
}

#[gpui::test]
async fn test_find_references_name_only_stale_range_is_rejected(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, fake_server, _lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() {}\n",
        Some(lsp::ServerCapabilities {
            references_provider: Some(lsp::OneOf::Left(true)),
            workspace_symbol_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        }),
    )
    .await;
    let fake_server = fake_server.unwrap();
    let uri = lsp::Uri::from_file_path(path!("/test/src/main.rs")).unwrap();
    fake_server.set_request_handler::<lsp::request::WorkspaceSymbolRequest, _, _>({
        let uri = uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move {
                Ok(Some(lsp::WorkspaceSymbolResponse::Flat(vec![
                    workspace_symbol("ghost", uri, 9, 0),
                ])))
            }
        }
    });

    let tool = Arc::new(crate::FindReferencesTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(crate::FindReferencesToolInput {
                    symbol: None,
                    symbol_name: Some("ghost".to_string()),
                    file_path: None,
                    direction: crate::ReferencesDirection::References,
                }),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert!(
        result.contains("no longer at"),
        "expected stale-range rejection, got: {result}"
    );
}

#[gpui::test]
async fn test_find_references_incoming_calls_mode(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, fake_server, _lsp_handle) = setup_lsp_tool_project(
        cx,
        "fn main() { helper(); }\nfn helper() {}\n",
        Some(lsp::ServerCapabilities {
            call_hierarchy_provider: Some(lsp::CallHierarchyServerCapability::Simple(true)),
            workspace_symbol_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        }),
    )
    .await;
    let fake_server = fake_server.unwrap();
    let uri = lsp::Uri::from_file_path(path!("/test/src/main.rs")).unwrap();
    fake_server.set_request_handler::<lsp::request::WorkspaceSymbolRequest, _, _>({
        let uri = uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move {
                Ok(Some(lsp::WorkspaceSymbolResponse::Flat(vec![
                    workspace_symbol("main", uri, 0, 3),
                ])))
            }
        }
    });
    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>({
        let uri = uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move {
                Ok(Some(vec![lsp::CallHierarchyItem {
                    name: "main".to_string(),
                    kind: lsp::SymbolKind::FUNCTION,
                    tags: None,
                    detail: Some("fn main()".to_string()),
                    uri,
                    range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 10)),
                    selection_range: lsp::Range::new(
                        lsp::Position::new(0, 3),
                        lsp::Position::new(0, 7),
                    ),
                    data: None,
                }]))
            }
        }
    });
    fake_server.set_request_handler::<lsp::request::CallHierarchyIncomingCalls, _, _>({
        let uri = uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move {
                Ok(Some(vec![lsp::CallHierarchyIncomingCall {
                    from: lsp::CallHierarchyItem {
                        name: "caller".to_string(),
                        kind: lsp::SymbolKind::FUNCTION,
                        tags: None,
                        detail: Some("fn caller()".to_string()),
                        uri,
                        range: lsp::Range::new(lsp::Position::new(2, 0), lsp::Position::new(2, 10)),
                        selection_range: lsp::Range::new(
                            lsp::Position::new(2, 3),
                            lsp::Position::new(2, 9),
                        ),
                        data: None,
                    },
                    from_ranges: Vec::new(),
                }]))
            }
        }
    });

    let tool = Arc::new(crate::FindReferencesTool::new(project));
    let (event_stream, _rx) = ToolCallEventStream::test();
    let result = cx
        .update(|cx| {
            tool.run(
                ToolInput::resolved(crate::FindReferencesToolInput {
                    symbol: None,
                    symbol_name: Some("main".to_string()),
                    file_path: None,
                    direction: crate::ReferencesDirection::IncomingCalls,
                }),
                event_stream,
                cx,
            )
        })
        .await
        .unwrap();

    assert!(
        result.contains("Found 1 callers of `main`"),
        "expected incoming call-hierarchy results, got: {result}"
    );
    assert!(result.contains("caller"));
}

fn durable_spawn_input() -> SpawnAgentToolInput {
    SpawnAgentToolInput {
        label: "Synthetic worker".into(),
        message: "bounded work".into(),
        session_id: None,
        model: None,
        prompt_variant: crate::harness_profile::PromptVariant::Full,
        isolate_memory: true,
        report_contract: true,
        delegation_contract: Some(tool_delegation_contract()),
    }
}

#[gpui::test]
async fn durable_spawn_retry_is_idempotent_and_records_ledger(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("approved-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success {
        session_id,
        delegation,
        ..
    }) = first.await
    else {
        panic!("first durable spawn must succeed");
    };
    assert_eq!(session_id, acp_v2::SessionId::new("approved-subagent"));
    assert!(delegation.is_some());
    assert_eq!(environment.subagent_models().len(), 1);

    let (retry_stream, _retry_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let retry = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), retry_stream, cx)
    });
    cx.run_until_parked();
    let mut retry = Box::pin(retry);
    let retry = retry
        .as_mut()
        .now_or_never()
        .expect("idempotent retry must not wait for a new native approval");
    let Ok(SpawnAgentToolOutput::Success {
        session_id: retry_session_id,
        ..
    }) = retry
    else {
        panic!("idempotent retry must return the existing execution: {retry:?}");
    };
    assert_eq!(retry_session_id, session_id);
    assert_eq!(
        environment.subagent_models().len(),
        1,
        "retry must not create a second child"
    );

    let contract = tool_delegation_contract();
    let contract_digest = contract.digest().expect("contract digest");
    let parent_session = format!(
        "test-session:{}",
        hkask_types::WebID::for_agent_name("operator-thread")
    );
    let execution_key = crate::delegation_ledger::delegation_execution_key(
        &contract_digest,
        &parent_session,
        &contract.task.reference_id,
    )
    .expect("execution key");
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let replay = database
        .verify_delegation_ledger(execution_key)
        .await
        .expect("ledger replay");
    assert_eq!(
        replay.state,
        crate::delegation_ledger::DelegationExecutionState::CompletedWorkerReport
    );
    assert_eq!(
        replay.events.len(),
        4,
        "envelope, assignment, spawned, terminal"
    );
}

#[gpui::test]
async fn durable_spawn_rejection_releases_execution_claim(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("must-not-exist"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let result = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), stream, cx)
    });
    let envelope = receiver.expect_authorization().await;
    envelope
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("reject_envelope"),
            acp_v2::PermissionOptionKind::RejectOnce,
        ))
        .expect("rejection response");
    let Err(SpawnAgentToolOutput::Error { error, .. }) = result.await else {
        panic!("rejected durable spawn must fail");
    };
    assert!(error.contains("no child was created"), "{error}");
    assert!(environment.subagent_models().is_empty());

    let (retry_stream, mut retry_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let retry = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), retry_stream, cx)
    });
    cx.run_until_parked();
    let mut retry = Box::pin(retry);
    assert!(
        retry.as_mut().now_or_never().is_none(),
        "a released claim must require a fresh approval rather than report an existing execution"
    );
    let envelope = retry_receiver.expect_authorization().await;
    envelope
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("reject_envelope"),
            acp_v2::PermissionOptionKind::RejectOnce,
        ))
        .expect("retry rejection response");
    let Err(SpawnAgentToolOutput::Error { .. }) = retry.await else {
        panic!("retry rejection must fail");
    };
    assert!(environment.subagent_models().is_empty());
}

#[gpui::test]
async fn durable_spawn_concurrent_retry_creates_one_child(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("only-child"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (first_stream, mut first_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), first_stream, cx)
    });
    cx.run_until_parked();

    let (second_stream, _second_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let second = cx.update(|cx| {
        tool.clone().run(
            ToolInput::resolved(durable_spawn_input()),
            second_stream,
            cx,
        )
    });
    cx.run_until_parked();
    let mut second = Box::pin(second);
    let second = second
        .as_mut()
        .now_or_never()
        .expect("concurrent retry must not wait for a second approval");
    let Err(SpawnAgentToolOutput::Error { error, .. }) = second else {
        panic!("concurrent retry must not create a second child");
    };
    assert!(error.contains("already in progress"), "{error}");

    for kind in ["envelope", "assignment"] {
        let authorization = first_receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success { .. }) = first.await else {
        panic!("first durable spawn must succeed");
    };
    assert_eq!(environment.subagent_models().len(), 1);
}

fn execution_key_for_contract(contract: &hkask_kata_kanban::DelegationContract) -> String {
    let digest = contract.digest().expect("contract digest");
    let parent_session = format!(
        "test-session:{}",
        hkask_types::WebID::for_agent_name("operator-thread")
    );
    crate::delegation_ledger::delegation_execution_key(
        &digest,
        &parent_session,
        &contract.task.reference_id,
    )
    .expect("execution key")
}

async fn reset_execution_to_executing(
    cx: &mut TestAppContext,
    contract: &hkask_kata_kanban::DelegationContract,
) -> crate::delegation_ledger::DelegationExecution {
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let key = execution_key_for_contract(contract);
    let mut execution = database
        .delegation_execution(key.clone())
        .await
        .expect("load execution")
        .expect("execution exists");
    execution.state = crate::delegation_ledger::DelegationExecutionState::Executing;
    execution.terminal_receipt_json = None;
    database
        .update_delegation_execution(execution.clone())
        .await
        .expect("reset execution");
    let connection = database.connection().lock();
    let mut delete = connection
        .exec_bound::<String>(
            "DELETE FROM delegation_ledger WHERE ledger_key = ?1 AND kind = 'execution_terminated'",
        )
        .unwrap();
    delete(key).unwrap();
    execution
}

async fn clear_execution_and_ledger(
    cx: &mut TestAppContext,
    contract: &hkask_kata_kanban::DelegationContract,
) {
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let key = execution_key_for_contract(contract);
    database
        .delete_delegation_execution(key.clone())
        .await
        .expect("delete execution");
    let connection = database.connection().lock();
    let mut delete = connection
        .exec_bound::<String>("DELETE FROM delegation_ledger WHERE ledger_key = ?1")
        .unwrap();
    delete(key).unwrap();
}

fn expired_approval(
    contract: &hkask_kata_kanban::DelegationContract,
    kind: hkask_kata_kanban::ApprovalKind,
) -> (
    hkask_kata_kanban::DelegationApproval,
    hkask_kata_kanban::NativeApprovalBinding,
) {
    let interaction_id = format!("expired-{kind:?}");
    let now = chrono::Utc::now();
    let approval = hkask_kata_kanban::DelegationApproval::issue(
        contract,
        hkask_kata_kanban::NativeApprovalDecision {
            approval_id: format!("approval:{interaction_id}"),
            kind,
            decision: hkask_kata_kanban::ApprovalDecision::Approved,
            board_id: Some("board-1".into()),
            task_id: Some(contract.task.reference_id.clone()),
            checkpoint_id: None,
            request_id: None,
            approver_id: "operator".into(),
            approved_at: now - chrono::Duration::hours(2),
            expires_at: Some(now - chrono::Duration::hours(1)),
            supersedes_approval_id: None,
            receipt_id: format!("receipt:{interaction_id}"),
            interaction_id: interaction_id.clone(),
            session_id: "session-1".into(),
            notes: None,
        },
    )
    .expect("expired approval");
    let binding = hkask_kata_kanban::NativeApprovalBinding {
        approval_id: approval.approval_id.clone(),
        interaction_id,
        session_id: "session-1".into(),
    };
    (approval, binding)
}

#[gpui::test]
async fn durable_resume_after_restart_preserves_bindings(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("approved-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    let subagent_handle = environment.subagent_handle.clone().unwrap();
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success {
        session_id,
        delegation: Some(approved),
        ..
    }) = first.await
    else {
        panic!("first durable spawn must succeed");
    };
    let contract = tool_delegation_contract();
    let execution = reset_execution_to_executing(cx, &contract).await;

    let mut resume_input = durable_spawn_input();
    resume_input.session_id = Some(session_id.clone());
    resume_input.message = "a different model-supplied message".into();
    let (resume_stream, mut resume_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let resume = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(resume_input), resume_stream, cx)
    });
    cx.run_until_parked();
    while let Ok(event) = resume_receiver.try_recv() {
        assert!(
            !matches!(event, Ok(ThreadEvent::ToolCallAuthorization(_))),
            "resume under the original contract must not prompt again"
        );
    }
    let Ok(SpawnAgentToolOutput::Success {
        session_id: resumed_session,
        ..
    }) = resume.await
    else {
        panic!("resume must succeed");
    };
    assert_eq!(resumed_session, session_id);
    assert_eq!(environment.resumed_delegations(), vec![approved]);
    assert_eq!(environment.subagent_models().len(), 1);
    let messages = FakeThreadEnvironment::sent_messages(&subagent_handle);
    assert_eq!(messages.len(), 2);
    assert!(messages[1].contains("bounded work"), "{}", messages[1]);
    assert!(!messages[1].contains("a different model-supplied message"));

    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let replay = database
        .verify_delegation_ledger(execution.execution_key)
        .await
        .expect("ledger replay");
    assert_eq!(
        replay.state,
        crate::delegation_ledger::DelegationExecutionState::CompletedWorkerReport
    );
    assert!(
        replay
            .events
            .iter()
            .any(|event| event.kind == crate::delegation_ledger::DelegationEventKind::Resumed)
    );
}

#[gpui::test]
async fn durable_resume_imports_phase_2a_record_as_suspended(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("legacy-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success { session_id, .. }) = first.await else {
        panic!("first durable spawn must succeed");
    };
    let contract = tool_delegation_contract();
    clear_execution_and_ledger(cx, &contract).await;

    let mut resume_input = durable_spawn_input();
    resume_input.session_id = Some(session_id.clone());
    let (resume_stream, mut resume_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let resume = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(resume_input), resume_stream, cx)
    });
    cx.run_until_parked();
    while let Ok(event) = resume_receiver.try_recv() {
        assert!(
            !matches!(event, Ok(ThreadEvent::ToolCallAuthorization(_))),
            "legacy resume under the original contract must not prompt again"
        );
    }
    let Ok(SpawnAgentToolOutput::Success { .. }) = resume.await else {
        panic!("legacy resume must succeed");
    };
    assert_eq!(environment.resumed_delegations().len(), 1);

    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let key = execution_key_for_contract(&contract);
    let execution = database
        .delegation_execution(key.clone())
        .await
        .expect("load execution")
        .expect("legacy execution exists");
    assert_eq!(
        execution.child_thread_id.as_deref(),
        Some("legacy-subagent")
    );
    assert!(execution.approved_delegation_json.is_some());
    let replay = database
        .verify_delegation_ledger(key)
        .await
        .expect("ledger replay");
    assert!(
        replay.events.iter().any(
            |event| event.kind == crate::delegation_ledger::DelegationEventKind::LegacyImported
        )
    );
}

#[gpui::test]
async fn durable_resume_rejects_mismatched_legacy_binding(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("legacy-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success { session_id, .. }) = first.await else {
        panic!("first durable spawn must succeed");
    };
    let contract = tool_delegation_contract();
    clear_execution_and_ledger(cx, &contract).await;

    let mut mismatched = contract.clone();
    mismatched.task.requirement = "a different requirement".into();
    let mut resume_input = durable_spawn_input();
    resume_input.session_id = Some(session_id);
    resume_input.delegation_contract = Some(mismatched);
    let (resume_stream, _resume_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let resume = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(resume_input), resume_stream, cx)
    });
    cx.run_until_parked();
    let resume = resume
        .now_or_never()
        .expect("mismatch must fail before a prompt");
    let Err(SpawnAgentToolOutput::Error { error, .. }) = resume else {
        panic!("mismatched legacy binding must fail");
    };
    assert!(error.contains("does not match"), "{error}");
    assert!(environment.resumed_delegations().is_empty());
}

#[gpui::test]
async fn durable_resume_does_not_reprompt_for_expired_approvals(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("expired-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let mut contract = tool_delegation_contract();
    contract.resources.max_retries = 1;
    let mut first_input = durable_spawn_input();
    first_input.delegation_contract = Some(contract.clone());
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(first_input), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success { session_id, .. }) = first.await else {
        panic!("first durable spawn must succeed");
    };
    let execution = reset_execution_to_executing(cx, &contract).await;
    let (envelope, envelope_binding) =
        expired_approval(&contract, hkask_kata_kanban::ApprovalKind::Envelope);
    let (assignment, assignment_binding) =
        expired_approval(&contract, hkask_kata_kanban::ApprovalKind::Assignment);
    let expired = hkask_kata_kanban::ApprovedDelegation {
        contract: contract.clone(),
        approvals: vec![envelope, assignment],
        native_bindings: vec![envelope_binding, assignment_binding],
    };
    expired
        .validate()
        .expect("expired bundle is structurally valid");
    let mut execution = execution;
    execution.approved_delegation_json = Some(serde_json::to_string(&expired).unwrap());
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    database
        .update_delegation_execution(execution.clone())
        .await
        .expect("store expired bundle");

    let mut resume_input = durable_spawn_input();
    resume_input.session_id = Some(session_id.clone());
    resume_input.delegation_contract = Some(contract.clone());
    let (resume_stream, mut resume_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let resume = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(resume_input), resume_stream, cx)
    });
    cx.run_until_parked();
    while let Ok(event) = resume_receiver.try_recv() {
        assert!(
            !matches!(event, Ok(ThreadEvent::ToolCallAuthorization(_))),
            "an expired approval must not force a second native decision"
        );
    }
    let Ok(SpawnAgentToolOutput::Success { .. }) = resume.await else {
        panic!("resume under the original contract must succeed");
    };
    let replay = database
        .verify_delegation_ledger(execution.execution_key.clone())
        .await
        .expect("ledger replay");
    assert_eq!(
        replay
            .events
            .iter()
            .filter(|event| {
                event.kind == crate::delegation_ledger::DelegationEventKind::ApprovalRenewed
            })
            .count(),
        0
    );
}

#[gpui::test]
async fn durable_failed_retry_requires_native_approval(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("retry-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let mut contract = tool_delegation_contract();
    contract.resources.max_retries = 1;
    let mut first_input = durable_spawn_input();
    first_input.delegation_contract = Some(contract.clone());
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(first_input), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success { session_id, .. }) = first.await else {
        panic!("first durable spawn must succeed");
    };

    let execution = reset_execution_to_executing(cx, &contract).await;
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let failed_event = crate::delegation_ledger::DelegationLedgerEvent::new(
        format!("ledger:{}:test-failed", execution.contract_digest),
        chrono::Utc::now(),
        hkask_kata_kanban::DelegationActor {
            kind: hkask_kata_kanban::ActorKind::NativeHost,
            id: "delegation-test".into(),
        },
        crate::delegation_ledger::DelegationEventKind::ExecutionTerminated,
        serde_json::json!({
            "terminal_state": "failed",
            "contract_digest": execution.contract_digest,
            "execution_key": execution.execution_key,
        }),
        None,
        None,
        None,
    );
    database
        .append_delegation_event(failed_event)
        .await
        .expect("record failed terminal state");
    let mut failed = database
        .delegation_execution(execution.execution_key.clone())
        .await
        .expect("load execution")
        .expect("execution exists");
    failed.state = crate::delegation_ledger::DelegationExecutionState::Failed;
    database
        .update_delegation_execution(failed)
        .await
        .expect("mark execution failed");

    let mut retry_input = durable_spawn_input();
    retry_input.session_id = Some(session_id);
    retry_input.delegation_contract = Some(contract.clone());
    let (retry_stream, mut retry_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let retry = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(retry_input), retry_stream, cx)
    });
    let authorization = retry_receiver.expect_authorization().await;
    authorization
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("approve_resume"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ))
        .expect("failed-retry approval");
    let retry = retry.await;
    let Ok(SpawnAgentToolOutput::Success { .. }) = retry else {
        panic!("failed retry must succeed after fresh native approval: {retry:?}");
    };
    let replay = database
        .verify_delegation_ledger(execution.execution_key)
        .await
        .expect("ledger replay");
    assert!(
        replay.events.iter().any(
            |event| event.kind == crate::delegation_ledger::DelegationEventKind::ResumeApproved
        )
    );
}

#[gpui::test]
async fn durable_revocation_is_native_and_blocks_resume(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("revoked-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success {
        session_id,
        delegation: Some(approved),
        ..
    }) = first.await
    else {
        panic!("first durable spawn must succeed");
    };
    let contract = tool_delegation_contract();
    let execution = reset_execution_to_executing(cx, &contract).await;
    let target_approval_id = approved.approvals[0].approval_id.clone();
    let (revoke_stream, mut revoke_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let environment_for_revoke = environment.clone();
    let contract_for_revoke = contract.clone();
    let revoke = cx.spawn(async move |mut cx| {
        crate::tools::delegation_approval::revoke_delegation_approval(
            contract_for_revoke,
            execution.execution_key.clone(),
            target_approval_id,
            "operator requested revocation".into(),
            environment_for_revoke,
            revoke_stream,
            &mut cx,
        )
        .await
    });
    let authorization = revoke_receiver.expect_authorization().await;
    authorization
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("revoke_approval"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ))
        .expect("revocation response");
    let revocation = revoke.await.expect("revocation succeeds");
    revocation.verify(&contract).expect("revocation verifies");
    assert_eq!(environment.cancelled_subagents(), vec![session_id.clone()]);

    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let execution = database
        .delegation_execution(execution_key_for_contract(&contract))
        .await
        .expect("load execution")
        .expect("execution exists");
    assert_eq!(
        execution.state,
        crate::delegation_ledger::DelegationExecutionState::Revoked
    );

    let mut resume_input = durable_spawn_input();
    resume_input.session_id = Some(session_id);
    let (resume_stream, _resume_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let resume = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(resume_input), resume_stream, cx)
    });
    cx.run_until_parked();
    let resume = resume
        .now_or_never()
        .expect("revoked resume must fail without a prompt");
    let Err(SpawnAgentToolOutput::Error { error, .. }) = resume else {
        panic!("revoked resume must fail");
    };
    assert!(error.contains("revoked"), "{error}");
    assert!(environment.resumed_delegations().is_empty());
}

#[gpui::test]
async fn durable_successor_supersedes_predecessor(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("superseded-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success { .. }) = first.await else {
        panic!("first durable spawn must succeed");
    };
    let predecessor_contract = tool_delegation_contract();
    let mut successor = predecessor_contract.clone();
    successor.contract_id = "contract-successor-v2".into();
    successor.revision = 2;
    successor.predecessor_contract_id = Some(predecessor_contract.contract_id.clone());
    let mut successor_input = durable_spawn_input();
    successor_input.delegation_contract = Some(successor);
    let (successor_stream, mut successor_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let successor_run = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(successor_input), successor_stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = successor_receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("successor approval response");
    }
    let Ok(SpawnAgentToolOutput::Success { .. }) = successor_run.await else {
        panic!("successor spawn must succeed");
    };
    assert_eq!(
        environment.cancelled_subagents(),
        vec![acp_v2::SessionId::new("superseded-subagent")]
    );
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let predecessor = database
        .delegation_execution(execution_key_for_contract(&predecessor_contract))
        .await
        .expect("load predecessor")
        .expect("predecessor exists");
    assert_eq!(
        predecessor.state,
        crate::delegation_ledger::DelegationExecutionState::Superseded
    );
    let replay = database
        .verify_delegation_ledger(predecessor.execution_key)
        .await
        .expect("predecessor replay");
    assert_eq!(
        replay.state,
        crate::delegation_ledger::DelegationExecutionState::Superseded
    );
}

#[gpui::test]
async fn durable_successor_revision_gap_is_rejected(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("gap-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success { .. }) = first.await else {
        panic!("first durable spawn must succeed");
    };
    let mut successor = tool_delegation_contract();
    successor.contract_id = "contract-successor-v3".into();
    successor.revision = 3;
    successor.predecessor_contract_id = Some(tool_delegation_contract().contract_id);
    let mut successor_input = durable_spawn_input();
    successor_input.delegation_contract = Some(successor);
    let (successor_stream, _successor_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let successor_run = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(successor_input), successor_stream, cx)
    });
    cx.run_until_parked();
    let result = successor_run
        .now_or_never()
        .expect("revision gap must fail before a prompt");
    let Err(SpawnAgentToolOutput::Error { error, .. }) = result else {
        panic!("revision gap must fail");
    };
    assert!(error.contains("immediately follow"), "{error}");
    assert_eq!(environment.subagent_models().len(), 1);
}

fn durable_runtime_contract(
    allowed_dir: &Path,
    max_actions: u64,
    checkpoint: Option<hkask_kata_kanban::DelegationCheckpoint>,
) -> hkask_kata_kanban::DelegationContract {
    let mut contract = tool_delegation_contract();
    contract.authority.tools = vec![
        hkask_kata_kanban::DelegationToolIdentity::Builtin {
            name: "read_file".into(),
        },
        hkask_kata_kanban::DelegationToolIdentity::Builtin {
            name: "fetch".into(),
        },
    ];
    contract.authority.read_paths = vec![allowed_dir.to_string_lossy().to_string()];
    contract.authority.write_paths = Vec::new();
    contract.authority.network = hkask_kata_kanban::NetworkPolicy::Disabled;
    contract.authority.network_allowlist = Vec::new();
    contract.resources.max_actions = max_actions;
    contract.checkpoints = checkpoint.into_iter().collect();
    contract
}

fn before_read_checkpoint(
    timeout_seconds: Option<u64>,
    on_timeout: &str,
) -> hkask_kata_kanban::DelegationCheckpoint {
    serde_json::from_value(json!({
        "checkpoint_id": "cp-before-read",
        "description": "Approve the read before it runs",
        "consequential": true,
        "required_approver": "human",
        "evidence_required": [],
        "on_timeout": on_timeout,
        "trigger": {
            "kind": "before_tool",
            "tool": {"kind": "builtin", "name": "read_file"},
            "once": true
        },
        "timeout_seconds": timeout_seconds,
    }))
    .expect("checkpoint fixture")
}

async fn spawn_durable_with_contract(
    cx: &mut TestAppContext,
    tool: Arc<SpawnAgentTool>,
    contract: hkask_kata_kanban::DelegationContract,
) -> SpawnAgentToolOutput {
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let mut input = durable_spawn_input();
    input.delegation_contract = Some(contract);
    let result = cx.update(|cx| tool.run(ToolInput::resolved(input), stream, cx));
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    result.await.expect("durable spawn task")
}

async fn runtime_after_approved_spawn(
    cx: &mut TestAppContext,
    environment: &Rc<FakeThreadEnvironment>,
    contract: hkask_kata_kanban::DelegationContract,
) -> crate::delegation_boundary::DelegationRuntime {
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let output = spawn_durable_with_contract(cx, tool, contract.clone()).await;
    assert!(
        matches!(output, SpawnAgentToolOutput::Success { .. }),
        "durable spawn must succeed: {output:?}"
    );
    let execution = reset_execution_to_executing(cx, &contract).await;
    let approved = environment
        .approved_delegations()
        .first()
        .expect("approved delegation")
        .clone();
    crate::delegation_boundary::DelegationRuntime::new(execution, approved).expect("runtime")
}

#[gpui::test]
async fn durable_spawn_before_tool_checkpoint_approval_executes_and_records_receipt(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    let dir = tempfile::tempdir().unwrap();
    let allowed_dir = dir.path().join("allowed");
    std::fs::create_dir_all(&allowed_dir).unwrap();
    std::fs::write(allowed_dir.join("file.txt"), "ok").unwrap();
    let contract = durable_runtime_contract(
        &allowed_dir,
        10,
        Some(before_read_checkpoint(None, "suspend")),
    );
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("checkpoint-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    let runtime = runtime_after_approved_spawn(cx, &environment, contract.clone()).await;
    let roots = vec![crate::delegation_boundary::DelegationProjectRoot {
        name: "root".into(),
        path: dir.path().to_path_buf(),
    }];
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let authorize = cx.spawn({
        let stream = stream.clone();
        async move |mut cx| {
            crate::delegation_runtime::authorize_tool_action(
                WeakEntity::new_invalid(),
                runtime,
                "read_file".into(),
                "tool-checkpoint-1".into(),
                json!({"path": allowed_dir.join("file.txt").to_string_lossy()}),
                roots,
                stream,
                &mut cx,
            )
            .await
        }
    });

    let authorization = receiver.expect_authorization().await;
    assert_eq!(
        authorization.kind,
        acp_thread::AuthorizationKind::ActionChoice
    );
    assert_eq!(
        authorization.tool_call.title,
        MaybeUndefined::Value("Delegation checkpoint approval".to_string())
    );
    authorization
        .response
        .send(acp_thread::SelectedPermissionOutcome::new(
            acp_v2::PermissionOptionId::new("approve_checkpoint"),
            acp_v2::PermissionOptionKind::AllowOnce,
        ))
        .expect("checkpoint approval response");

    let permit = authorize
        .await
        .expect("checkpoint approval must permit the read");
    assert_eq!(permit.runtime.execution.checkpoint_receipts.len(), 1);
    assert_eq!(
        permit.runtime.execution.checkpoint_receipts[0].decision,
        "approved"
    );
    let mut async_cx = cx.to_async();
    crate::delegation_runtime::complete_tool_action(
        permit,
        "read_file",
        "tool-checkpoint-1",
        false,
        json!({"ok": true}),
        &mut async_cx,
    )
    .await
    .expect("complete action");

    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let replay = database
        .verify_delegation_ledger(execution_key_for_contract(&contract))
        .await
        .expect("ledger replay");
    for kind in [
        crate::delegation_ledger::DelegationEventKind::CheckpointRequested,
        crate::delegation_ledger::DelegationEventKind::CheckpointDecided,
        crate::delegation_ledger::DelegationEventKind::ActionDispatched,
        crate::delegation_ledger::DelegationEventKind::ActionCompleted,
    ] {
        assert!(
            replay.events.iter().any(|event| event.kind == kind),
            "ledger must record {kind:?}"
        );
    }
}

#[gpui::test]
async fn durable_spawn_before_tool_checkpoint_timeout_suspends_without_tool_execution(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    let dir = tempfile::tempdir().unwrap();
    let allowed_dir = dir.path().join("allowed");
    std::fs::create_dir_all(&allowed_dir).unwrap();
    std::fs::write(allowed_dir.join("file.txt"), "ok").unwrap();
    let contract = durable_runtime_contract(
        &allowed_dir,
        10,
        Some(before_read_checkpoint(Some(1), "suspend")),
    );
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("checkpoint-timeout-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    let runtime = runtime_after_approved_spawn(cx, &environment, contract.clone()).await;
    let roots = vec![crate::delegation_boundary::DelegationProjectRoot {
        name: "root".into(),
        path: dir.path().to_path_buf(),
    }];
    let (stream, _receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let authorize = cx.spawn(async move |mut cx| {
        crate::delegation_runtime::authorize_tool_action(
            WeakEntity::new_invalid(),
            runtime,
            "read_file".into(),
            "tool-checkpoint-timeout".into(),
            json!({"path": allowed_dir.join("file.txt").to_string_lossy()}),
            roots,
            stream,
            &mut cx,
        )
        .await
    });
    cx.run_until_parked();
    let error = match authorize.await {
        Ok(_) => panic!("a checkpoint timeout must not execute the tool"),
        Err(error) => error,
    };
    assert!(error.contains("timed out"), "{error}");

    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let key = execution_key_for_contract(&contract);
    let execution = database
        .delegation_execution(key.clone())
        .await
        .expect("load execution")
        .expect("execution exists");
    assert_eq!(
        execution.state,
        crate::delegation_ledger::DelegationExecutionState::Suspended
    );
    assert_eq!(execution.checkpoint_receipts.len(), 1);
    assert_eq!(execution.checkpoint_receipts[0].decision, "suspended");
    let replay = database
        .verify_delegation_ledger(key)
        .await
        .expect("ledger replay");
    assert_eq!(
        replay.state,
        crate::delegation_ledger::DelegationExecutionState::Suspended
    );
}

#[gpui::test]
async fn durable_runtime_denials_and_action_budget_are_enforced_and_recorded(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    let dir = tempfile::tempdir().unwrap();
    let allowed_dir = dir.path().join("allowed");
    let outside_dir = dir.path().join("outside");
    std::fs::create_dir_all(&allowed_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();
    std::fs::write(allowed_dir.join("file.txt"), "ok").unwrap();
    std::fs::write(outside_dir.join("secret.txt"), "no").unwrap();
    let contract = durable_runtime_contract(&allowed_dir, 1, None);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("budget-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    let runtime = runtime_after_approved_spawn(cx, &environment, contract.clone()).await;
    let roots = vec![crate::delegation_boundary::DelegationProjectRoot {
        name: "root".into(),
        path: dir.path().to_path_buf(),
    }];
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let mut async_cx = cx.to_async();

    let denied = crate::delegation_runtime::authorize_tool_action(
        WeakEntity::new_invalid(),
        runtime.clone(),
        "read_file".into(),
        "tool-denied".into(),
        json!({"path": outside_dir.join("secret.txt").to_string_lossy()}),
        roots.clone(),
        stream.clone(),
        &mut async_cx,
    )
    .await;
    assert!(denied.is_err(), "a path outside the read roots must fail");
    assert!(
        receiver.try_recv().is_err(),
        "a policy denial must not raise a native prompt"
    );

    let mut network_stream = stream.clone();
    network_stream.set_delegation_network_policy(runtime.policy.clone());
    let request = crate::sandboxing::SandboxRequest {
        network: crate::sandboxing::NetworkRequest::AnyHost,
        ..Default::default()
    };
    let network = cx.update(|cx| network_stream.authorize_sandbox(request, String::new(), cx));
    assert!(
        network
            .now_or_never()
            .expect("an arbitrary-host denial must be immediate")
            .is_err()
    );

    let permit = crate::delegation_runtime::authorize_tool_action(
        WeakEntity::new_invalid(),
        runtime,
        "read_file".into(),
        "tool-allowed-1".into(),
        json!({"path": allowed_dir.join("file.txt").to_string_lossy()}),
        roots.clone(),
        stream.clone(),
        &mut async_cx,
    )
    .await
    .expect("the first allowed action reserves the budget");
    assert_eq!(permit.runtime.execution.actions, 1);

    let exhausted = crate::delegation_runtime::authorize_tool_action(
        WeakEntity::new_invalid(),
        permit.runtime,
        "read_file".into(),
        "tool-allowed-2".into(),
        json!({"path": allowed_dir.join("file.txt").to_string_lossy()}),
        roots,
        stream,
        &mut async_cx,
    )
    .await;
    assert!(exhausted.is_err(), "the second action exceeds max_actions");

    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .expect("database");
    let key = execution_key_for_contract(&contract);
    let stored = database
        .delegation_execution(key.clone())
        .await
        .expect("load execution")
        .expect("execution exists");
    assert_eq!(
        stored.state,
        crate::delegation_ledger::DelegationExecutionState::BudgetExhausted
    );
    assert_eq!(stored.actions, 1);
    let replay = database
        .verify_delegation_ledger(key)
        .await
        .expect("ledger replay");
    assert_eq!(
        replay.state,
        crate::delegation_ledger::DelegationExecutionState::BudgetExhausted
    );
    assert!(
        replay
            .events
            .iter()
            .any(|event| event.kind == crate::delegation_ledger::DelegationEventKind::ToolDenied)
    );
    assert!(
        replay
            .events
            .iter()
            .any(|event| event.kind
                == crate::delegation_ledger::DelegationEventKind::BudgetExhausted)
    );
}

#[test]
fn durable_resume_authority_ceiling_is_enforced() {
    let contract = tool_delegation_contract();
    let empty = crate::DelegationAuthority::default();
    assert!(
        crate::ensure_delegation_within_parent_authority(&empty, &contract).is_err(),
        "a parent without the contract tool must block resume"
    );
    let parent =
        crate::DelegationAuthority::from_identities([crate::DelegatedToolIdentity::Builtin(
            "read_file".into(),
        )]);
    assert!(
        crate::ensure_delegation_within_parent_authority(&parent, &contract).is_ok(),
        "a parent holding the exact contract tool must allow resume"
    );
}

#[gpui::test]
async fn durable_resume_refuses_a_running_child(cx: &mut TestAppContext) {
    init_test(cx);
    let environment = Rc::new(
        FakeThreadEnvironment::default().with_subagent(FakeSubagentHandle {
            session_id: acp_v2::SessionId::new("running-subagent"),
            send_task: Task::ready("done".to_string()).shared(),
            sent_messages: Default::default(),
        }),
    );
    #[allow(clippy::arc_with_non_send_sync)]
    let tool = Arc::new(SpawnAgentTool::new_with_native_goal_host(
        environment.clone(),
        Arc::new(DelegationPromptHost),
    ));
    let (stream, mut receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let first = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(durable_spawn_input()), stream, cx)
    });
    for kind in ["envelope", "assignment"] {
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp_v2::PermissionOptionId::new(format!("approve_{kind}")),
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("approval response");
    }
    let Ok(SpawnAgentToolOutput::Success { session_id, .. }) = first.await else {
        panic!("first durable spawn must succeed");
    };
    let contract = tool_delegation_contract();
    let _ = reset_execution_to_executing(cx, &contract).await;
    environment.subagent_running.set(true);

    let mut resume_input = durable_spawn_input();
    resume_input.session_id = Some(session_id);
    let (resume_stream, _resume_receiver) =
        ToolCallEventStream::test_for_actor(hkask_types::WebID::for_agent_name("operator-thread"));
    let resume = cx.update(|cx| {
        tool.clone()
            .run(ToolInput::resolved(resume_input), resume_stream, cx)
    });
    cx.run_until_parked();
    let resume = resume
        .now_or_never()
        .expect("running-child resume must fail without a prompt");
    let Err(SpawnAgentToolOutput::Error { error, .. }) = resume else {
        panic!("running-child resume must fail");
    };
    assert!(error.contains("still running"), "{error}");
    assert!(environment.resumed_delegations().is_empty());
}
