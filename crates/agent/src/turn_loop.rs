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

use anyhow::{Result, anyhow};
use chrono::Utc;
use gpui::{AsyncApp, WeakEntity};
use language_model::{
    CompletionIntent, LanguageModel, LanguageModelCompletionError, LanguageModelProvider,
    LanguageModelRegistry, LanguageModelRequest,
};
use std::ops::ControlFlow;
use std::sync::Arc;

use crate::Thread;
use crate::thread::{
    NoModelConfiguredError, PrivateModelUnavailableError, PrivateRoutingError, PromptId,
    ThreadEventStream, is_local_provider_endpoint, is_private_leg_model,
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
