//! Turn-loop legs: the policy blocks that drive one agent-to-model turn,
//! extracted from `Thread::run_turn_internal` one leg at a time.
//!
//! SakanaCode loop-composition reference model (design authority, operator
//! ruling 2026-12-14; `kask/docs/research/sakanacode-loop-composition-reference-model.md`):
//! the tiny driver calls named legs on a concrete deep host — the builtin
//! engine takes `Arc<Session>` directly, with no trait. zed-kask conforms:
//! each leg is a named, directly-testable function over the concrete
//! `WeakEntity<Thread>` host. Behavior is unchanged — the loop calls the
//! legs in the same order with the same arguments (structure-only
//! extraction; the existing loop tests pass with unchanged assertions).

use acp_thread::{ClientUserMessageId, RequestProvenance};
use agent_client_protocol::v2::schema as acp_v2;
use anyhow::{Result, anyhow};
use chrono::Utc;
use futures::stream::{self, FuturesUnordered};
use futures::{FutureExt, StreamExt};
use gpui::{AsyncApp, SharedString, Task, WeakEntity};
use language_model::{
    CompletionIntent, LanguageModel, LanguageModelCompletionError, LanguageModelCompletionEvent,
    LanguageModelProvider, LanguageModelRegistry, LanguageModelRequest,
    LanguageModelRequestMessage, LanguageModelToolResult, MessageContent, ProviderErrorCategory,
    Role,
};
use std::ops::ControlFlow;
use std::sync::Arc;

use crate::Thread;
use crate::thread::{
    CompletionError, NoModelConfiguredError, PrivateModelUnavailableError, PrivateRoutingError,
    PromptId, PromptTooLargeRescue, ThreadEventStream, is_admitted_private_model,
    is_local_provider_endpoint, is_private_leg_model, uses_compact_profile,
};

/// The pre-loop gates for a durable-delegation turn: the execution must be
/// live, the turn-request budget must admit this turn, and the wall-clock
/// budget must not already be exhausted. `Err` aborts the turn before any
/// model request is built.
pub(crate) async fn preflight_delegation(
    this: &WeakEntity<Thread>,
    cx: &mut AsyncApp,
) -> Result<()> {
    if let Some(runtime) = this.read_with(cx, |this, _| this.kask.delegation_runtime_snapshot())? {
        if runtime.execution.state != crate::delegation_ledger::DelegationExecutionState::Executing
        {
            return Err(anyhow!(
                "durable delegation is {}; no turn was started",
                runtime.execution.state.as_str()
            ));
        }
        let database = cx
            .update(|cx| crate::db::ThreadsDatabase::connect(cx))
            .await
            .map_err(|error| anyhow!(error.to_string()))?;
        match database
            .begin_delegation_turn(
                runtime.execution.execution_key.clone(),
                runtime.limits().max_turn_requests,
                Utc::now(),
            )
            .await
            .map_err(|error| anyhow!(error.to_string()))?
        {
            crate::delegation_ledger::DelegationTurnStart::Started { execution } => {
                this.update(cx, |this, _| {
                    if let Some(runtime) = this.kask.delegation_runtime_mut().as_mut() {
                        runtime.execution = execution;
                    }
                })?;
            }
            crate::delegation_ledger::DelegationTurnStart::BudgetExhausted {
                execution,
                reason,
            } => {
                this.update(cx, |this, _| {
                    if let Some(runtime) = this.kask.delegation_runtime_mut().as_mut() {
                        runtime.execution = execution;
                    }
                })?;
                return Err(anyhow!(reason));
            }
            crate::delegation_ledger::DelegationTurnStart::Inactive { reason, .. } => {
                return Err(anyhow!(reason));
            }
        }
    }
    if let Some(runtime) = this.read_with(cx, |this, _| this.kask.delegation_runtime_snapshot())?
        && runtime.wall_clock_remaining_ms(Utc::now()) == Some(0)
    {
        let reason = format!(
            "wall-clock budget exhausted ({} ms)",
            runtime.limits().max_wall_clock_ms
        );
        let mut runtime = runtime;
        runtime.mark_terminal(
            crate::delegation_ledger::DelegationExecutionState::BudgetExhausted,
            reason.clone(),
        );
        let execution_key = runtime.execution.execution_key.clone();
        this.update(cx, |this, _| {
            this.kask.set_delegation_runtime(runtime);
        })?;
        let database = cx
            .update(|cx| crate::db::ThreadsDatabase::connect(cx))
            .await
            .map_err(|error| anyhow!(error.to_string()))?;
        let _ = database
            .mark_delegation_budget_exhausted(execution_key, reason, Utc::now())
            .await;
        return Err(anyhow!(
            "durable delegation wall-clock budget exhausted; no turn was started"
        ));
    }
    Ok(())
}

/// How the loop proceeds after a leg returns.
pub(crate) enum LoopFlow {
    /// Proceed to the next stage of this iteration.
    Proceed,
    /// Restart the loop iteration (a retry backed off inside the leg).
    ContinueIteration,
    /// End the turn normally.
    EndTurn,
}

