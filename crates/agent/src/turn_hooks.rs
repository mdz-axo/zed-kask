//! Turn-boundary hook pipeline.
//!
//! One ordered, auditable seam for the cross-cutting concerns that used to be
//! wired as `OnceLock`/`ProcessGlobal` injectors and inline blocks in
//! `thread.rs`: context injection, instrument affordance, tool-result
//! condensation, retry/repetition guards, skill outcome/failure recording,
//! the native-first sensor, the claim gate, Curator regulation state, and
//! title generation.
//!
//! The pipeline is deliberately not a plugin system. It has one caller (the
//! turn loop) and a fixed set of built-in hooks. Its depth is the ordering,
//! short-circuit, error-isolation, and audit contract shared by those hooks.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, RwLock};

use anyhow::Result;
use gpui::{AsyncApp, SharedString};
use language_model::{
    LanguageModelRequest, LanguageModelToolResult, LanguageModelToolResultContent,
    LanguageModelToolUseId, TokenUsage,
};
use project::AgentId;

use crate::kask_thread_state::TurnInstrumentSummary;
use crate::thread::{AgentToolOutput, Message};
use crate::tool_retry_tracker::ToolRetryTracker;
use crate::{
    AffordanceInjector, ContextInjector, InjectedContextMessage, MetacognitionProvider,
    ThreadCondenser,
};

pub(crate) mod builtin;

/// The turn-boundary points at which hooks run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HookPoint {
    TurnStart,
    BeforeModelRequest,
    BeforeTool,
    AfterTool,
    TurnEnd,
}

/// The result of one hook invocation.
#[derive(Clone, Debug, Default)]
pub enum HookOutcome {
    #[default]
    Continue,
    /// Stop the current operation and use this tool result instead. Only
    /// meaningful at `BeforeTool`.
    ShortCircuit(LanguageModelToolResult),
}

/// One audit record per hook *action* (short-circuit or error). Continues
/// are the silent default and are not recorded.
#[derive(Clone, Debug)]
pub struct HookAudit {
    pub point: HookPoint,
    pub hook: &'static str,
    pub action: &'static str,
    pub detail: Option<String>,
}

/// Pipeline configuration.
#[derive(Clone, Debug)]
pub struct HookConfig {
    pub enabled: bool,
}

impl Default for HookConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HookError {
    #[error("hook {hook} failed at {point:?}: {message}")]
    Invocation {
        hook: &'static str,
        point: HookPoint,
        message: String,
    },
}

/// Per-turn state for `TurnStart` hooks.
pub struct TurnStartContext<'a> {
    pub thread_id: &'a str,
    pub agent_id: &'a AgentId,
    pub private_context: bool,
    pub is_curator: bool,
    /// Set by `RegulationStateHook`; the caller applies it to the thread's
    /// prompt composition before the request is built.
    pub state_block: &'a mut Option<String>,
}

/// Per-request state for `BeforeModelRequest` hooks.
pub struct ModelRequestContext<'a> {
    pub thread_id: &'a str,
    pub agent_id: &'a AgentId,
    pub project: &'a gpui::Entity<project::Project>,
    pub user_prompt: &'a str,
    pub private_context: bool,
    pub compact_profile: bool,
    pub memory_isolated: bool,
    /// `UserPrompt`/`Subagent` intents only; summarization must not recurse.
    pub inject_allowed: bool,
    pub title_missing: bool,
    pub auto_generate_titles: bool,
    /// False for summarization/compaction requests, which must not carry
    /// the title instruction.
    pub title_instruction_allowed: bool,
    pub request: &'a mut LanguageModelRequest,
    /// Retrieval hooks append here; the caller applies IFC marks and splices
    /// the messages into the request.
    pub injected_messages: &'a mut Vec<InjectedContextMessage>,
    pub cx: &'a mut AsyncApp,
}

/// Per-tool-call state for `BeforeTool` hooks.
pub struct ToolBeforeContext<'a> {
    pub tool_use_id: LanguageModelToolUseId,
    pub tool_name: &'a str,
    pub input: &'a serde_json::Value,
    pub owning_message_ix: usize,
    /// Set by `RetryGuardHook`; appended to the tool result by the caller.
    pub retry_warning: &'a mut Option<String>,
}

