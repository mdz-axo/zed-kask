use super::{
    breakpoint_store::BreakpointStore,
    dap_command::EvaluateCommand,
    locators,
    session::{self, Session, SessionEndReason, SessionStateEvent},
};

use crate::{
    InlayHint, InlayHintLabel, ProjectEnvironment, ResolveState,
    debugger::session::SessionQuirks,
    project_settings::{DapBinary, ProjectSettings},
    worktree_store::WorktreeStore,
};
use anyhow::{Context as _, Result, anyhow};
use async_trait::async_trait;
use collections::HashMap;
use dap::{
    DapRegistry, DebugRequest, EvaluateArgumentsContext, StackFrameId,
    adapters::{DapDelegate, DebugAdapterBinary, DebugAdapterName, DebugTaskDefinition},
    client::SessionId,
    inline_value::VariableLookupKind,
};
use fs::{Fs, RemoveOptions};
use futures::{
    StreamExt, TryStreamExt as _,
    channel::mpsc::{self, UnboundedSender},
    future::{Shared, join_all},
};
use gpui::{
    App, AppContext, AsyncApp, Context, Entity, EventEmitter, SharedString, Task, TaskExt,
    WeakEntity,
};
use http_client::HttpClient;
use language::{Buffer, LanguageToolchainStore};
use managed_resources::ManagedResourceStore;
use settings::InlayHintKind;

use rpc::{
    AnyProtoClient, TypedEnvelope,
    proto::{self},
};
use serde::{Deserialize, Serialize};
use settings::{Settings, SettingsLocation, WorktreeId};
use std::{
    borrow::Borrow,
    collections::BTreeMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{Arc, Once},
};
use task::{DebugScenario, SharedTaskContext, SpawnInTerminal, TaskTemplate};
use util::{ResultExt as _, rel_path::RelPath};
use worktree::Worktree;

#[derive(Debug)]
pub enum DapStoreEvent {
    DebugClientStarted(SessionId),
    DebugClientShutdown(SessionId),
    Notification(String),
}

enum DapStoreMode {
    Local(LocalDapStore),
}

pub struct LocalDapStore {
    fs: Arc<dyn Fs>,
    node_runtime: Entity<ManagedResourceStore>,
    http_client: Arc<dyn HttpClient>,
    environment: Entity<ProjectEnvironment>,
    toolchain_store: Arc<dyn LanguageToolchainStore>,
    is_headless: bool,
}

pub struct DapStore {
    mode: DapStoreMode,
    downstream_client: Option<(AnyProtoClient, u64)>,
    breakpoint_store: Entity<BreakpointStore>,
    worktree_store: Entity<WorktreeStore>,
    sessions: BTreeMap<SessionId, Entity<Session>>,
    next_session_id: u32,
    adapter_options: BTreeMap<DebugAdapterName, Arc<PersistedAdapterOptions>>,
}

impl EventEmitter<DapStoreEvent> for DapStore {}

#[derive(Clone, Serialize, Deserialize)]
pub struct PersistedExceptionBreakpoint {
    pub enabled: bool,
}

/// Represents best-effort serialization of adapter state during last session (e.g. watches)
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct PersistedAdapterOptions {
    /// Which exception breakpoints were enabled during the last session with this adapter?
    pub exception_breakpoints: BTreeMap<String, PersistedExceptionBreakpoint>,
}

#[derive(Clone, Debug)]
pub struct HeadlessCargoTest {
    pub package: Option<String>,
    pub test_name: String,
    pub extra_args: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct HeadlessLaunchRequest {
    pub adapter: String,
    pub label: Option<String>,
    pub program: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: HashMap<String, String>,
    pub cargo_test: Option<HeadlessCargoTest>,
}

impl DapStore {
    pub fn init_locators(cx: &mut App) {
        static ADD_LOCATORS: Once = Once::new();
        ADD_LOCATORS.call_once(|| {
            let registry = DapRegistry::global(cx);
            registry.add_locator(Arc::new(locators::cargo::CargoLocator {}));
            registry.add_locator(Arc::new(locators::go::GoLocator {}));
            registry.add_locator(Arc::new(locators::node::NodeLocator));
            registry.add_locator(Arc::new(locators::python::PythonLocator));
        });
    }

    pub fn init(client: &AnyProtoClient, cx: &mut App) {
        Self::init_locators(cx);
        client.add_entity_request_handler(Self::handle_run_debug_locator);
        client.add_entity_request_handler(Self::handle_get_debug_adapter_binary);
        client.add_entity_message_handler(Self::handle_log_to_debug_console);
    }