/// The compaction leg: run auto-compaction when the context crosses the
/// threshold, with the retry/telemetry choreography. A cancelled compaction
/// ends the turn; a backoff-then-retry restarts the iteration; an
/// unrecoverable failure fails the turn with the telemetry recorded.
pub(crate) async fn compact_if_needed(
    this: &WeakEntity<Thread>,
    event_stream: &ThreadEventStream,
    prompt_id: &PromptId,
    cancellation_rx: &mut watch::Receiver<bool>,
    attempt: &mut u8,
    cx: &mut AsyncApp,
) -> Result<LoopFlow> {
    match Thread::perform_compaction_if_needed(this, event_stream, cancellation_rx.clone(), cx)
        .await
    {
        // On success the telemetry event is deferred until the
        // completion below reports usage, so we can record an
        // accurate post-compaction context size (see
        // `handle_completion_event`).
        Ok(ControlFlow::Continue(())) => Ok(LoopFlow::Proceed),
        Ok(ControlFlow::Break(())) => {
            this.update(cx, |this, _| {
                if &this.prompt_id == prompt_id {
                    this.emit_compaction_telemetry_outcome("canceled", None);
                }
            })?;
            Ok(LoopFlow::EndTurn)
        }
        Err(error) => {
            log::error!("Compaction failed: {}", error);
            let error_message = error.to_string();
            match error.downcast::<LanguageModelCompletionError>() {
                Ok(error) => {
                    *attempt += 1;
                    match Thread::retry_completion_error(
                        this,
                        event_stream,
                        cancellation_rx,
                        error,
                        *attempt,
                        cx,
                    )
                    .await
                    {
                        Ok(ControlFlow::Break(())) => {
                            this.update(cx, |this, _| {
                                if &this.prompt_id == prompt_id {
                                    this.emit_compaction_telemetry_outcome("canceled", None);
                                }
                            })?;
                            Ok(LoopFlow::EndTurn)
                        }
                        Ok(ControlFlow::Continue(())) => {
                            this.update(cx, |this, _| {
                                if let Some(telemetry) = this.pending_compaction_telemetry.as_mut()
                                {
                                    telemetry.retries += 1;
                                }
                            })?;
                            Ok(LoopFlow::ContinueIteration)
                        }
                        Err(retry_error) => {
                            this.update(cx, |this, _| {
                                this.emit_compaction_telemetry_outcome(
                                    "failed",
                                    Some(error_message),
                                )
                            })?;
                            Err(retry_error.context("Automatic context compaction failed"))
                        }
                    }
                }
                Err(error) => {
                    this.update(cx, |this, _| {
                        this.emit_compaction_telemetry_outcome("failed", Some(error_message))
                    })?;
                    Err(error.context("Automatic context compaction failed"))
                }
            }
        }
    }
}

/// Resolve the iteration's model (the refusal fallback when set), enforce the
/// D100 private-inference request gate, refresh the turn's tools, and build
/// the completion request. Runs every iteration so mid-turn model/tool
/// changes take effect between tool-call rounds.
pub(crate) fn resolve_model_and_request(
    this: &WeakEntity<Thread>,
    intent: CompletionIntent,
    refusal_fallback_model: &Option<LanguageModel>,
    cx: &mut AsyncApp,
) -> Result<(
    LanguageModel,
    Result<Arc<dyn LanguageModelProvider>, LanguageModelCompletionError>,
    LanguageModelRequest,
)> {
    // Re-read the model and refresh tools on each iteration so that
    // mid-turn changes (e.g. the user switches model, toggles tools,
    // or changes profile) take effect between tool-call rounds.
    // If a refusal fallback is active, use that model instead.
    let (model, provider, request) = this.update(cx, |this, cx| {
        let candidate = refusal_fallback_model
            .clone()
            .or_else(|| this.model().cloned());
        // zed-kask: D100 (Seam A) — the request gate: the last
        // enforcement point before a provider request leaves the
        // thread. A marked thread dispatches only to a local
        // model; with none selected the turn fails typed
        // (`PrivateModelUnavailableError`) — never a public
        // default. The refused-model arm is defense-in-depth: the
        // storage gates and the mark-time clear make a held public
        // model unreachable through public API; it stays so a
        // bypass (a future resolution path, a hand-edited blob)
        // fails closed here instead of dispatching. Pinned by
        // `private_thread_turn_fails_typed_with_no_public_dispatch`.
        let model = match (this.kask.is_private_inference(), candidate) {
            (true, Some(model))
                if !is_private_leg_model(&model)
                    || !is_local_provider_endpoint(&model.provider_id.0, cx) =>
            {
                return Err(anyhow!(PrivateRoutingError {
                    provider_id: model.provider_id.0.into(),
                    model_id: model.id.0.into(),
                }));
            }
            (true, None) => {
                return Err(anyhow!(PrivateModelUnavailableError));
            }
            (_, Some(model)) => model,
            (_, None) => return Err(anyhow!(NoModelConfiguredError)),
        };
        let provider = LanguageModelRegistry::read_global(cx).provider_for_model(&model);
        this.refresh_turn_tools(cx);
        let request = this.build_completion_request(intent, cx)?;
        this.current_request_token_usage = language_model::TokenUsage::default();
        this.kask.reset_truncation_flag(); // zed-kask: D25
        // zed-kask: false-halt fix (card bd7dbf68)
        this.kask.reset_batch_interruption_flag();
        anyhow::Ok((model, provider, request))
    })??;
    Ok((model, provider, request))
}