/// Per-tool-result state for `AfterTool` hooks.
pub struct ToolAfterContext<'a> {
    pub tool_name: &'a str,
    pub input: &'a serde_json::Value,
    pub owning_message_ix: usize,
    pub is_error: bool,
    pub abandoned: bool,
    pub interrupted: bool,
    pub output: &'a AgentToolOutput,
    pub content: &'a mut Vec<LanguageModelToolResultContent>,
    pub spillover_vault: &'a hkask_condenser::spillover::SpilloverVault,
    pub calling_provenance: hkask_types::InferenceProvenance,
}

/// How the turn ended. Turn-end sensing covers every terminal state; each
/// hook applies its own policy for which states it acts on (the drift
/// sensors act on `Completed` only — see `NativeFirstHook`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnEndState {
    Completed,
    Cancelled,
    Failed,
}

/// Per-turn state for `TurnEnd` hooks.
pub struct TurnEndContext<'a> {
    pub messages: &'a [Arc<Message>],
    pub context_server_tool_names: &'a HashSet<String>,
    /// How the turn ended; every terminal state reaches the hooks.
    pub end_state: TurnEndState,
    /// The thread's cumulative token usage at turn end.
    pub cumulative_usage: TokenUsage,
    /// Active model identity at turn end (captures mid-turn switches / refusal fallbacks).
    pub model_id: Option<String>,
    /// Whether the active model at turn end is a local private-thread model.
    pub is_local_model: bool,
    /// Set by `NativeFirstHook`; read by `ClaimGateHook`.
    pub(crate) summary: Option<TurnInstrumentSummary>,
    /// Whether the thread still has no title at turn end.
    pub title_missing: bool,
    /// The user's `auto_generate_thread_titles` setting at turn end.
    pub auto_generate_titles: bool,
    /// Set by `TitleHook`; the caller applies it to the thread.
    pub title_update: &'a mut Option<SharedString>,
}

/// The per-point payload passed to a hook.
pub enum HookCall<'ctx, 'a> {
    TurnStart(&'ctx mut TurnStartContext<'a>),
    BeforeModelRequest(&'ctx mut ModelRequestContext<'a>),
    BeforeTool(&'ctx mut ToolBeforeContext<'a>),
    AfterTool(&'ctx mut ToolAfterContext<'a>),
    TurnEnd(&'ctx mut TurnEndContext<'a>),
}

impl<'ctx, 'a> HookCall<'ctx, 'a> {
    pub fn point(&self) -> HookPoint {
        match self {
            Self::TurnStart(_) => HookPoint::TurnStart,
            Self::BeforeModelRequest(_) => HookPoint::BeforeModelRequest,
            Self::BeforeTool(_) => HookPoint::BeforeTool,
            Self::AfterTool(_) => HookPoint::AfterTool,
            Self::TurnEnd(_) => HookPoint::TurnEnd,
        }
    }

    fn reborrow(&mut self) -> HookCall<'_, 'a> {
        match self {
            Self::TurnStart(ctx) => HookCall::TurnStart(ctx),
            Self::BeforeModelRequest(ctx) => HookCall::BeforeModelRequest(ctx),
            Self::BeforeTool(ctx) => HookCall::BeforeTool(ctx),
            Self::AfterTool(ctx) => HookCall::AfterTool(ctx),
            Self::TurnEnd(ctx) => HookCall::TurnEnd(ctx),
        }
    }
}

/// One hook. Implement the sync or async entry point for the points the hook
/// declares; the defaults are no-ops. The async entry point is `?Send`:
/// hooks run on the GPUI foreground thread and their contexts borrow
/// `AsyncApp`, which is not `Send`.
#[async_trait::async_trait(?Send)]
pub trait TurnHook {
    fn id(&self) -> &'static str;
    fn points(&self) -> &'static [HookPoint];

    fn invoke_sync(&self, _call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        Ok(HookOutcome::Continue)
    }

    async fn invoke_async(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        self.invoke_sync(call)
    }
}

/// The outcome of a registry invocation.
#[derive(Default)]
pub struct HookReport {
    pub outcome: HookOutcome,
    pub audits: Vec<HookAudit>,
}

/// Ordered hook registry. Registration order is invocation order.
#[derive(Clone, Default)]
pub struct HookRegistry {
    hooks: Vec<Rc<dyn TurnHook>>,
    config: HookConfig,
}