    #[expect(clippy::too_many_arguments)]
    pub fn new_local(
        http_client: Arc<dyn HttpClient>,
        node_runtime: Entity<ManagedResourceStore>,
        fs: Arc<dyn Fs>,
        environment: Entity<ProjectEnvironment>,
        toolchain_store: Arc<dyn LanguageToolchainStore>,
        worktree_store: Entity<WorktreeStore>,
        breakpoint_store: Entity<BreakpointStore>,
        is_headless: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mode = DapStoreMode::Local(LocalDapStore {
            fs: fs.clone(),
            environment,
            http_client,
            node_runtime,
            toolchain_store,
            is_headless,
        });

        Self::new(mode, breakpoint_store, worktree_store, fs, cx)
    }

    fn new(
        mode: DapStoreMode,
        breakpoint_store: Entity<BreakpointStore>,
        worktree_store: Entity<WorktreeStore>,
        fs: Arc<dyn Fs>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.background_spawn(async move {
            let dir = paths::debug_adapters_dir().join("js-debug-companion");

            let mut children = fs.read_dir(&dir).await?.try_collect::<Vec<_>>().await?;
            children.sort_by_key(|child| semver::Version::parse(child.file_name()?.to_str()?).ok());

            if let Some(child) = children.last()
                && let Some(name) = child.file_name()
                && let Some(name) = name.to_str()
                && semver::Version::parse(name).is_ok()
            {
                children.pop();
            }

            for child in children {
                fs.remove_dir(
                    &child,
                    RemoveOptions {
                        recursive: true,
                        ignore_if_not_exists: true,
                    },
                )
                .await
                .ok();
            }

            anyhow::Ok(())
        })
        .detach();

        Self {
            mode,
            next_session_id: 0,
            downstream_client: None,
            breakpoint_store,
            worktree_store,
            sessions: Default::default(),
            adapter_options: Default::default(),
        }
    }