/// The injection leg: explicit private-memory persistence (before generation,
/// with the verified outcome surfaced in provenance and the prompt), request
/// provenance recording, and the turn-boundary context hooks (memory
/// retrieval, instrument affordance, title instruction) with IFC marks.
pub(crate) async fn inject_request_context(
    this: &WeakEntity<Thread>,
    event_stream: &ThreadEventStream,
    user_message_id: Option<&ClientUserMessageId>,
    intent: CompletionIntent,
    model: &LanguageModel,
    request: &mut LanguageModelRequest,
    explicit_memory_handled: &mut bool,
    turn_memory_status: &mut Option<SharedString>,
    explicit_memory_system_note: &mut Option<String>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let (private_context, thread_id_for_turn, memory_isolated, latest_user_typed_text) = this
        .read_with(cx, |this, _| {
            let typed_text = this
                .messages
                .iter()
                .rev()
                .find_map(|m| match m.as_ref() {
                    crate::thread::Message::User(user_msg) => {
                        let mut parts = Vec::new();
                        for piece in user_msg.content.iter() {
                            if let crate::thread::UserMessageContent::Text(text) = piece {
                                parts.push(text.as_str());
                            }
                        }
                        Some(parts.join("\n"))
                    }
                    _ => None,
                })
                .unwrap_or_default();
            (
                this.kask.is_private_inference(),
                this.id.to_string(),
                this.memory_isolated,
                typed_text,
            )
        })?;

    // Explicit private-memory persistence: when a locked thread's user
    // prompt explicitly asks to remember a preference or note, write it
    // synchronously into `curator-private.db` BEFORE generation and
    // surface the verified success/failure outcome in both UI
    // provenance and the prompt context. Isolated workers (`memory_isolated`)
    // never write memory, and only typed user text (never attached/mentioned
    // file content) is inspected.
    if private_context
        && !memory_isolated
        && !*explicit_memory_handled
        && intent == CompletionIntent::UserPrompt
    {
        *explicit_memory_handled = true;
        if let Some(memory_note) =
            crate::tool_input_validation::extract_explicit_memory_request(&latest_user_typed_text)
        {
            let write_outcome = match crate::memory_port() {
                Some(port) => {
                    port.store_private_memory(&thread_id_for_turn, &memory_note)
                        .await
                }
                None => Err(
                    "memory port is not initialized — could not write to curator-private.db"
                        .to_string(),
                ),
            };
            match write_outcome {
                Ok(()) => {
                    *turn_memory_status = Some("private_memory=saved (curator-private.db)".into());
                    *explicit_memory_system_note = Some(format!(
                        "[Private memory write status: SUCCESS — saved to curator-private.db: {:?}. Confirm clearly to the user that this preference was saved to private memory.]",
                        memory_note
                    ));
                }
                Err(err) => {
                    *turn_memory_status = Some(format!("private_memory=failed ({err})").into());
                    *explicit_memory_system_note = Some(format!(
                        "[Private memory write status: FAILED — could not write to curator-private.db: {err}. Inform the user clearly that saving to private memory failed; do not claim it was saved.]"
                    ));
                }
            }
        }
    }

    let provenance = RequestProvenance {
        provider: model.provider_id().0,
        model: model.id().0,
        private: private_context,
        memory_status: turn_memory_status.clone(),
    };
    this.update(cx, |this, _| {
        this.kask
            .record_request_provenance(user_message_id, provenance.clone());
    })?;
    event_stream.send_provenance(&provenance);

    let compact_profile = this
        .read_with(cx, |_, cx| uses_compact_profile(model, cx))
        .unwrap_or(false);

    if let Some(status_note) = explicit_memory_system_note.as_ref() {
        let insert_at = usize::from(!request.messages.is_empty());
        request.messages.insert(
            insert_at,
            LanguageModelRequestMessage {
                role: Role::System,
                content: vec![MessageContent::Text(status_note.clone())],
                cache: false,
                reasoning_details: None,
            },
        );
    }

    // Turn-boundary hooks: memory retrieval, instrument affordance, and
    // title instruction. Retrieval hooks append to `injected_messages`;
    // the caller applies IFC marks and splices them into the request.
    let mut injected_messages = Thread::run_model_request_hooks(
        this,
        request,
        intent,
        &thread_id_for_turn,
        private_context,
        compact_profile,
        memory_isolated,
        cx,
    )
    .await?;
    if !injected_messages.is_empty() {
        // S1 FR-4: the injector supplies per-message provenance.
        // Curator knowledge is trusted local; raw episodic turns and
        // federated/external corpus passages are untrusted. The
        // absence placeholder is not a passage.
        let has_memory_passage = injected_messages.iter().any(|msg| {
            !msg.message
                .string_contents()
                .starts_with("No relevant memory found for this query.")
        });
        let prototype = this
            .read_with(cx, |this, _| this.kask.ifc_provenance_prototype())
            .unwrap_or(false);
        if prototype {
            // N1: the injector's per-message marks decide both
            // visibility and taint. Curator knowledge stays visible;
            // raw episodic turns and external corpus passages are
            // hidden and taint the turn.
            this.update(cx, |this, _| {
                this.kask
                    .ifc_sanitize_memory_messages(&mut injected_messages);
            })?;
        } else if has_memory_passage {
            // Production observe path (prototype off): keep the
            // ratified turn-level memory taint unchanged.
            let thread_id = thread_id_for_turn.clone();
            this.update(cx, |this, _| {
                this.kask.ifc_taint_memory_recall(thread_id);
            })?;
        }
        let insert_at = usize::from(!request.messages.is_empty());
        request.messages.splice(
            insert_at..insert_at,
            injected_messages.into_iter().map(|msg| msg.message),
        );
        log::debug!("Injected {} context messages", request.messages.len() - 1);
    }
    Ok(())
}

/// The refusal-fallback leg: when the model refused, resolve the configured
/// fallback model (private-leg safe), switch the thread to it, and report the
/// retry. Returns `Ok(())` when the fallback was applied — the loop continues
/// with it; `Err(refusal)` when no fallback is available — the turn fails.
pub(crate) async fn handle_refusal_fallback(
    this: &WeakEntity<Thread>,
    event_stream: &ThreadEventStream,
    refusal_error: anyhow::Error,
    refusal_fallback_model: &mut Option<LanguageModel>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let maybe_fallback = this.update(cx, |this, cx| -> Option<LanguageModel> {
        let current_model = refusal_fallback_model.as_ref().or(this.model())?;
        let fallback_id = match current_model.refusal_fallback_model_id() {
            Some(id) => id,
            None => {
                log::info!(
                    "Refusal fallback: no fallback configured for model {} (provider {})",
                    current_model.id().0,
                    current_model.provider_id()
                );
                return None;
            }
        };
        let provider_id = current_model.provider_id();
        let found = LanguageModelRegistry::global(cx)
            .read(cx)
            .available_models(cx)
            .find(|m| {
                m.provider_id() == provider_id
                    && m.id().0.as_ref() == fallback_id
                    && (!this.kask.is_private_inference()
                        || (is_private_leg_model(m)
                            && is_local_provider_endpoint(&m.provider_id.0, cx)))
            });
        if found.is_none() {
            log::info!(
                "Refusal fallback: fallback model {}/{} not found in available models",
                provider_id,
                fallback_id
            );
        }
        found
    })?;

    let Some(fallback) = maybe_fallback else {
        log::info!("Request refused with no fallback model available");
        return Err(refusal_error);
    };
    log::info!("Refusal fallback: retrying with {}", fallback.id().0);
    let fallback_name = fallback.name().0;
    this.update(cx, |this, cx| {
        this.pending_message = None;
        this.set_model(fallback.clone(), cx);
    })?;
    event_stream.send_retry(acp_thread::RetryStatus {
        last_error: "Safety filter triggered".into(),
        attempt: 1,
        max_attempts: 1,
        started_at: std::time::Instant::now(),
        duration: std::time::Duration::MAX,
        meta: Some(acp_thread::meta_with_refusal_fallback(&fallback_name)),
    });
    *refusal_fallback_model = Some(fallback);
    Ok(())
}