impl HookRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_config(config: HookConfig) -> Self {
        Self {
            hooks: Vec::new(),
            config,
        }
    }

    pub fn register(&mut self, hook: Rc<dyn TurnHook>) {
        self.hooks.push(hook);
    }

    pub fn is_empty(&self) -> bool {
        self.hooks.is_empty()
    }

    /// Invoke sync hooks for a point. Used at tool and turn-end boundaries.
    pub fn invoke_sync(&self, mut call: HookCall<'_, '_>) -> HookReport {
        let point = call.point();
        let mut report = HookReport::default();
        if !self.config.enabled {
            return report;
        }
        for hook in &self.hooks {
            if !hook.points().contains(&point) {
                continue;
            }
            match hook.invoke_sync(call.reborrow()) {
                // Continues are the silent default: only actions (veto,
                // error) are recorded.
                Ok(HookOutcome::Continue) => {}
                Ok(HookOutcome::ShortCircuit(result)) => {
                    report.audits.push(HookAudit {
                        point,
                        hook: hook.id(),
                        action: "short_circuit",
                        detail: None,
                    });
                    report.outcome = HookOutcome::ShortCircuit(result);
                    break;
                }
                Err(error) => {
                    log::warn!("{error}");
                    report.audits.push(HookAudit {
                        point,
                        hook: hook.id(),
                        action: "error",
                        detail: Some(error.to_string()),
                    });
                }
            }
        }
        report
    }

    /// Invoke async hooks for a point. Used at turn-start and model-request
    /// boundaries.
    pub async fn invoke_async(&self, mut call: HookCall<'_, '_>) -> HookReport {
        let point = call.point();
        let mut report = HookReport::default();
        if !self.config.enabled {
            return report;
        }
        for hook in &self.hooks {
            if !hook.points().contains(&point) {
                continue;
            }
            match hook.invoke_async(call.reborrow()).await {
                // Continues are the silent default: only actions (veto,
                // error) are recorded.
                Ok(HookOutcome::Continue) => {}
                Ok(HookOutcome::ShortCircuit(result)) => {
                    report.audits.push(HookAudit {
                        point,
                        hook: hook.id(),
                        action: "short_circuit",
                        detail: None,
                    });
                    report.outcome = HookOutcome::ShortCircuit(result);
                    break;
                }
                Err(error) => {
                    log::warn!("{error}");
                    report.audits.push(HookAudit {
                        point,
                        hook: hook.id(),
                        action: "error",
                        detail: Some(error.to_string()),
                    });
                }
            }
        }
        report
    }
}

/// Process-wide hook dependencies. The composition root sets these; the
/// per-thread registry reads them when it is built.
#[derive(Clone, Default)]
pub struct TurnHookDependencies {
    pub context_injector: Option<Arc<dyn ContextInjector>>,
    pub curator_context_injector: Option<Arc<dyn ContextInjector>>,
    pub affordance_injector: Option<Arc<dyn AffordanceInjector>>,
    pub condenser: Option<Arc<dyn ThreadCondenser>>,
    pub metacognition_provider: Option<Arc<dyn MetacognitionProvider>>,
}

static DEPENDENCIES: RwLock<TurnHookDependencies> = RwLock::new(TurnHookDependencies {
    context_injector: None,
    curator_context_injector: None,
    affordance_injector: None,
    condenser: None,
    metacognition_provider: None,
});

