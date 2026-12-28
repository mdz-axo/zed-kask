//! Built-in turn hooks. Each replaces a former global or inline block in
//! `thread.rs`; registration order in `builtin_hooks` is invocation order.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::SharedString;
use language_model::{
    LanguageModelToolResult, LanguageModelToolResultContent, MessageContent, Role,
};

use crate::AgentTool;
use crate::kask_thread_state;
use crate::tool_retry_tracker::{self, RepeatVerdict, RetryVerdict, ToolRetryTracker};
use crate::turn_hooks::{
    HookCall, HookError, HookOutcome, HookPoint, TurnEndState, TurnHook, TurnHookDependencies,
};

/// Retrieves curator/user memory and appends it to the request's injected
/// messages. Replaces the `CONTEXT_INJECTOR`/`CURATOR_CONTEXT_INJECTOR`
/// globals and the inline D8 block in the turn driver.
pub(crate) struct MemoryInjectionHook;

impl MemoryInjectionHook {
    pub(crate) fn new() -> Self {
        Self
    }
}

#[async_trait::async_trait(?Send)]
impl TurnHook for MemoryInjectionHook {
    fn id(&self) -> &'static str {
        "memory_injection"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::BeforeModelRequest]
    }

    async fn invoke_async(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        let HookCall::BeforeModelRequest(ctx) = call else {
            return Ok(HookOutcome::Continue);
        };
        if !ctx.inject_allowed
            || ctx.user_prompt.is_empty()
            || (ctx.compact_profile && !ctx.private_context)
            || ctx.memory_isolated
        {
            return Ok(HookOutcome::Continue);
        }
        let Some(injector) = crate::context_injector_for(Some(ctx.agent_id)) else {
            return Ok(HookOutcome::Continue);
        };
        let mut injected = injector
            .inject_context(ctx.thread_id, ctx.user_prompt, ctx.private_context)
            .await;
        if ctx.compact_profile {
            injected.retain(|msg| {
                !msg.message
                    .string_contents()
                    .starts_with("No relevant memory found for this query.")
            });
        }
        ctx.injected_messages.extend(injected);
        Ok(HookOutcome::Continue)
    }
}

/// Appends the task-matched instrument affordance block at the request tail.
/// Replaces the `AFFORDANCE_INJECTOR` global and the inline D94 block.
pub(crate) struct AffordanceHook {
    deps: TurnHookDependencies,
}

impl AffordanceHook {
    pub(crate) fn new(deps: TurnHookDependencies) -> Self {
        Self { deps }
    }
}

#[async_trait::async_trait(?Send)]
impl TurnHook for AffordanceHook {
    fn id(&self) -> &'static str {
        "affordance"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::BeforeModelRequest]
    }

    async fn invoke_async(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        let HookCall::BeforeModelRequest(ctx) = call else {
            return Ok(HookOutcome::Continue);
        };
        // Skipped on compact/private/isolated profiles (the affordance
        // injector embeds through the configured cloud port) and on rounds
        // where injection is not allowed (tool-results/summarization rounds)
        // — matching MemoryInjectionHook: the affordance is delivered with
        // the user's prompt, not re-appended to every tool round (adjudicated
        // 2026-12-14: the pre-extraction D94 block had the same profile guards
        // but also re-injected per round; the per-round repeat was design
        // debt, not intent — no test pinned it).
        if ctx.compact_profile
            || ctx.private_context
            || ctx.memory_isolated
            || !ctx.inject_allowed
            || ctx.user_prompt.is_empty()
        {
            return Ok(HookOutcome::Continue);
        }
        let Some(injector) = self.deps.affordance_injector.as_ref() else {
            return Ok(HookOutcome::Continue);
        };
        let enabled = ctx.cx.update(|cx| {
            cx.global::<settings::SettingsStore>()
                .merged_settings()
                .kask
                .as_ref()
                .and_then(|kask| kask.affordance.as_ref())
                .and_then(|affordance| affordance.enabled)
                .unwrap_or(false)
        });
        if !enabled {
            return Ok(HookOutcome::Continue);
        }
        let catalog = ctx
            .cx
            .update(|cx| crate::affordance_catalog_for_project(ctx.project, cx));
        if catalog.is_empty() {
            return Ok(HookOutcome::Continue);
        }
        let block = injector.inject_affordance(&catalog, ctx.user_prompt).await;
        if !block.is_empty() {
            ctx.request.messages.extend(block);
        }
        Ok(HookOutcome::Continue)
    }
}

/// Compresses tool output at ingestion. Replaces the `THREAD_CONDENSER`
/// global and the inline condenser block in `run_tool`.
pub(crate) struct CondenserHook {
    deps: TurnHookDependencies,
}