    pub fn get_debug_adapter_binary(
        &mut self,
        definition: DebugTaskDefinition,
        _session_id: SessionId,
        worktree: &Entity<Worktree>,
        console: UnboundedSender<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<DebugAdapterBinary>> {
        match &self.mode {
            DapStoreMode::Local(_) => {
                let Some(adapter) = DapRegistry::global(cx).adapter(&definition.adapter) else {
                    return Task::ready(Err(anyhow!("Failed to find a debug adapter")));
                };

                let settings_location = SettingsLocation {
                    worktree_id: worktree.read(cx).id(),
                    path: RelPath::empty(),
                };
                let dap_settings = ProjectSettings::get(Some(settings_location), cx)
                    .dap
                    .get(&adapter.name());
                let user_installed_path = dap_settings.and_then(|s| match &s.binary {
                    DapBinary::Default => None,
                    DapBinary::Custom(binary) => {
                        let path = PathBuf::from(binary);
                        Some(worktree.read(cx).resolve_relative_path(path))
                    }
                });
                let user_args = dap_settings.and_then(|s| s.args.clone());
                let user_env = dap_settings.and_then(|s| s.env.clone());

                let delegate = self.delegate(worktree, console, cx);

                let worktree = worktree.clone();
                cx.spawn(async move |this, cx| {
                    let mut binary = adapter
                        .get_binary(
                            &delegate,
                            &definition,
                            user_installed_path,
                            user_args,
                            user_env,
                            cx,
                        )
                        .await?;

                    let env = this
                        .update(cx, |this, cx| {
                            this.as_local()
                                .unwrap()
                                .environment
                                .update(cx, |environment, cx| {
                                    environment.worktree_environment(worktree, cx)
                                })
                        })?
                        .await;

                    if let Some(mut env) = env {
                        env.extend(std::mem::take(&mut binary.envs));
                        binary.envs = env;
                    }

                    Ok(binary)
                })
            }
        }
    }

    pub fn debug_scenario_for_build_task(
        &self,
        build: TaskTemplate,
        adapter: DebugAdapterName,
        label: SharedString,
        cx: &mut App,
    ) -> Task<Option<DebugScenario>> {
        let locators = DapRegistry::global(cx).locators();

        cx.background_spawn(async move {
            for locator in locators.values() {
                if let Some(scenario) = locator.create_scenario(&build, &label, &adapter).await {
                    return Some(scenario);
                }
            }
            None
        })
    }

    pub fn run_debug_locator(
        &mut self,
        locator_name: &str,
        build_command: SpawnInTerminal,
        cx: &mut Context<Self>,
    ) -> Task<Result<DebugRequest>> {
        match &self.mode {
            DapStoreMode::Local(_) => {
                // Pre-resolve args with existing environment.
                let locators = DapRegistry::global(cx).locators();
                let locator = locators.get(locator_name);
                let executor = cx.background_executor().clone();

                if let Some(locator) = locator.cloned() {
                    cx.background_spawn(async move {
                        let result = locator
                            .run(build_command.clone(), executor)
                            .await
                            .log_with_level(log::Level::Error);
                        if let Some(result) = result {
                            return Ok(result);
                        }

                        anyhow::bail!(
                            "None of the locators for task `{}` completed successfully",
                            build_command.label
                        )
                    })
                } else {
                    Task::ready(Err(anyhow!(
                        "Couldn't find any locator for task `{}`. Specify the `attach` or `launch` arguments in your debug scenario definition",
                        build_command.label
                    )))
                }
            }
        }
    }

    fn as_local(&self) -> Option<&LocalDapStore> {
        let DapStoreMode::Local(local_dap_store) = &self.mode;
        Some(local_dap_store)
    }

    pub fn new_session(
        &mut self,
        label: Option<SharedString>,
        adapter: DebugAdapterName,
        task_context: SharedTaskContext,
        parent_session: Option<Entity<Session>>,
        quirks: SessionQuirks,
        cx: &mut Context<Self>,
    ) -> Entity<Session> {
        let session_id = SessionId(util::post_inc(&mut self.next_session_id));

        if let Some(session) = &parent_session {
            session.update(cx, |session, _| {
                session.add_child_session_id(session_id);
            });
        }

        let session = Session::new(
            self.breakpoint_store.clone(),
            session_id,
            parent_session,
            label,
            adapter,
            task_context,
            quirks,
            cx,
        );

        self.sessions.insert(session_id, session.clone());
        cx.notify();

        cx.subscribe(&session, {
            move |this: &mut DapStore, _, event: &SessionStateEvent, cx| match event {
                SessionStateEvent::Shutdown(reason) if this.sessions.contains_key(&session_id) => {
                    this.remove_session(session_id, *reason, cx)
                        .detach_and_log_err(cx);
                }
                SessionStateEvent::Running => {
                    cx.emit(DapStoreEvent::DebugClientStarted(session_id));
                }
                _ => {}
            }
        })
        .detach();

        session
    }

    pub fn boot_session(
        &self,
        session: Entity<Session>,
        definition: DebugTaskDefinition,
        worktree: Entity<Worktree>,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        let dap_store = cx.weak_entity();
        let console = session.update(cx, |session, cx| session.console_output(cx));
        let session_id = session.read(cx).session_id();

        cx.spawn({
            let session = session.clone();
            async move |this, cx| {
                let binary = this
                    .update(cx, |this, cx| {
                        this.get_debug_adapter_binary(
                            definition.clone(),
                            session_id,
                            &worktree,
                            console,
                            cx,
                        )
                    })?
                    .await?;
                session
                    .update(cx, |session, cx| {
                        session.boot(binary, worktree, dap_store, cx)
                    })
                    .await
            }
        })
    }

    pub fn session_by_id(
        &self,
        session_id: impl Borrow<SessionId>,
    ) -> Option<Entity<session::Session>> {
        let session_id = session_id.borrow();

        self.sessions.get(session_id).cloned()
    }
    pub fn sessions(&self) -> impl Iterator<Item = &Entity<Session>> {
        self.sessions.values()
    }

    pub fn breakpoint_store(&self) -> &Entity<BreakpointStore> {
        &self.breakpoint_store
    }

    pub fn worktree_store(&self) -> &Entity<WorktreeStore> {
        &self.worktree_store
    }

    fn delegate(
        &self,
        worktree: &Entity<Worktree>,
        console: UnboundedSender<String>,
        cx: &mut App,
    ) -> Arc<dyn DapDelegate> {
        let Some(local_store) = self.as_local() else {
            unimplemented!("Starting session on remote side");
        };

        Arc::new(DapAdapterDelegate::new(
            local_store.fs.clone(),
            worktree.read(cx).snapshot(),
            console,
            local_store.node_runtime.clone(),
            local_store.environment.entity_id(),
            local_store.http_client.clone(),
            local_store.toolchain_store.clone(),
            local_store
                .environment
                .update(cx, |env, cx| env.worktree_environment(worktree.clone(), cx)),
            local_store.is_headless,
        ))
    }

    pub fn resolve_inline_value_locations(
        &self,
        session: Entity<Session>,
        stack_frame_id: StackFrameId,
        buffer_handle: Entity<Buffer>,
        inline_value_locations: Vec<dap::inline_value::InlineValueLocation>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<InlayHint>>> {
        let snapshot = buffer_handle.read(cx).snapshot();
        let local_variables =
            session
                .read(cx)
                .variables_by_stack_frame_id(stack_frame_id, false, true);
        let global_variables =
            session
                .read(cx)
                .variables_by_stack_frame_id(stack_frame_id, true, false);

        fn format_value(mut value: String) -> String {
            const LIMIT: usize = 100;

            if let Some(index) = value.find("\n") {
                value.truncate(index);
                value.push_str("…");
            }

            if value.len() > LIMIT {
                let mut index = LIMIT;
                // If index isn't a char boundary truncate will cause a panic
                while !value.is_char_boundary(index) {
                    index -= 1;
                }
                value.truncate(index);
                value.push_str("…");
            }

            format!(": {}", value)
        }

        cx.spawn(async move |_, cx| {
            let mut inlay_hints = Vec::with_capacity(inline_value_locations.len());
            for inline_value_location in inline_value_locations.iter() {
                let point = snapshot.point_to_point_utf16(language::Point::new(
                    inline_value_location.row as u32,
                    inline_value_location.column as u32,
                ));
                let position = snapshot.anchor_after(point);

                match inline_value_location.lookup {
                    VariableLookupKind::Variable => {
                        let variable_search =
                            if inline_value_location.scope
                                == dap::inline_value::VariableScope::Local
                            {
                                local_variables.iter().chain(global_variables.iter()).find(
                                    |variable| variable.name == inline_value_location.variable_name,
                                )
                            } else {
                                global_variables.iter().find(|variable| {
                                    variable.name == inline_value_location.variable_name
                                })
                            };

                        let Some(variable) = variable_search else {
                            continue;
                        };

                        inlay_hints.push(InlayHint {
                            position,
                            label: InlayHintLabel::String(format_value(variable.value.clone())),
                            kind: Some(InlayHintKind::Type),
                            padding_left: false,
                            padding_right: false,
                            tooltip: None,
                            text_edits: None,
                            resolve_state: ResolveState::Resolved,
                        });
                    }
                    VariableLookupKind::Expression => {
                        let eval_task = session.read_with(cx, |session, _| {
                            session.state.request_dap(EvaluateCommand {
                                expression: inline_value_location.variable_name.clone(),
                                frame_id: Some(stack_frame_id),
                                source: None,
                                context: Some(EvaluateArgumentsContext::Variables),
                            })
                        });

                        if let Some(response) = eval_task.await.log_err() {
                            inlay_hints.push(InlayHint {
                                position,
                                label: InlayHintLabel::String(format_value(response.result)),
                                kind: Some(InlayHintKind::Type),
                                padding_left: false,
                                padding_right: false,
                                tooltip: None,
                                text_edits: None,
                                resolve_state: ResolveState::Resolved,
                            });
                        };
                    }
                };
            }

            Ok(inlay_hints)
        })
    }

    pub fn shutdown_sessions(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let mut tasks = vec![];
        for session_id in self.sessions.keys().cloned().collect::<Vec<_>>() {
            tasks.push(self.shutdown_session(session_id, cx));
        }

        cx.background_executor().spawn(async move {
            futures::future::join_all(tasks).await;
        })
    }

    pub fn shutdown_session(
        &mut self,
        session_id: SessionId,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.remove_session(session_id, SessionEndReason::StopRequested, cx)
    }

    pub fn shutdown_session_by_u32(
        &mut self,
        session_id: u32,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        self.shutdown_session(SessionId(session_id), cx)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn register_fake_adapter_for_test(cx: &mut App) -> &'static str {
        DapRegistry::global(cx).add_adapter(Arc::new(dap::FakeAdapter::new()));
        dap::FakeAdapter::ADAPTER_NAME
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn register_stalling_adapter_for_test(cx: &mut App) -> &'static str {
        struct StallingTestAdapter;

        #[async_trait(?Send)]
        impl dap::adapters::DebugAdapter for StallingTestAdapter {
            fn name(&self) -> DebugAdapterName {
                DebugAdapterName("StallingTestAdapter".into())
            }

            fn dap_schema(&self) -> serde_json::Value {
                serde_json::Value::Null
            }

            async fn request_kind(
                &self,
                _config: &serde_json::Value,
            ) -> Result<dap::StartDebuggingRequestArgumentsRequest> {
                Ok(dap::StartDebuggingRequestArgumentsRequest::Launch)
            }

            fn adapter_language_name(&self) -> Option<language::LanguageName> {
                None
            }

            async fn config_from_zed_format(
                &self,
                zed_scenario: task::ZedDebugConfig,
            ) -> Result<task::DebugScenario> {
                Ok(task::DebugScenario {
                    adapter: zed_scenario.adapter,
                    label: zed_scenario.label,
                    build: None,
                    config: serde_json::to_value(zed_scenario.request)?,
                    tcp_connection: None,
                })
            }

            async fn get_binary(
                &self,
                _: &Arc<dyn DapDelegate>,
                _: &DebugTaskDefinition,
                _: Option<PathBuf>,
                _: Option<Vec<String>>,
                _: Option<HashMap<String, String>>,
                _: &mut AsyncApp,
            ) -> Result<DebugAdapterBinary> {
                std::future::pending().await
            }
        }

        DapRegistry::global(cx).add_adapter(Arc::new(StallingTestAdapter));
        "StallingTestAdapter"
    }

    /// Headlessly launch a debug session without `debugger_ui` or `RunInTerminal`.
    /// Injects adapter-specific internal-console settings so stdio flows to DAP `OutputEvent`s.
    pub fn launch_headless(
        &mut self,
        request: HeadlessLaunchRequest,
        worktree: Entity<Worktree>,
        cx: &mut Context<Self>,
    ) -> Task<Result<u32>> {
        let adapter_name = DebugAdapterName(request.adapter.clone().into());
        let Some(adapter) = DapRegistry::global(cx).adapter(&adapter_name) else {
            return Task::ready(Err(anyhow!(
                "unknown debug adapter {:?} (built-ins: CodeLLDB, GDB, Debugpy, Delve, JavaScript)",
                request.adapter
            )));
        };
        let quirks = SessionQuirks {
            compact: adapter.compact_child_session(),
            prefer_thread_name: adapter.prefer_thread_name(),
            ..Default::default()
        };
        let worktree_root = worktree.read(cx).abs_path().to_path_buf();
        let cwd = request.cwd.clone().unwrap_or(worktree_root);
        let label: SharedString = request
            .label
            .clone()
            .unwrap_or_else(|| format!("agent:{}", request.adapter))
            .into();

        let session = self.new_session(
            Some(label.clone()),
            adapter_name.clone(),
            SharedTaskContext::default(),
            None,
            quirks,
            cx,
        );
        let session_id = session.read(cx).session_id();

        // Guard against leaking the eagerly inserted Session if the caller drops the launch Task
        // mid-boot (e.g. on user cancellation or launch timeout) or an early `?` exits before
        // returning `Ok(session_id)`.
        struct SessionCleanupGuard {
            dap_store: WeakEntity<DapStore>,
            session_id: SessionId,
            cx: AsyncApp,
            armed: bool,
        }

        impl SessionCleanupGuard {
            fn disarm(&mut self) {
                self.armed = false;
            }
        }

        impl Drop for SessionCleanupGuard {
            fn drop(&mut self) {
                if !self.armed {
                    return;
                }
                let dap_store = self.dap_store.clone();
                let session_id = self.session_id;
                self.cx
                    .spawn(async move |cx| {
                        if let Ok(shutdown_task) = dap_store.update(cx, |dap_store, cx| {
                            dap_store.shutdown_session(session_id, cx)
                        }) {
                            let _ = shutdown_task.await;
                        }
                    })
                    .detach();
            }
        }

        let mut cleanup = SessionCleanupGuard {
            dap_store: cx.weak_entity(),
            session_id,
            cx: cx.to_async(),
            armed: true,
        };

        cx.spawn(async move |this, cx| {
            let resolved_launch: Result<(String, Vec<String>, PathBuf, HashMap<String, String>)> =
                async {
                    if let Some(cargo_test) = request.cargo_test {
                        let mut cargo_args = vec!["test".to_string(), "--no-run".to_string()];
                        if let Some(pkg) = cargo_test.package {
                            cargo_args.push("-p".to_string());
                            cargo_args.push(pkg);
                        }
                        cargo_args.extend(cargo_test.extra_args);
                        if !cargo_test.test_name.is_empty() {
                            cargo_args.push("--".to_string());
                            cargo_args.push(cargo_test.test_name);
                        }
                        let build_cmd = SpawnInTerminal {
                            label: label.to_string(),
                            command: Some("cargo".to_string()),
                            args: cargo_args,
                            cwd: Some(cwd.clone()),
                            env: request.env.clone(),
                            ..Default::default()
                        };
                        let debug_req = this
                            .update(cx, |dap_store, cx| {
                                dap_store.run_debug_locator("rust-cargo-locator", build_cmd, cx)
                            })?
                            .await?;
                        match debug_req {
                            DebugRequest::Launch(launch) => Ok((
                                launch.program,
                                launch.args,
                                launch.cwd.unwrap_or(cwd),
                                launch.env.into_iter().collect(),
                            )),
                            DebugRequest::Attach(_) => {
                                anyhow::bail!("CargoLocator returned attach instead of launch")
                            }
                        }
                    } else {
                        let program = request.program.ok_or_else(|| {
                            anyhow!("launch requires either `cargo_test` or `program`")
                        })?;
                        Ok((program, request.args, cwd, request.env))
                    }
                }
                .await;

            let (program, args, resolved_cwd, env) = match resolved_launch {
                Ok(v) => v,
                Err(err) => {
                    cleanup.disarm();
                    if let Ok(shutdown_task) = this.update(cx, |dap_store, cx| {
                        dap_store.shutdown_session(session_id, cx)
                    }) {
                        let _ = shutdown_task.await;
                    }
                    return Err(err);
                }
            };

            let mut config = serde_json::json!({
                "request": "launch",
                "program": program,
                "args": args,
                "cwd": resolved_cwd.to_string_lossy().to_string(),
            });
            if !env.is_empty() {
                config["env"] = serde_json::to_value(&env)?;
            }
            // Route debuggee stdio to DAP OutputEvents instead of triggering UI-only RunInTerminal.
            match adapter_name.0.as_ref() {
                "CodeLLDB" => {
                    config["terminal"] = serde_json::Value::String("console".to_string());
                    config["sourceLanguages"] = serde_json::json!(["rust"]);
                    config["expressions"] = serde_json::Value::String("simple".to_string());
                }
                "Debugpy" | "JavaScript" | "Delve" => {
                    config["console"] = serde_json::Value::String("internalConsole".to_string());
                }
                _ => {}
            }

            let definition = DebugTaskDefinition {
                adapter: adapter_name,
                label,
                config,
                tcp_connection: None,
            };

            let boot_res = this
                .update(cx, |dap_store, cx| {
                    dap_store.boot_session(session.clone(), definition, worktree, cx)
                })?
                .await;
            if let Err(err) = boot_res {
                cleanup.disarm();
                if let Ok(shutdown_task) = this.update(cx, |dap_store, cx| {
                    dap_store.shutdown_session(session_id, cx)
                }) {
                    let _ = shutdown_task.await;
                }
                return Err(err);
            }

            cleanup.disarm();
            Ok(session_id.0)
        })
    }

    fn remove_session(
        &mut self,
        session_id: SessionId,
        reason: SessionEndReason,
        cx: &mut Context<Self>,
    ) -> Task<Result<()>> {
        let Some(session) = self.sessions.remove(&session_id) else {
            return Task::ready(Err(anyhow!("Could not find session: {:?}", session_id)));
        };

        let shutdown_children = session
            .read(cx)
            .child_session_ids()
            .iter()
            .map(|session_id| self.remove_session(*session_id, reason, cx))
            .collect::<Vec<_>>();

        let shutdown_parent_task = if let Some(parent_session) = session
            .read(cx)
            .parent_id(cx)
            .and_then(|session_id| self.session_by_id(session_id))
        {
            let shutdown_id = parent_session.update(cx, |parent_session, _| {
                parent_session.remove_child_session_id(session_id);

                let keep_parent = reason == SessionEndReason::AdapterTerminated
                    && parent_session.quirks().keep_session_on_last_child_exit;
                if parent_session.child_session_ids().is_empty() && !keep_parent {
                    Some(parent_session.session_id())
                } else {
                    None
                }
            });

            shutdown_id.map(|session_id| self.shutdown_session(session_id, cx))
        } else {
            None
        };

        let shutdown_task = session.update(cx, |this, cx| this.end_session(reason, cx));

        cx.emit(DapStoreEvent::DebugClientShutdown(session_id));

        cx.background_spawn(async move {
            if !shutdown_children.is_empty() {
                let _ = join_all(shutdown_children).await;
            }

            shutdown_task.await;

            if let Some(parent_task) = shutdown_parent_task {
                parent_task.await?;
            }

            Ok(())
        })
    }

    pub fn shared(
        &mut self,
        project_id: u64,
        downstream_client: AnyProtoClient,
        _: &mut Context<Self>,
    ) {
        self.downstream_client = Some((downstream_client, project_id));
    }

    pub fn unshared(&mut self, cx: &mut Context<Self>) {
        self.downstream_client.take();

        cx.notify();
    }

    async fn handle_run_debug_locator(
        this: Entity<Self>,
        envelope: TypedEnvelope<proto::RunDebugLocators>,
        mut cx: AsyncApp,
    ) -> Result<proto::DebugRequest> {
        let task = envelope
            .payload
            .build_command
            .context("missing definition")?;
        let build_task = SpawnInTerminal::from_proto(task);
        let locator = envelope.payload.locator;
        let request = this
            .update(&mut cx, |this, cx| {
                this.run_debug_locator(&locator, build_task, cx)
            })
            .await?;

        Ok(request.to_proto())
    }

    async fn handle_get_debug_adapter_binary(
        this: Entity<Self>,
        envelope: TypedEnvelope<proto::GetDebugAdapterBinary>,
        mut cx: AsyncApp,
    ) -> Result<proto::DebugAdapterBinary> {
        let definition = DebugTaskDefinition::from_proto(
            envelope.payload.definition.context("missing definition")?,
        )?;
        let (tx, mut rx) = mpsc::unbounded();
        let session_id = envelope.payload.session_id;
        cx.spawn({
            let this = this.clone();
            async move |cx| {
                while let Some(message) = rx.next().await {
                    this.read_with(cx, |this, _| {
                        if let Some((downstream, project_id)) = this.downstream_client.clone() {
                            downstream
                                .send(proto::LogToDebugConsole {
                                    project_id,
                                    session_id,
                                    message,
                                })
                                .ok();
                        }
                    });
                }
            }
        })
        .detach();

        let worktree = this
            .update(&mut cx, |this, cx| {
                this.worktree_store
                    .read(cx)
                    .worktree_for_id(WorktreeId::from_proto(envelope.payload.worktree_id), cx)
            })
            .context("Failed to find worktree with a given ID")?;
        let binary = this
            .update(&mut cx, |this, cx| {
                this.get_debug_adapter_binary(
                    definition,
                    SessionId::from_proto(session_id),
                    &worktree,
                    tx,
                    cx,
                )
            })
            .await?;
        Ok(binary.to_proto())
    }

    async fn handle_log_to_debug_console(
        this: Entity<Self>,
        envelope: TypedEnvelope<proto::LogToDebugConsole>,
        mut cx: AsyncApp,
    ) -> Result<()> {
        let session_id = SessionId::from_proto(envelope.payload.session_id);
        this.update(&mut cx, |this, cx| {
            let Some(session) = this.sessions.get(&session_id) else {
                return;
            };
            session.update(cx, |session, cx| {
                session
                    .console_output(cx)
                    .unbounded_send(envelope.payload.message)
                    .ok();
            })
        });
        Ok(())
    }

    pub fn sync_adapter_options(
        &mut self,
        session: &Entity<Session>,
        cx: &App,
    ) -> Arc<PersistedAdapterOptions> {
        let session = session.read(cx);
        let adapter = session.adapter();
        let exceptions = session.exception_breakpoints();
        let exception_breakpoints = exceptions
            .map(|(exception, enabled)| {
                (
                    exception.filter.clone(),
                    PersistedExceptionBreakpoint { enabled: *enabled },
                )
            })
            .collect();
        let options = Arc::new(PersistedAdapterOptions {
            exception_breakpoints,
        });
        self.adapter_options.insert(adapter, options.clone());
        options
    }

    pub fn set_adapter_options(
        &mut self,
        adapter: DebugAdapterName,
        options: PersistedAdapterOptions,
    ) {
        self.adapter_options.insert(adapter, Arc::new(options));
    }

    pub fn adapter_options(&self, name: &str) -> Option<Arc<PersistedAdapterOptions>> {
        self.adapter_options.get(name).cloned()
    }
}

#[derive(Clone)]
pub struct DapAdapterDelegate {
    fs: Arc<dyn Fs>,
    console: mpsc::UnboundedSender<String>,
    worktree: worktree::Snapshot,
    node_runtime: Entity<ManagedResourceStore>,
    resource_permission_source: gpui::EntityId,
    http_client: Arc<dyn HttpClient>,
    toolchain_store: Arc<dyn LanguageToolchainStore>,
    load_shell_env_task: Shared<Task<Option<HashMap<String, String>>>>,
    is_headless: bool,
}

impl DapAdapterDelegate {
    pub fn new(
        fs: Arc<dyn Fs>,
        worktree: worktree::Snapshot,
        status: mpsc::UnboundedSender<String>,
        node_runtime: Entity<ManagedResourceStore>,
        resource_permission_source: gpui::EntityId,
        http_client: Arc<dyn HttpClient>,
        toolchain_store: Arc<dyn LanguageToolchainStore>,
        load_shell_env_task: Shared<Task<Option<HashMap<String, String>>>>,
        is_headless: bool,
    ) -> Self {
        Self {
            fs,
            console: status,
            worktree,
            http_client,
            node_runtime,
            resource_permission_source,
            toolchain_store,
            load_shell_env_task,
            is_headless,
        }
    }
}

#[async_trait]
impl dap::adapters::DapDelegate for DapAdapterDelegate {
    fn worktree_id(&self) -> WorktreeId {
        self.worktree.id()
    }

    fn worktree_root_path(&self) -> &Path {
        self.worktree.abs_path()
    }
    fn http_client(&self) -> Arc<dyn HttpClient> {
        self.http_client.clone()
    }

    fn managed_resources(&self) -> Entity<ManagedResourceStore> {
        self.node_runtime.clone()
    }

    fn resource_permission_source(&self) -> Option<gpui::EntityId> {
        Some(self.resource_permission_source)
    }

    fn fs(&self) -> Arc<dyn Fs> {
        self.fs.clone()
    }

    fn output_to_console(&self, msg: String) {
        self.console.unbounded_send(msg).ok();
    }

    #[cfg(not(target_os = "windows"))]
    async fn which(&self, command: &OsStr) -> Option<PathBuf> {
        let worktree_abs_path = self.worktree.abs_path();
        let shell_path = self.shell_env().await.get("PATH").cloned();
        which::which_in(command, shell_path.as_ref(), worktree_abs_path).ok()
    }

    #[cfg(target_os = "windows")]
    async fn which(&self, command: &OsStr) -> Option<PathBuf> {
        // On Windows, `PATH` is handled differently from Unix. Windows generally expects users to modify the `PATH` themselves,
        // and every program loads it directly from the system at startup.
        // There's also no concept of a default shell on Windows, and you can't really retrieve one, so trying to get shell environment variables
        // from a specific directory doesn’t make sense on Windows.
        which::which(command).ok()
    }

    async fn shell_env(&self) -> HashMap<String, String> {
        let task = self.load_shell_env_task.clone();
        task.await.unwrap_or_default()
    }

    fn toolchain_store(&self) -> Arc<dyn LanguageToolchainStore> {
        self.toolchain_store.clone()
    }

    async fn read_text_file(&self, path: &RelPath) -> Result<String> {
        let entry = self
            .worktree
            .entry_for_path(path)
            .with_context(|| format!("no worktree entry for path {path:?}"))?;
        let abs_path = self.worktree.absolutize(&entry.path);

        self.fs.load(&abs_path).await
    }

    fn is_headless(&self) -> bool {
        self.is_headless
    }
}

#[cfg(test)]
mod tests {
    use super::HeadlessLaunchRequest;
    use crate::FakeFs;
    use collections::HashMap;
    use dap::DapRegistry;
    use gpui::TestAppContext;
    use serde_json::json;
    use settings::SettingsStore;
    use std::path::Path;
    use std::sync::Arc;
    use util::path;

    fn init_test(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings_store = SettingsStore::test(cx);
            cx.set_global(settings_store);
            DapRegistry::global(cx).add_adapter(Arc::new(dap::FakeAdapter::new()));
        });
    }

