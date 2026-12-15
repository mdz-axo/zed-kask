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
use anyhow::{Result, anyhow};
use chrono::Utc;
use gpui::{AsyncApp, SharedString, WeakEntity};
use language_model::{
    CompletionIntent, LanguageModel, LanguageModelCompletionError, LanguageModelProvider,
    LanguageModelRegistry, LanguageModelRequest, LanguageModelRequestMessage, MessageContent,
    ProviderErrorCategory, Role,
};
use std::ops::ControlFlow;
use std::sync::Arc;

use crate::Thread;
use crate::thread::{
    NoModelConfiguredError, PrivateModelUnavailableError, PrivateRoutingError, PromptId,
    PromptTooLargeRescue, ThreadEventStream, is_local_provider_endpoint, is_private_leg_model,
    uses_compact_profile,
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
    let (private_context, thread_id_for_turn, memory_isolated) =
        this.read_with(cx, |this, _| {
            (
                this.kask.is_private_inference(),
                this.id.to_string(),
                this.memory_isolated,
            )
        })?;

    // Explicit private-memory persistence: when a locked thread's user
    // prompt explicitly asks to remember a preference or note, write it
    // synchronously into `curator-private.db` BEFORE generation and
    // surface the verified success/failure outcome in both UI
    // provenance and the prompt context.
    if private_context && !*explicit_memory_handled && intent == CompletionIntent::UserPrompt {
        *explicit_memory_handled = true;
        let latest_user_text = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(|m| m.string_contents())
            .unwrap_or_default();
        if let Some(memory_note) =
            crate::tool_input_validation::extract_explicit_memory_request(&latest_user_text)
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