impl CondenserHook {
    pub(crate) fn new(deps: TurnHookDependencies) -> Self {
        Self { deps }
    }
}

impl TurnHook for CondenserHook {
    fn id(&self) -> &'static str {
        "condenser"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::AfterTool]
    }

    fn invoke_sync(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        let HookCall::AfterTool(ctx) = call else {
            return Ok(HookOutcome::Continue);
        };
        if let Some(condenser) = self.deps.condenser.as_ref() {
            let content = std::mem::take(ctx.content);
            *ctx.content = crate::thread::condense_tool_output_with_spillover(
                condenser.as_ref(),
                ctx.tool_name,
                content,
                ctx.spillover_vault,
                ctx.calling_provenance,
            );
        }
        Ok(HookOutcome::Continue)
    }
}

/// Per-turn rework/friction counters shared between `RetryGuardHook` (which
/// sees retry warnings and hard-cap refusals) and `TurnCostHook` (which sees
/// tool completions and emits the final `TurnCostObservation`).
#[derive(Default)]
pub(crate) struct TurnReworkCounters {
    pub(crate) tool_calls_total: u64,
    pub(crate) tool_calls_failed: u64,
    pub(crate) retry_warnings: u64,
    pub(crate) retry_refusals: u64,
}

/// Enforces the retry/repetition guards before a tool runs and records the
/// outcome afterwards. Replaces the inline retry/repetition blocks in
/// `handle_tool_use_event` and `run_tool`.
pub(crate) struct RetryGuardHook {
    tracker: Rc<RefCell<ToolRetryTracker>>,
    rework: Rc<RefCell<TurnReworkCounters>>,
}

impl RetryGuardHook {
    pub(crate) fn new(
        tracker: Rc<RefCell<ToolRetryTracker>>,
        rework: Rc<RefCell<TurnReworkCounters>>,
    ) -> Self {
        Self { tracker, rework }
    }
}

impl TurnHook for RetryGuardHook {
    fn id(&self) -> &'static str {
        "retry_guard"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::BeforeTool, HookPoint::AfterTool]
    }

    fn invoke_sync(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        match call {
            HookCall::BeforeTool(ctx) => {
                let tracker = self.tracker.borrow();
                match tracker.check(ctx.tool_name, ctx.input) {
                    RetryVerdict::Refuse { attempt } => {
                        self.rework.borrow_mut().retry_refusals += 1;
                        let content = tool_retry_tracker::format_refusal(ctx.tool_name, attempt);
                        log::warn!(
                            "Tool retry cap reached for '{}' (attempt {attempt}) — refusing",
                            ctx.tool_name
                        );
                        return Ok(HookOutcome::ShortCircuit(LanguageModelToolResult {
                            tool_use_id: ctx.tool_use_id.clone(),
                            tool_name: Arc::from(ctx.tool_name),
                            is_error: true,
                            content: vec![LanguageModelToolResultContent::Text(Arc::from(content))],
                            output: None,
                        }));
                    }
                    RetryVerdict::AllowWithWarning {
                        attempt,
                        consecutive,
                        probability,
                    } => {
                        self.rework.borrow_mut().retry_warnings += 1;
                        let warning = tool_retry_tracker::format_warning(
                            ctx.tool_name,
                            attempt,
                            consecutive,
                            probability,
                            tool_retry_tracker::hard_cap_for(ctx.tool_name),
                        );
                        log::warn!(
                            "Tool '{}' retry warning (attempt {attempt}, consecutive {consecutive}, P(success)={:.0}%)",
                            ctx.tool_name,
                            probability * 100.0
                        );
                        *ctx.retry_warning = Some(warning);
                    }
                    RetryVerdict::Allow => {}
                }
                match tracker.check_repetition(ctx.tool_name, ctx.input) {
                    RepeatVerdict::Refuse { streak } => {
                        self.rework.borrow_mut().retry_refusals += 1;
                        let content =
                            tool_retry_tracker::format_repeat_refusal(ctx.tool_name, streak);
                        log::warn!(
                            "Tool '{}' repetition cap reached ({streak} consecutive identical successes) — refusing",
                            ctx.tool_name
                        );
                        return Ok(HookOutcome::ShortCircuit(LanguageModelToolResult {
                            tool_use_id: ctx.tool_use_id.clone(),
                            tool_name: Arc::from(ctx.tool_name),
                            is_error: true,
                            content: vec![LanguageModelToolResultContent::Text(Arc::from(content))],
                            output: None,
                        }));
                    }
                    RepeatVerdict::Hint { streak } => {
                        self.rework.borrow_mut().retry_warnings += 1;
                        let hint = tool_retry_tracker::format_repeat_hint(ctx.tool_name, streak);
                        log::warn!(
                            "Tool '{}' repetition hint ({streak} consecutive identical successes)",
                            ctx.tool_name
                        );
                        if ctx.retry_warning.is_none() {
                            *ctx.retry_warning = Some(hint);
                        }
                    }
                    RepeatVerdict::Allow => {}
                }
                Ok(HookOutcome::Continue)
            }
            HookCall::AfterTool(ctx) => {
                if ctx.abandoned || ctx.interrupted {
                    return Ok(HookOutcome::Continue);
                }
                let tracker = self.tracker.borrow();
                if ctx.is_error {
                    if !tool_retry_tracker::is_authorization_error(ctx.output) {
                        tracker.record_failure_for_message(
                            ctx.tool_name,
                            ctx.input,
                            ctx.owning_message_ix,
                        );
                    }
                } else {
                    tracker.record_success_for_message(
                        ctx.tool_name,
                        ctx.input,
                        ctx.owning_message_ix,
                    );
                }
                Ok(HookOutcome::Continue)
            }
            _ => Ok(HookOutcome::Continue),
        }
    }
}