/// The error-path leg: the one-per-turn PromptTooLarge rescue (a forced
/// compaction changes the request), the shared retry-with-backoff, and the
/// `Resume` message when the failed request left no tool results. A rescued
/// compaction or a backed-off retry restarts the iteration
/// (`ContinueIteration`); a cancellation during the retry ends the turn
/// (`EndTurn`); a retry-exhausted error fails the turn (`Err`).
pub(crate) async fn handle_request_error(
    this: &WeakEntity<Thread>,
    event_stream: &ThreadEventStream,
    error: LanguageModelCompletionError,
    cancellation_rx: &mut watch::Receiver<bool>,
    attempt: &mut u8,
    prompt_too_large_rescue_used: &mut bool,
    intent: &mut CompletionIntent,
    cx: &mut AsyncApp,
) -> Result<LoopFlow> {
    // zed-kask: D8 — a PromptTooLarge rejection is permanent for
    // the request but recoverable for the thread: one forced
    // compaction changes the request. Bounded to one rescue per
    // turn; a second rejection after a rescue falls through to
    // the normal (fatal) error path.
    let prompt_too_large = matches!(
        &error,
        LanguageModelCompletionError::ProviderRejection {
            category: ProviderErrorCategory::PromptTooLarge { .. },
            ..
        }
    );
    // The rejection's reported input-token count (when the
    // provider parses it into the error) is the exact calibration
    // datum for the rescue compaction's planning.
    let reported_input_tokens = match &error {
        LanguageModelCompletionError::ProviderRejection {
            category: ProviderErrorCategory::PromptTooLarge { tokens },
            ..
        } => *tokens,
        _ => None,
    };
    if prompt_too_large && !*prompt_too_large_rescue_used {
        *prompt_too_large_rescue_used = true;
        match Thread::perform_prompt_too_large_rescue(
            this,
            event_stream,
            cancellation_rx.clone(),
            reported_input_tokens,
            cx,
        )
        .await
        {
            Ok(PromptTooLargeRescue::Compacted) => {
                *attempt += 1;
                return Ok(LoopFlow::ContinueIteration);
            }
            Ok(PromptTooLargeRescue::Cancelled) => return Ok(LoopFlow::EndTurn),
            Ok(PromptTooLargeRescue::NotApplicable) => {}
            Err(rescue_error) => {
                log::error!("PromptTooLarge rescue compaction failed: {rescue_error}");
            }
        }
    }
    *attempt += 1;
    match Thread::retry_completion_error(this, event_stream, cancellation_rx, error, *attempt, cx)
        .await?
    {
        ControlFlow::Break(_) => return Ok(LoopFlow::EndTurn),
        ControlFlow::Continue(_) => {}
    }
    if *cancellation_rx.borrow() {
        return Ok(LoopFlow::EndTurn);
    }
    this.update(cx, |this, _cx| {
        if let Some(crate::thread::Message::Agent(message)) = this.last_message() {
            if message.tool_results.is_empty() {
                *intent = CompletionIntent::UserPrompt;
                this.messages.push(Arc::new(crate::thread::Message::Resume));
            }
        }
    })?;
    Ok(LoopFlow::Proceed)
}

/// The outcome of the stream leg: the in-flight and completed tool results,
/// the terminal stream error (if any), the refusal (routed to the fallback
/// leg), and whether the turn was cancelled mid-stream.
pub(crate) struct StreamOutcome {
    pub(crate) tool_results: stream::FuturesUnordered<Task<(usize, LanguageModelToolResult)>>,
    pub(crate) early_tool_results: Vec<(usize, LanguageModelToolResult)>,
    pub(crate) error: Option<LanguageModelCompletionError>,
    pub(crate) refusal_error: Option<anyhow::Error>,
    pub(crate) cancelled: bool,
}

/// Whether a completion event carries user-visible output (text, reasoning,
/// or a tool call). Metadata events (Started/Queued/Stop/Usage/etc.) do not
/// count: a stream that produces only metadata is an empty completion.
fn is_output_event(event: &LanguageModelCompletionEvent) -> bool {
    matches!(
        event,
        LanguageModelCompletionEvent::Text(_)
            | LanguageModelCompletionEvent::Thinking { .. }
            | LanguageModelCompletionEvent::RedactedThinking { .. }
            | LanguageModelCompletionEvent::ToolUse(_)
            | LanguageModelCompletionEvent::ToolUseJsonParseError { .. }
    )
}