    async fn setup_headless_launch_test(
        cx: &mut TestAppContext,
    ) -> (gpui::Entity<crate::Worktree>, gpui::Entity<super::DapStore>) {
        init_test(cx);
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(path!("/project"), json!({ "main.rs": "fn main() {}\n" }))
            .await;
        let project = crate::Project::test(fs, [Path::new(path!("/project"))], cx).await;
        let worktree = project.read_with(cx, |p, cx| p.worktrees(cx).next().unwrap());
        let dap_store = project.read_with(cx, |p, _| p.dap_store());
        (worktree, dap_store)
    }

    fn headless_req(program: Option<&str>) -> HeadlessLaunchRequest {
        HeadlessLaunchRequest {
            adapter: dap::FakeAdapter::ADAPTER_NAME.to_string(),
            label: None,
            program: program.map(ToString::to_string),
            args: vec![],
            cwd: None,
            env: HashMap::default(),
            cargo_test: None,
        }
    }

    #[gpui::test]
    async fn launch_headless_cleans_up_session_on_resolve_error(cx: &mut TestAppContext) {
        let (worktree, dap_store) = setup_headless_launch_test(cx).await;
        let launch_task = dap_store.update(cx, |store, cx| {
            store.launch_headless(headless_req(None), worktree, cx)
        });

        let result = launch_task.await;
        assert!(
            result.is_err(),
            "expected resolve error without program/cargo_test"
        );
        assert_eq!(
            dap_store.read_with(cx, |store, _| store.sessions().count()),
            0,
            "B4: failed launch must await shutdown_session and remove the session from DapStore"
        );
    }