/// Tracks the active skill and records skill outcomes/failures. Replaces the
/// `activated_skill` logic in `run_tool` and the recording in `activate_skill`.
pub(crate) struct SkillOutcomeHook {
    active_skill: Rc<RefCell<Option<SharedString>>>,
    invoker: SharedString,
}

impl SkillOutcomeHook {
    pub(crate) fn new(
        active_skill: Rc<RefCell<Option<SharedString>>>,
        invoker: SharedString,
    ) -> Self {
        Self {
            active_skill,
            invoker,
        }
    }
}

impl TurnHook for SkillOutcomeHook {
    fn id(&self) -> &'static str {
        "skill_outcome"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::AfterTool]
    }

    fn invoke_sync(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        let HookCall::AfterTool(ctx) = call else {
            return Ok(HookOutcome::Continue);
        };
        if ctx.tool_name == crate::SkillTool::NAME {
            if !ctx.is_error {
                if let Some(name) = ctx
                    .input
                    .get("name")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned)
                {
                    *self.active_skill.borrow_mut() = Some(name.into());
                }
            }
            return Ok(HookOutcome::Continue);
        }
        if ctx.is_error
            && !ctx.abandoned
            && !ctx.interrupted
            && !tool_retry_tracker::is_authorization_error(ctx.output)
        {
            if let Some(skill) = self.active_skill.borrow().as_ref() {
                crate::record_skill_tool_failure(
                    skill,
                    &self.invoker,
                    ctx.tool_name,
                    &crate::thread::tool_failure_text(ctx.output),
                );
            }
        }
        Ok(HookOutcome::Continue)
    }
}

/// Computes the native-first summary and records it. Replaces the inline
/// sensor block in `run_turn`.
pub(crate) struct NativeFirstHook;

impl TurnHook for NativeFirstHook {
    fn id(&self) -> &'static str {
        "native_first"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::TurnEnd]
    }

    fn invoke_sync(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        let HookCall::TurnEnd(ctx) = call else {
            return Ok(HookOutcome::Continue);
        };
        // Only completed turns are drift evidence — preserved policy, now an
        // explicit hook-side rule instead of the loop silently skipping
        // cancelled/failed turns ("only completed turns count").
        if ctx.end_state != TurnEndState::Completed {
            return Ok(HookOutcome::Continue);
        }
        let summary =
            kask_thread_state::turn_instrument_summary(ctx.messages, ctx.context_server_tool_names);
        crate::record_agent_turn_native_first(summary.substantive, summary.native_first);
        ctx.summary = Some(summary);
        Ok(HookOutcome::Continue)
    }
}

/// Records instrument-shaped claims on substantive turns. Replaces the
/// inline claim-gate block in `run_turn`.
pub(crate) struct ClaimGateHook;

impl TurnHook for ClaimGateHook {
    fn id(&self) -> &'static str {
        "claim_gate"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::TurnEnd]
    }

    fn invoke_sync(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        let HookCall::TurnEnd(ctx) = call else {
            return Ok(HookOutcome::Continue);
        };
        // Completed-only policy (see NativeFirstHook); doubly inert for
        // non-completed turns because `summary` stays None there.
        if ctx.end_state != TurnEndState::Completed {
            return Ok(HookOutcome::Continue);
        }
        if ctx
            .summary
            .as_ref()
            .is_some_and(|summary| summary.substantive)
        {
            let findings = kask_thread_state::claim_gate_findings(ctx.messages);
            if !findings.is_empty() {
                crate::record_claim_gate_findings(&findings);
            }
        }
        Ok(HookOutcome::Continue)
    }
}