pub(crate) fn dependencies() -> TurnHookDependencies {
    DEPENDENCIES
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

pub(crate) fn update_dependencies(update: impl FnOnce(&mut TurnHookDependencies)) {
    let mut deps = DEPENDENCIES
        .write()
        .unwrap_or_else(|error| error.into_inner());
    update(&mut deps);
}

/// Start-of-turn baseline captured when `builtin_hooks` is constructed for a
/// turn so `TurnCostHook` can compute per-turn delta tokens and wall-clock
/// duration without double-counting cumulative thread usage.
#[derive(Clone, Debug)]
pub struct TurnCostBaseline {
    pub started_at: std::time::Instant,
    pub start_usage: TokenUsage,
    pub agent_id: String,
}

/// Build the per-thread registry from the current dependencies.
pub fn builtin_hooks(
    deps: TurnHookDependencies,
    retry_tracker: Rc<RefCell<ToolRetryTracker>>,
    active_skill: Rc<RefCell<Option<SharedString>>>,
    invoker: SharedString,
    cost_baseline: TurnCostBaseline,
) -> HookRegistry {
    let rework_counters = Rc::new(RefCell::new(builtin::TurnReworkCounters::default()));
    let mut registry = HookRegistry::new();
    registry.register(Rc::new(builtin::MemoryInjectionHook::new()));
    registry.register(Rc::new(builtin::AffordanceHook::new(deps.clone())));
    registry.register(Rc::new(builtin::CondenserHook::new(deps.clone())));
    registry.register(Rc::new(builtin::RetryGuardHook::new(
        retry_tracker,
        rework_counters.clone(),
    )));
    registry.register(Rc::new(builtin::SkillOutcomeHook::new(
        active_skill,
        invoker,
    )));
    registry.register(Rc::new(builtin::NativeFirstHook));
    registry.register(Rc::new(builtin::ClaimGateHook));
    registry.register(Rc::new(builtin::TurnCostHook::new(
        cost_baseline,
        rework_counters,
    )));
    registry.register(Rc::new(builtin::RegulationStateHook::new(deps)));
    registry.register(Rc::new(builtin::TitleHook));
    registry
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Task;

    struct TestProvider;

    impl MetacognitionProvider for TestProvider {
        fn health_snapshot(&self) -> Task<Option<crate::MetacognitionSnapshot>> {
            Task::ready(Some(crate::MetacognitionSnapshot {
                escalation_count: Some(1),
                critical_alerts: Some(0),
                ..Default::default()
            }))
        }
    }

    #[test]
    fn regulation_state_hook_sets_the_curator_state_block() {
        let deps = TurnHookDependencies {
            metacognition_provider: Some(Arc::new(TestProvider)),
            ..Default::default()
        };
        let mut registry = HookRegistry::new();
        registry.register(Rc::new(builtin::RegulationStateHook::new(deps)));
        let agent_id = crate::CURATOR_AGENT_ID.clone();
        let mut state_block = None;
        let mut ctx = TurnStartContext {
            thread_id: "thread",
            agent_id: &agent_id,
            private_context: false,
            is_curator: true,
            state_block: &mut state_block,
        };
        futures::executor::block_on(registry.invoke_async(HookCall::TurnStart(&mut ctx)));
        let block = state_block.expect("state block set");
        assert!(block.contains("## Current System State"));
        assert!(block.contains("Escalations (current cycle): 1"));
    }

    #[test]
    fn regulation_state_hook_skips_non_curator_threads() {
        let deps = TurnHookDependencies {
            metacognition_provider: Some(Arc::new(TestProvider)),
            ..Default::default()
        };
        let mut registry = HookRegistry::new();
        registry.register(Rc::new(builtin::RegulationStateHook::new(deps)));
        let agent_id = crate::ZED_AGENT_ID.clone();
        let mut state_block = None;
        let mut ctx = TurnStartContext {
            thread_id: "thread",
            agent_id: &agent_id,
            private_context: false,
            is_curator: false,
            state_block: &mut state_block,
        };
        futures::executor::block_on(registry.invoke_async(HookCall::TurnStart(&mut ctx)));
        assert!(state_block.is_none());
    }

    struct TestHook {
        id: &'static str,
        points: &'static [HookPoint],
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl TurnHook for TestHook {
        fn id(&self) -> &'static str {
            self.id
        }

        fn points(&self) -> &'static [HookPoint] {
            self.points
        }

        fn invoke_sync(&self, _call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(HookOutcome::Continue)
        }
    }

    #[test]
    fn registry_invokes_only_matching_points_in_order() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut registry = HookRegistry::new();
        registry.register(Rc::new(TestHook {
            id: "turn-end",
            points: &[HookPoint::TurnEnd],
            calls: calls.clone(),
        }));
        registry.register(Rc::new(TestHook {
            id: "before-tool",
            points: &[HookPoint::BeforeTool],
            calls: calls.clone(),
        }));

        let mut title_update = None;
        let messages = Vec::new();
        let names = HashSet::new();
        let mut turn_end = TurnEndContext {
            messages: &messages,
            context_server_tool_names: &names,
            end_state: TurnEndState::Completed,
            cumulative_usage: language_model::TokenUsage::default(),
            model_id: None,
            is_local_model: false,
            summary: None,
            title_missing: false,
            auto_generate_titles: false,
            title_update: &mut title_update,
        };
        let report = registry.invoke_sync(HookCall::TurnEnd(&mut turn_end));
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        // Continues are not recorded; only actions are audited.
        assert!(report.audits.is_empty());
    }

    #[test]
    fn disabled_registry_invokes_nothing() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut registry = HookRegistry::with_config(HookConfig { enabled: false });
        registry.register(Rc::new(TestHook {
            id: "turn-end",
            points: &[HookPoint::TurnEnd],
            calls: calls.clone(),
        }));
        let mut title_update = None;
        let messages = Vec::new();
        let names = HashSet::new();
        let mut turn_end = TurnEndContext {
            messages: &messages,
            context_server_tool_names: &names,
            end_state: TurnEndState::Completed,
            cumulative_usage: language_model::TokenUsage::default(),
            model_id: None,
            is_local_model: false,
            summary: None,
            title_missing: false,
            auto_generate_titles: false,
            title_update: &mut title_update,
        };
        let report = registry.invoke_sync(HookCall::TurnEnd(&mut turn_end));
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert!(report.audits.is_empty());
    }

    #[test]
    fn turn_cost_hook_computes_delta_tokens_and_rework_across_end_states() {
        let recorded = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = recorded.clone();
        crate::set_turn_cost_recorder(Arc::new(move |obs| {
            sink.lock().unwrap().push(obs);
        }));

        let tracker = Rc::new(RefCell::new(ToolRetryTracker::default()));
        let active_skill = Rc::new(RefCell::new(None));
        let registry = builtin_hooks(
            TurnHookDependencies::default(),
            tracker,
            active_skill,
            SharedString::from("Curator"),
            TurnCostBaseline {
                started_at: std::time::Instant::now(),
                start_usage: language_model::TokenUsage {
                    input_tokens: 500,
                    output_tokens: 100,
                    cache_read_input_tokens: 50,
                    cache_creation_input_tokens: 10,
                },
                agent_id: "Curator".into(),
            },
        );

        let vault = hkask_condenser::spillover::SpilloverVault::new();
        let ok_output = AgentToolOutput {
            llm_output: Vec::new(),
            raw_output: serde_json::json!("ok"),
        };
        let err_output = AgentToolOutput {
            llm_output: Vec::new(),
            raw_output: serde_json::json!("failed"),
        };
        let input = serde_json::json!({"path": "a.rs"});
        let tool_use_id = language_model::LanguageModelToolUseId::from("tu_1");

        let mut content = Vec::new();
        registry.invoke_sync(HookCall::AfterTool(&mut ToolAfterContext {
            tool_name: "read_file",
            input: &input,
            owning_message_ix: 0,
            is_error: false,
            abandoned: false,
            interrupted: false,
            output: &ok_output,
            content: &mut content,
            spillover_vault: &vault,
            calling_provenance: hkask_types::InferenceProvenance::PublicProvider,
        }));

        for msg_ix in 1..=3 {
            let mut retry_warning = None;
            registry.invoke_sync(HookCall::BeforeTool(&mut ToolBeforeContext {
                tool_use_id: tool_use_id.clone(),
                tool_name: "read_file",
                input: &input,
                owning_message_ix: msg_ix,
                retry_warning: &mut retry_warning,
            }));
            let mut content = Vec::new();
            registry.invoke_sync(HookCall::AfterTool(&mut ToolAfterContext {
                tool_name: "read_file",
                input: &input,
                owning_message_ix: msg_ix,
                is_error: true,
                abandoned: false,
                interrupted: false,
                output: &err_output,
                content: &mut content,
                spillover_vault: &vault,
                calling_provenance: hkask_types::InferenceProvenance::PublicProvider,
            }));
        }

        // 4th attempt after 3 failures triggers RetryGuardHook AllowWithWarning
        let mut retry_warning = None;
        registry.invoke_sync(HookCall::BeforeTool(&mut ToolBeforeContext {
            tool_use_id: tool_use_id.clone(),
            tool_name: "read_file",
            input: &input,
            owning_message_ix: 4,
            retry_warning: &mut retry_warning,
        }));
        assert!(retry_warning.is_some());

        // Abandoned call must not increment tool_calls_total
        let mut content = Vec::new();
        registry.invoke_sync(HookCall::AfterTool(&mut ToolAfterContext {
            tool_name: "read_file",
            input: &input,
            owning_message_ix: 4,
            is_error: true,
            abandoned: true,
            interrupted: false,
            output: &err_output,
            content: &mut content,
            spillover_vault: &vault,
            calling_provenance: hkask_types::InferenceProvenance::PublicProvider,
        }));

        let mut title_update = None;
        let messages = Vec::new();
        let names = HashSet::new();
        let mut turn_end = TurnEndContext {
            messages: &messages,
            context_server_tool_names: &names,
            end_state: TurnEndState::Cancelled,
            cumulative_usage: language_model::TokenUsage {
                input_tokens: 900,
                output_tokens: 250,
                cache_read_input_tokens: 70,
                cache_creation_input_tokens: 10,
            },
            model_id: Some("openrouter/fallback-b".into()),
            is_local_model: false,
            summary: None,
            title_missing: false,
            auto_generate_titles: false,
            title_update: &mut title_update,
        };
        registry.invoke_sync(HookCall::TurnEnd(&mut turn_end));

        let rows = recorded.lock().unwrap();
        assert_eq!(rows.len(), 1);
        let obs = &rows[0];
        assert_eq!(obs.agent_id, "Curator");
        assert_eq!(obs.model_id.as_deref(), Some("openrouter/fallback-b"));
        assert_eq!(obs.input_tokens, 400);
        assert_eq!(obs.output_tokens, 150);
        assert_eq!(obs.cache_read_tokens, 20);
        assert_eq!(obs.cache_creation_tokens, 0);
        assert!(obs.usage_reported);
        assert_eq!(obs.tool_calls_total, 4);
        assert_eq!(obs.tool_calls_failed, 3);
        assert_eq!(obs.retry_warnings, 1);
        assert_eq!(obs.retry_refusals, 0);
        assert_eq!(obs.end_state, TurnEndState::Cancelled);
    }

    #[test]
    fn invoke_async_delegates_to_sync_hooks() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut registry = HookRegistry::new();
        registry.register(Rc::new(TestHook {
            id: "sync-at-turn-start",
            points: &[HookPoint::TurnStart],
            calls: calls.clone(),
        }));
        let agent_id = crate::ZED_AGENT_ID.clone();
        let mut state_block = None;
        let mut ctx = TurnStartContext {
            thread_id: "thread",
            agent_id: &agent_id,
            private_context: false,
            is_curator: false,
            state_block: &mut state_block,
        };
        let report =
            futures::executor::block_on(registry.invoke_async(HookCall::TurnStart(&mut ctx)));
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(report.audits.is_empty());
    }

    struct VetoHook;

    impl TurnHook for VetoHook {
        fn id(&self) -> &'static str {
            "veto"
        }

        fn points(&self) -> &'static [HookPoint] {
            &[HookPoint::BeforeTool]
        }

        fn invoke_sync(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
            if let HookCall::BeforeTool(ctx) = call {
                return Ok(HookOutcome::ShortCircuit(LanguageModelToolResult {
                    tool_use_id: ctx.tool_use_id.clone(),
                    tool_name: Arc::from(ctx.tool_name),
                    is_error: true,
                    content: vec![LanguageModelToolResultContent::Text(Arc::from(
                        "vetoed by test hook",
                    ))],
                    output: None,
                }));
            }
            Ok(HookOutcome::Continue)
        }
    }

    #[test]
    fn short_circuit_records_a_single_action_audit() {
        let mut registry = HookRegistry::new();
        registry.register(Rc::new(VetoHook));
        let input = serde_json::json!({});
        let mut retry_warning = None;
        let tool_use_id = LanguageModelToolUseId::from("t1");
        let mut before_tool = ToolBeforeContext {
            tool_use_id,
            tool_name: "terminal",
            input: &input,
            owning_message_ix: 0,
            retry_warning: &mut retry_warning,
        };
        let report = registry.invoke_sync(HookCall::BeforeTool(&mut before_tool));
        assert!(matches!(report.outcome, HookOutcome::ShortCircuit(_)));
        assert_eq!(report.audits.len(), 1);
        assert_eq!(report.audits[0].action, "short_circuit");
        assert_eq!(report.audits[0].hook, "veto");
    }
}