/// The stream leg: race the completion-stream establishment against its
/// timeout, then race stream events against tool results, cancellation, and
/// the idle timer, processing events in batches. Drops the stream (releasing
/// the rate-limit permit) and abandons partial tool inputs when the stream
/// ends early. Behavior unchanged from the inline block it replaces.
pub(crate) async fn stream_completion_events(
    this: &WeakEntity<Thread>,
    event_stream: &ThreadEventStream,
    prompt_id: &PromptId,
    cancellation_rx: &mut watch::Receiver<bool>,
    model: &LanguageModel,
    provider: Result<Arc<dyn LanguageModelProvider>, LanguageModelCompletionError>,
    request: LanguageModelRequest,
    is_tool_result_continuation: bool,
    cx: &mut AsyncApp,
) -> Result<StreamOutcome> {
    let timeouts = crate::thread::completion_stream_timeouts(&model);
    let mut cancelled = false;
    let events = match provider {
        Ok(provider) => {
            let establish_fut = provider.stream_completion(&model, request, cx).fuse();
            let establish_timer = cx.background_executor().timer(timeouts.establish).fuse();
            futures::pin_mut!(establish_fut, establish_timer);
            loop {
                futures::select_biased! {
                    _ = cancellation_rx.changed().fuse() => {
                        if *cancellation_rx.borrow() {
                            cancelled = true;
                            break Err(LanguageModelCompletionError::Other(anyhow!(
                                "cancelled"
                            )));
                        }
                    }
                    result = establish_fut => break result,
                    _ = establish_timer => {
                        log::warn!(
                            target: "agent.thread",
                            "Completion stream establishment timed out after {}s for {} ({})",
                            timeouts.establish.as_secs(),
                            model.provider_name().0,
                            model.id().0,
                        );
                        break Err(LanguageModelCompletionError::ProviderRejection {
                            provider: model.provider_name(),
                            status: Some(http_client::StatusCode::GATEWAY_TIMEOUT),
                            code: Some("completion_establish_timeout".to_string()),
                            message: format!(
                                "{} did not respond within {}s while starting completion for {}",
                                model.provider_name().0,
                                timeouts.establish.as_secs(),
                                model.id().0,
                            ),
                            retry_after: None,
                            category: ProviderErrorCategory::Timeout,
                        });
                    }
                }
            }
        }
        Err(error) => Err(error),
    };
    let (mut events, mut error) = if cancelled {
        (stream::empty().boxed().fuse(), None)
    } else {
        match events {
            Ok(events) => (events.fuse(), None),
            Err(err) => (stream::empty().boxed().fuse(), Some(err)),
        }
    };
    let mut tool_results: FuturesUnordered<Task<(usize, LanguageModelToolResult)>> =
        FuturesUnordered::new();
    let mut early_tool_results: Vec<(usize, LanguageModelToolResult)> = Vec::new();
    let mut refusal_error = None;
    let mut received_any_event = false;
    let mut received_terminal_stop = false;
    let mut received_output = false;
    let mut idle_timer = cx.background_executor().timer(timeouts.first_event).fuse();
    if !cancelled && error.is_none() {
        loop {
            // Race between getting the first event, tool completion, cancellation, and stream idle timeout.
            let first_event = futures::select_biased! {
                _ = cancellation_rx.changed().fuse() => {
                    if *cancellation_rx.borrow() {
                        cancelled = true;
                        break;
                    }
                    continue;
                }
                event = events.next().fuse() => event,
                tool_result = futures::StreamExt::select_next_some(&mut tool_results) => {
                    let (owning_message_ix, tool_result) = tool_result;
                    let is_error = tool_result.is_error;
                    let failing_tool_name = tool_result.tool_name.clone();
                    let failing_tool_use_id = tool_result.tool_use_id.clone();
                    let is_still_streaming = this
                        .read_with(cx, |this, _cx| {
                            this.running_turn
                                .as_ref()
                                .and_then(|turn| turn.streaming_tool_inputs.get(&tool_result.tool_use_id))
                                .map_or(false, |inputs| !inputs.has_received_final())
                        })
                        .unwrap_or(false);

                    early_tool_results.push((owning_message_ix, tool_result));

                    // Only break if the tool errored and we are still
                    // streaming the input of the tool. If the tool errored
                    // but we are no longer streaming its input (i.e. there
                    // are parallel tool calls) we want to continue
                    // processing those tool inputs.
                    //
                    // zed-kask: false-halt fix (card bd7dbf68) — this break
                    // abandons any tool calls the model was still emitting
                    // (never-started siblings in the pending message). Mark
                    // the batch interrupted so `flush_pending_message`
                    // reports them as interrupted-by-sibling-failure
                    // instead of falsely as canceled by the user. The turn
                    // continues (drain-and-continue): the failing result and
                    // the interruption message are delivered to the model in
                    // a continuation request so it can re-issue the
                    // abandoned call — this is not a turn end, so no stop
                    // reason is sent; the warn is the operator-visible label
                    // (the D43 `max_tokens_turn_end_warning` precedent: a
                    // stop with no visible signal reads as a silent halt).
                    if is_error && is_still_streaming {
                        let thread_id = this
                            .read_with(cx, |thread, _| thread.id().to_string())
                            .unwrap_or_default();
                        log::warn!(
                            target: "agent.thread",
                            "[thread {thread_id}] Parallel tool batch interrupted: tool '{}' failed while its (or a sibling's) input was still streaming; never-started sibling calls are reported as interrupted (not user-canceled) and the turn continues so the model can re-issue them",
                            failing_tool_name
                        );
                        this.update(cx, |this, _| {
                            this.kask.on_tool_failure_interrupted_batch();
                            if let Some(running_turn) = this.running_turn.as_mut() {
                                running_turn
                                    .interrupt_streaming_siblings(&failing_tool_use_id);
                            }
                        })
                        .ok();
                        break;
                    }
                    continue;
                }
                _ = &mut idle_timer => {
                    let (limit, phase) = if received_any_event {
                        (timeouts.idle, "between stream chunks")
                    } else {
                        (timeouts.first_event, "waiting for first stream chunk")
                    };
                    log::warn!(
                        target: "agent.thread",
                        "Completion stream stalled after {}s {} for {} ({})",
                        limit.as_secs(),
                        phase,
                        model.provider_name().0,
                        model.id().0,
                    );
                    error = Some(LanguageModelCompletionError::ProviderRejection {
                        provider: model.provider_name(),
                        status: Some(http_client::StatusCode::GATEWAY_TIMEOUT),
                        code: Some("completion_stream_timeout".to_string()),
                        message: format!(
                            "{} stream stalled ({}s {}) for {}",
                            model.provider_name().0,
                            limit.as_secs(),
                            phase,
                            model.id().0,
                        ),
                        retry_after: None,
                        category: ProviderErrorCategory::Timeout,
                    });
                    break;
                }
            };
            let Some(first_event) = first_event else {
                break;
            };
            if let Ok(event) = &first_event {
                if matches!(event, LanguageModelCompletionEvent::Stop(_)) {
                    received_terminal_stop = true;
                }
                if is_output_event(event) {
                    received_output = true;
                }
            }
            received_any_event = true;
            idle_timer = cx.background_executor().timer(timeouts.idle).fuse();

            // Collect all immediately available events to process as a batch
            let mut batch = vec![first_event];
            while let Some(event) = events.next().now_or_never().flatten() {
                if let Ok(inner) = &event {
                    if matches!(inner, LanguageModelCompletionEvent::Stop(_)) {
                        received_terminal_stop = true;
                    }
                    if is_output_event(inner) {
                        received_output = true;
                    }
                }
                batch.push(event);
            }

            // Process the batch in a single update
            let batch_result = this.update(cx, |this, cx| {
                let mut batch_tool_results = Vec::new();
                let mut batch_error = None;

                for event in batch {
                    log::trace!("Received completion event: {:?}", event);
                    match event {
                        Ok(event) => {
                            match this.handle_completion_event(
                                event,
                                &model.provider_id.0,
                                &model.id.0,
                                event_stream,
                                cancellation_rx.clone(),
                                cx,
                            ) {
                                Ok(Some(task)) => batch_tool_results.push(task),
                                Ok(None) => {}
                                Err(err) => {
                                    batch_error = Some(err);
                                    break;
                                }
                            }
                        }
                        Err(err) => {
                            // zed-kask: D36 — a stream that ends
                            // mid-tool-call is truncation, not
                            // cancellation: mark the completion
                            // truncated (D25) so pending partial tool
                            // input is reported as truncated when the
                            // turn is flushed.
                            if crate::kask_thread_state::KaskThreadState::is_tool_call_truncation(
                                &err,
                            ) {
                                log::warn!(
                                    target: "agent.thread",
                                    "tool-call stream truncated mid-JSON: {err}"
                                );
                                this.kask.on_completion_truncated();
                            }
                            batch_error = Some(err.into());
                            break;
                        }
                    }
                }

                cx.notify();
                (batch_tool_results, batch_error)
            })?;

            tool_results.extend(batch_result.0);
            if let Some(err) = batch_result.1 {
                let is_refusal = err
                    .downcast_ref::<crate::thread::CompletionError>()
                    .is_some_and(|e| matches!(e, CompletionError::Refusal(_)));
                if is_refusal {
                    log::info!("Model refused request; checking for fallback model");
                    refusal_error = Some(err);
                    break;
                }
                error = Some(err.downcast()?);
                break;
            }
        }
    }

    // Drop the stream to release the rate limit permit before tool execution.
    // The stream holds a semaphore guard that limits concurrent requests.
    // Without this, the permit would be held during potentially long-running
    // tool execution, which could cause deadlocks when tools spawn subagents
    // that need their own permits.
    drop(events);

    // Drop streaming tool input senders that never received their final input.
    // This prevents deadlock when the LLM stream ends (e.g. because of an error)
    // before sending a tool use with `is_input_complete: true`.
    let truncated = error
        .as_ref()
        .is_some_and(crate::kask_thread_state::KaskThreadState::is_tool_call_truncation);
    // Whether the stream ended with tool input still incomplete. Captured
    // before the drain below removes the senders. The pending message covers
    // non-streaming tools, whose partial input is stored there directly;
    // streaming tools also leave their unresolved tool use in it. Complete
    // tool calls awaiting execution are not interrupted input.
    let had_incomplete_tool_input = this
        .read_with(cx, |this, _| this.has_incomplete_tool_use())
        .unwrap_or(false);
    this.update(cx, |this, _cx| {
        if &this.prompt_id != prompt_id {
            return;
        }
        if let Some(running_turn) = this.running_turn.as_mut() {
            if running_turn.streaming_tool_inputs.is_empty() {
                return;
            }
            if truncated {
                // D36-1: these calls were started from partial input
                // and the model never finished emitting them. Mark
                // them so their error results do not consume retry
                // budget or skill-failure statistics.
                running_turn.abandon_pending_streaming_tools();
            }
            log::warn!("Dropping partial tool inputs because the stream ended");
            running_turn.streaming_tool_inputs.drain();
        }
    })?;

    // A clean end-of-stream that never delivered a terminal Stop event is not
    // a normal completion: if a tool call's input is still pending, record
    // that the stream ended so it is not misreported as user cancellation.
    // More specific causes (truncation, sibling failure) keep precedence.
    if !cancelled && error.is_none() && !received_terminal_stop && had_incomplete_tool_input {
        this.update(cx, |this, _| this.kask.on_stream_ended())?;
    }

    // A user-prompt stream that completes without any user-visible output is
    // a provider failure, not a normal end turn — even when the provider
    // emitted a terminal Stop(EndTurn) frame with no text or tool calls (e.g.
    // an empty Ollama done frame). Surface it through the retry/error path
    // instead of the silent prompt → silence → nothing signature. A
    // tool-result continuation is exempt: after tools have run, an empty
    // continuation is a legitimate end of the turn.
    if !cancelled
        && error.is_none()
        && refusal_error.is_none()
        && !received_output
        && !is_tool_result_continuation
    {
        error = Some(LanguageModelCompletionError::StreamEndedUnexpectedly {
            provider: model.provider_name(),
        });
    }

    Ok(StreamOutcome {
        tool_results,
        early_tool_results,
        error,
        refusal_error,
        cancelled,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn stream_truncation_sets_the_d25_flag_at_the_stream_error_boundary() {
        // zed-kask: D36 — source-structure pin (the D43
        // turn_failure_surfaces_provider_rejection_detail precedent, with
        // concat!-assembled needles so this test's own source cannot
        // satisfy it): the batch loop's stream-error arm must classify
        // ToolCallTruncated and set the truncation flag before the turn
        // fails, so pending partial tool input reads as truncated, not
        // canceled. Moved with the D36 arm from thread.rs (step 4 leg 7);
        // assertions unchanged, the pinned source is now turn_loop.rs.
        // Step 4 leg 7 moved the arm here from thread.rs; the classifier
        // call is rustfmt-wrapped across lines, so the needle matches the
        // call head (the assembled form cannot appear in this test's own
        // source).
        let arm_marker = concat!("Err(err)", " => {");
        let truncation_call = concat!("is_tool_call_trunc", "ation(");
        let flag_call = concat!("this.kask.on_", "completion_truncated()");
        let fail_call = concat!("batch_error = Some(err", ".into());");
        let source = include_str!("turn_loop.rs");
        let arm = source
            .split(arm_marker)
            .find(|segment: &&str| segment.contains(truncation_call))
            .expect("stream-error arm classifies ToolCallTruncated");
        let arm = &arm[..arm.find("break;").expect("arm breaks the batch loop")];
        assert!(arm.contains(flag_call));
        assert!(arm.contains(fail_call));
    }

    #[test]
    fn tool_result_leg_drains_and_flushes() {
        // Source-structure pin for the tool-result leg: the drain calls
        // process_tool_result for both early and in-flight results, and the
        // flush block marks cancellation vs provider failure before
        // flushing (concat-assembled needles; the assembled forms cannot
        // appear in this test's own source).
        let source = include_str!("turn_loop.rs");
        assert!(source.contains(concat!("Thread::process_tool", "_result(")));
        assert!(source.contains(concat!(
            "while let Some((owning_message_ix",
            ", tool_result))"
        )));
        assert!(source.contains(concat!("this.kask.on_user_", "canceled();")));
        assert!(source.contains(concat!("this.kask.on_provider_stream_", "failed();")));
        assert!(source.contains(concat!("this.flush_pending_", "message(cx);")));
    }
}

/// The tool-result leg: drain the early (pre-stream-end) and in-flight tool
/// results through `process_tool_result`, then flush the pending message with
/// its cancellation or provider-failure marks. Behavior unchanged from the
/// inline block it replaces.
pub(crate) async fn process_tool_results(
    this: &WeakEntity<Thread>,
    event_stream: &ThreadEventStream,
    prompt_id: &PromptId,
    user_message_id: Option<&ClientUserMessageId>,
    mut tool_results: stream::FuturesUnordered<Task<(usize, LanguageModelToolResult)>>,
    early_tool_results: Vec<(usize, LanguageModelToolResult)>,
    cancelled: bool,
    error: Option<&LanguageModelCompletionError>,
    cancellation_rx: &mut watch::Receiver<bool>,
    cx: &mut AsyncApp,
) -> Result<()> {
    for (owning_message_ix, tool_result) in early_tool_results {
        Thread::process_tool_result(
            this,
            event_stream,
            prompt_id,
            user_message_id,
            cx,
            owning_message_ix,
            tool_result,
            cancellation_rx,
        )?;
    }
    while let Some((owning_message_ix, tool_result)) = tool_results.next().await {
        Thread::process_tool_result(
            this,
            event_stream,
            prompt_id,
            user_message_id,
            cx,
            owning_message_ix,
            tool_result,
            cancellation_rx,
        )?;
    }

    let _ = this.update(cx, |this, cx| {
        if this.owns_pending_message(event_stream) {
            if cancelled || *cancellation_rx.borrow() {
                this.kask.on_user_canceled();
            } else if error.is_some() {
                // The provider failed after emitting a partial tool
                // call. Keep any more specific cause already recorded
                // (truncation or sibling failure).
                this.kask.on_provider_stream_failed();
            }
            this.flush_pending_message(cx);
        }
    });
    Ok(())
}

/// The turn driver: the named skeleton of one agent-to-model turn — the
/// loop-top gates (delegation liveness, cancellation, request cap, the D100
/// private-model gate), then the legs in order (preflight, compaction,
/// request build, injection, stream, refusal fallback, tool results, error
/// path), with the end-decision (turn end / steering boundary / next tool
/// round). Moved verbatim from Thread::run_turn_internal (step 4 final
/// wiring; the SakanaCode builtin.rs shape — the driver lives in the
/// turn-loop module over the concrete deep host).
pub(crate) async fn run_turn(
    this: &WeakEntity<Thread>,
    event_stream: &ThreadEventStream,
    prompt_id: &PromptId,
    user_message_id: Option<&ClientUserMessageId>,
    mut cancellation_rx: watch::Receiver<bool>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let mut attempt = 0;
    let mut intent = CompletionIntent::UserPrompt;
    // zed-kask: D8 — a PromptTooLarge rejection is rescued by one forced
    // compaction per turn at most (see `perform_prompt_too_large_rescue`).
    let mut prompt_too_large_rescue_used = false;
    // Set when a refusal fallback occurs so subsequent iterations use the fallback model.
    let mut refusal_fallback_model: Option<LanguageModel> = None;
    let mut explicit_memory_handled = false;
    let mut turn_memory_status: Option<SharedString> = None;
    let mut explicit_memory_system_note: Option<String> = None;
    let mut model_requests = 0;
    let mut completion_attempts = 0usize;
    let mut compaction_continues = 0usize;
    let mut refusal_retries = 0usize;
    let mut error_retries = 0usize;
    let mut tool_result_batches = 0usize;

    // Turn-start hooks: refresh the Curator's regulation state block once
    // per turn, before the request is built.
    Thread::run_turn_start_hooks(this, cx).await?;

    // Pre-loop gates: durable-delegation liveness, per-turn request
    // budget, wall-clock budget (moved to turn_loop::preflight_delegation).
    crate::turn_loop::preflight_delegation(this, cx).await?;

    loop {
        if let Some(runtime) =
            this.read_with(cx, |this, _| this.kask.delegation_runtime_snapshot())?
            && runtime.execution.state
                != crate::delegation_ledger::DelegationExecutionState::Executing
        {
            return Err(anyhow!(
                "durable delegation is {}; the turn was stopped",
                runtime.execution.state.as_str()
            ));
        }
        if *cancellation_rx.borrow() {
            return Ok(());
        }
        if model_requests >= crate::thread::MAX_MODEL_REQUESTS_PER_TURN {
            let thread_id = this
                .read_with(cx, |thread, _| thread.id().to_string())
                .unwrap_or_default();
            log::warn!(
                target: "agent.thread",
                "[thread {thread_id}] Turn stopped after {model_requests} model requests without an end turn (completions={completion_attempts}, tool_batches={tool_result_batches}, compaction_retries={compaction_continues}, refusal_retries={refusal_retries}, error_retries={error_retries})"
            );
            event_stream.send_stop(acp_v2::StopReason::MaxTurnRequests);
            return Ok(());
        }
        model_requests += 1;
        // S111-F02: run the D100 request gate BEFORE `perform_compaction_if_needed`
        // so a private thread with an invalid/non-local model or endpoint
        // never dispatches a compaction request before failing closed.
        this.update(cx, |this, cx| {
            let candidate = refusal_fallback_model
                .clone()
                .or_else(|| this.model().cloned());
            match (this.kask.is_private_inference(), candidate) {
                (true, Some(model)) if !is_admitted_private_model(&model, cx) => {
                    Err(anyhow!(PrivateRoutingError {
                        provider_id: model.provider_id.0.into(),
                        model_id: model.id.0.into(),
                    }))
                }
                (true, None) => Err(anyhow!(PrivateModelUnavailableError)),
                _ => Ok(()),
            }
        })??;
        // Compaction leg (moved to turn_loop::compact_if_needed):
        // threshold check with retry/telemetry choreography and cancel
        // handling.
        match crate::turn_loop::compact_if_needed(
            this,
            event_stream,
            prompt_id,
            &mut cancellation_rx,
            &mut attempt,
            cx,
        )
        .await?
        {
            crate::turn_loop::LoopFlow::Proceed => {}
            crate::turn_loop::LoopFlow::ContinueIteration => {
                compaction_continues += 1;
                continue;
            }
            crate::turn_loop::LoopFlow::EndTurn => return Ok(()),
        }

        if *cancellation_rx.borrow() {
            return Ok(());
        }

        // Request-build leg (moved to
        // turn_loop::resolve_model_and_request): model resolution with
        // the refusal fallback, the D100 private request gate, tool
        // refresh, and request build.
        let (model, provider, mut request) =
            crate::turn_loop::resolve_model_and_request(this, intent, &refusal_fallback_model, cx)?;

        // Injection leg (moved to turn_loop::inject_request_context):
        // explicit private-memory write, request provenance, and the
        // turn-boundary context hooks with IFC marks.
        crate::turn_loop::inject_request_context(
            this,
            event_stream,
            user_message_id,
            intent,
            &model,
            &mut request,
            &mut explicit_memory_handled,
            &mut turn_memory_status,
            &mut explicit_memory_system_note,
            cx,
        )
        .await?;

        telemetry::event!(
            "Agent Thread Completion",
            thread_id = this.read_with(cx, |this, _| this.id.to_string())?,
            parent_thread_id = this.read_with(cx, |this, _| this
                .parent_thread_id()
                .map(|id| id.to_string()))?,
            prompt_id = this.read_with(cx, |this, _| this.prompt_id.to_string())?,
            model = model.telemetry_id(),
            model_provider = model.provider_id().to_string(),
            attempt
        );

        log::debug!("Calling model.stream_completion, attempt {}", attempt);
        completion_attempts += 1;

        // Stream leg (moved to turn_loop::stream_completion_events):
        // the establishment race with timeout, the event/tool-result/
        // cancellation/idle race, batch event processing, the stream
        // drop (rate-limit permit release), and partial-input
        // abandonment.
        let crate::turn_loop::StreamOutcome {
            tool_results,
            early_tool_results,
            error,
            refusal_error,
            cancelled,
        } = crate::turn_loop::stream_completion_events(
            this,
            event_stream,
            prompt_id,
            &mut cancellation_rx,
            &model,
            provider,
            request,
            intent == CompletionIntent::ToolResults,
            cx,
        )
        .await?;
        if let Some(refusal_error) = refusal_error {
            // Refusal-fallback leg (moved to
            // turn_loop::handle_refusal_fallback): swap to the
            // configured fallback model and retry, or fail the turn.
            crate::turn_loop::handle_refusal_fallback(
                this,
                event_stream,
                refusal_error,
                &mut refusal_fallback_model,
                cx,
            )
            .await?;
            refusal_retries += 1;
            continue;
        }

        let end_turn = tool_results.is_empty() && early_tool_results.is_empty();
        if !end_turn {
            tool_result_batches += 1;
        }

        // Tool-result leg (moved to turn_loop::process_tool_results):
        // drain the early and in-flight results, then flush the pending
        // message with its cancellation or provider-failure marks.
        crate::turn_loop::process_tool_results(
            this,
            event_stream,
            prompt_id,
            user_message_id,
            tool_results,
            early_tool_results,
            cancelled,
            error.as_ref(),
            &mut cancellation_rx,
            cx,
        )
        .await?;

        if cancelled || *cancellation_rx.borrow() {
            log::debug!("Turn cancelled by user, exiting");
            return Ok(());
        }

        if let Some(error) = error {
            // Error-path leg (moved to turn_loop::handle_request_error):
            // the one-per-turn PromptTooLarge rescue, retry with backoff,
            // and the Resume message for empty tool results.
            match crate::turn_loop::handle_request_error(
                this,
                event_stream,
                error,
                &mut cancellation_rx,
                &mut attempt,
                &mut prompt_too_large_rescue_used,
                &mut intent,
                cx,
            )
            .await?
            {
                crate::turn_loop::LoopFlow::ContinueIteration => {
                    error_retries += 1;
                    continue;
                }
                crate::turn_loop::LoopFlow::EndTurn => return Ok(()),
                crate::turn_loop::LoopFlow::Proceed => {}
            }
        } else if end_turn {
            return Ok(());
        } else {
            let end_at_boundary = this.update(cx, |this, _| this.end_turn_at_next_boundary())?;
            if end_at_boundary {
                log::debug!("Steering message queued, ending turn at message boundary");
                return Ok(());
            }
            intent = CompletionIntent::ToolResults;
            attempt = 0;
        }
    }
}