/// Emits one raw orthogonal `TurnCostObservation` at the end of every turn
/// (Completed, Cancelled, or Failed): delta tokens, wall-clock duration, and
/// rework counters from `AfterTool` + `RetryGuardHook`.
pub(crate) struct TurnCostHook {
    baseline: crate::turn_hooks::TurnCostBaseline,
    rework: Rc<RefCell<TurnReworkCounters>>,
}

impl TurnCostHook {
    pub(crate) fn new(
        baseline: crate::turn_hooks::TurnCostBaseline,
        rework: Rc<RefCell<TurnReworkCounters>>,
    ) -> Self {
        Self { baseline, rework }
    }
}

impl TurnHook for TurnCostHook {
    fn id(&self) -> &'static str {
        "turn_cost"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::AfterTool, HookPoint::TurnEnd]
    }

    fn invoke_sync(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        match call {
            HookCall::AfterTool(ctx) => {
                if ctx.abandoned || ctx.interrupted {
                    return Ok(HookOutcome::Continue);
                }
                let mut rework = self.rework.borrow_mut();
                rework.tool_calls_total += 1;
                if ctx.is_error {
                    rework.tool_calls_failed += 1;
                }
                Ok(HookOutcome::Continue)
            }
            HookCall::TurnEnd(ctx) => {
                let delta_input = ctx
                    .cumulative_usage
                    .input_tokens
                    .saturating_sub(self.baseline.start_usage.input_tokens);
                let delta_output = ctx
                    .cumulative_usage
                    .output_tokens
                    .saturating_sub(self.baseline.start_usage.output_tokens);
                let delta_cache_read = ctx
                    .cumulative_usage
                    .cache_read_input_tokens
                    .saturating_sub(self.baseline.start_usage.cache_read_input_tokens);
                let delta_cache_creation = ctx
                    .cumulative_usage
                    .cache_creation_input_tokens
                    .saturating_sub(self.baseline.start_usage.cache_creation_input_tokens);
                let usage_reported = delta_input > 0
                    || delta_output > 0
                    || delta_cache_read > 0
                    || delta_cache_creation > 0;
                let rework = self.rework.borrow();
                crate::record_turn_cost(crate::TurnCostObservation {
                    agent_id: self.baseline.agent_id.clone(),
                    model_id: ctx.model_id.clone(),
                    is_local_model: ctx.is_local_model,
                    input_tokens: delta_input,
                    output_tokens: delta_output,
                    cache_read_tokens: delta_cache_read,
                    cache_creation_tokens: delta_cache_creation,
                    usage_reported,
                    duration_ms: u64::try_from(self.baseline.started_at.elapsed().as_millis())
                        .unwrap_or(u64::MAX),
                    tool_calls_total: rework.tool_calls_total,
                    tool_calls_failed: rework.tool_calls_failed,
                    retry_warnings: rework.retry_warnings,
                    retry_refusals: rework.retry_refusals,
                    end_state: ctx.end_state,
                });
                Ok(HookOutcome::Continue)
            }
            _ => Ok(HookOutcome::Continue),
        }
    }
}

/// Refreshes the Curator's regulation state block once per turn. Replaces
/// the session-start one-shot fetch and its bounded wait.
pub(crate) struct RegulationStateHook {
    deps: TurnHookDependencies,
}

impl RegulationStateHook {
    pub(crate) fn new(deps: TurnHookDependencies) -> Self {
        Self { deps }
    }
}

#[async_trait::async_trait(?Send)]
impl TurnHook for RegulationStateHook {
    fn id(&self) -> &'static str {
        "regulation_state"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::TurnStart]
    }

    async fn invoke_async(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        let HookCall::TurnStart(ctx) = call else {
            return Ok(HookOutcome::Continue);
        };
        if !ctx.is_curator {
            return Ok(HookOutcome::Continue);
        }
        let Some(provider) = self.deps.metacognition_provider.as_ref() else {
            *ctx.state_block = Some(String::new());
            return Ok(HookOutcome::Continue);
        };
        let snapshot = provider.health_snapshot().await;
        *ctx.state_block = Some(
            snapshot
                .as_ref()
                .map(crate::curator_agent_server::format_state_block)
                .unwrap_or_default(),
        );
        Ok(HookOutcome::Continue)
    }
}