    #[gpui::test]
    async fn launch_headless_cleans_up_session_on_boot_error(cx: &mut TestAppContext) {
        let (worktree, dap_store) = setup_headless_launch_test(cx).await;

        let _sub = crate::debugger::test::intercept_debug_sessions(cx, |client| {
            client.on_request::<dap::requests::Launch, _>(|_, _| {
                Err(dap::ErrorResponse {
                    error: Some(dap::Message {
                        id: 1,
                        format: "simulated launch failure".to_string(),
                        variables: None,
                        send_telemetry: None,
                        show_user: None,
                        url: None,
                        url_label: None,
                    }),
                })
            });
        });

        let launch_task = dap_store.update(cx, |store, cx| {
            store.launch_headless(headless_req(Some("/bin/true")), worktree, cx)
        });

        let result = launch_task.await;
        assert!(
            result.is_err(),
            "expected boot error from failing Launch request"
        );
        assert_eq!(
            dap_store.read_with(cx, |store, _| store.sessions().count()),
            0,
            "B4: failed boot_session must await shutdown_session and remove the session from DapStore"
        );
    }

    #[gpui::test]
    async fn launch_headless_drop_mid_boot_cleans_up_session(cx: &mut TestAppContext) {
        let (worktree, dap_store) = setup_headless_launch_test(cx).await;

        let launch_task = dap_store.update(cx, |store, cx| {
            store.launch_headless(headless_req(Some("/bin/true")), worktree, cx)
        });

        assert_eq!(
            dap_store.read_with(cx, |store, _| store.sessions().count()),
            1,
            "session should be inserted synchronously by launch_headless"
        );

        drop(launch_task);
        cx.run_until_parked();

        assert_eq!(
            dap_store.read_with(cx, |store, _| store.sessions().count()),
            0,
            "B5: dropping launch_headless Task mid-boot must trigger RAII shutdown_session cleanup"
        );
    }
}