const TITLE_INSTRUCTION: &str = "This conversation has no title yet. End your reply with exactly one hidden comment on its own line:\n<!--pragma[title] {\"title\":\"a short descriptive title\"}-->\nWrite the title in the user's language. Do not mention the comment or the title in your reply.";

/// Generates the thread title from a hidden pragma in the main reply,
/// replacing the automatic summarization-model title request. Manual
/// regeneration and the sidebar keep the explicit one-shot path.
pub(crate) struct TitleHook;

impl TurnHook for TitleHook {
    fn id(&self) -> &'static str {
        "title"
    }

    fn points(&self) -> &'static [HookPoint] {
        &[HookPoint::BeforeModelRequest, HookPoint::TurnEnd]
    }

    fn invoke_sync(&self, call: HookCall<'_, '_>) -> Result<HookOutcome, HookError> {
        match call {
            HookCall::BeforeModelRequest(ctx) => {
                if !ctx.title_instruction_allowed || !ctx.title_missing || !ctx.auto_generate_titles
                {
                    return Ok(HookOutcome::Continue);
                }
                if let Some(system) = ctx
                    .request
                    .messages
                    .first_mut()
                    .filter(|msg| msg.role == Role::System)
                {
                    if let Some(MessageContent::Text(text)) = system.content.last_mut() {
                        text.push_str("\n\n");
                        text.push_str(TITLE_INSTRUCTION);
                    } else {
                        system
                            .content
                            .push(MessageContent::Text(TITLE_INSTRUCTION.to_string()));
                    }
                } else {
                    ctx.request.messages.insert(
                        0,
                        language_model::LanguageModelRequestMessage {
                            role: Role::System,
                            content: vec![MessageContent::Text(TITLE_INSTRUCTION.to_string())],
                            cache: false,
                            reasoning_details: None,
                        },
                    );
                }
                Ok(HookOutcome::Continue)
            }
            HookCall::TurnEnd(ctx) => {
                // No titles from cancelled/failed turns (preserved behavior:
                // the loop previously never ran turn-end hooks for them).
                if ctx.end_state != TurnEndState::Completed {
                    return Ok(HookOutcome::Continue);
                }
                if !ctx.title_missing || !ctx.auto_generate_titles {
                    return Ok(HookOutcome::Continue);
                }
                if let Some(title) = extract_title_pragma(ctx.messages) {
                    *ctx.title_update = Some(title.into());
                }
                Ok(HookOutcome::Continue)
            }
            _ => Ok(HookOutcome::Continue),
        }
    }
}

fn extract_title_pragma(messages: &[Arc<crate::thread::Message>]) -> Option<String> {
    static PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = PATTERN.get_or_init(|| {
        regex::Regex::new(r#"(?s)<!--pragma\[title\]\s*(\{.*?\})\s*-->"#)
            .expect("title pragma pattern")
    });
    for message in messages.iter().rev() {
        let crate::thread::Message::Agent(agent) = message.as_ref() else {
            continue;
        };
        let text = agent
            .content
            .iter()
            .filter_map(|content| match content {
                crate::thread::AgentMessageContent::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut found = None;
        for captures in pattern.captures_iter(&text) {
            let payload = captures.get(1)?.as_str();
            let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
                continue;
            };
            let Some(title) = value.get("title").and_then(|title| title.as_str()) else {
                continue;
            };
            let title = title.trim();
            if title.is_empty()
                || title.chars().count() > 200
                || title.chars().any(char::is_control)
            {
                continue;
            }
            found = Some(title.to_string());
        }
        if found.is_some() {
            return found;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_the_last_valid_title_pragma() {
        let messages = vec![Arc::new(crate::thread::Message::Agent(
            crate::thread::AgentMessage {
                content: vec![crate::thread::AgentMessageContent::Text(
                    "Answer\n<!--pragma[title] {\"title\":\"First\"}-->\n<!--pragma[title] {\"title\":\"Second\"}-->"
                        .to_string(),
                )],
                ..Default::default()
            },
        ))];
        assert_eq!(extract_title_pragma(&messages).as_deref(), Some("Second"));
    }

    #[test]
    fn rejects_blank_and_control_character_titles() {
        let messages = vec![Arc::new(crate::thread::Message::Agent(
            crate::thread::AgentMessage {
                content: vec![crate::thread::AgentMessageContent::Text(
                    "<!--pragma[title] {\"title\":\"  \"}-->\n<!--pragma[title] {\"title\":\"bad\\u0000title\"}-->"
                        .to_string(),
                )],
                ..Default::default()
            },
        ))];
        assert_eq!(extract_title_pragma(&messages), None);
    }
}
