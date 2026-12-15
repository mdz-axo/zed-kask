//! `InferencePort` adapter over zed's `LanguageModel`.
//!
//! Zed's `LanguageModel` streams (`stream_completion() -> BoxStream<CompletionEvent>`).
//! This adapter has two paths:
//! - **Non-streaming** (`generate`): collects the stream into a single `InferenceResult`.
//!   Used by MCP servers and code that needs the complete result.
//! - **Streaming** (`generate_stream`): forwards `InferenceStreamChunk`s as they arrive.
//!   Used by skill execution for live thinking traces.
//!
//! `AsyncApp` is not `Send` (GPUI's `ForegroundExecutor` holds `Rc`-based state),
//! so the bridge uses channels: trait methods send a request to a GPUI-side task
//! that holds the `AsyncApp` and executes the streaming completion. The adapter
//! struct itself only holds channel senders (`Send + Sync`).

use std::sync::Arc;
use std::time::Duration;

use futures_util::{FutureExt, StreamExt};
use gpui::AsyncApp;
use hkask_types::template::LLMParameters;
use hkask_types::{
    ChatMessage, ChatToolDefinition, InferenceError, InferencePort, InferenceResult,
    InferenceStreamChunk, InferenceUsage, StructuredToolCall,
};
use language_model::LanguageModel;
use language_model_core::{
    LanguageModelCompletionError, LanguageModelCompletionEvent, LanguageModelImage,
    LanguageModelRequest, LanguageModelRequestMessage, LanguageModelRequestTool,
    LanguageModelToolChoice, LanguageModelToolUseInput, MessageContent, ProviderErrorCategory,
    Role, StopReason,
};
use tokio::sync::{Semaphore, oneshot};

use crate::inference_resilience::{
    InferenceCircuitPermit, InferenceResilience, InferenceResilienceConfig,
};

/// The app-wide inference port, published by `wire_kask_inference_stack`.
///
/// Consumers that wire BEFORE the inference stack exists — the memory
/// ingest path is the case that matters: `RealMemoryPort` is constructed
/// before `wire_kask_inference_stack` runs, but its per-turn chunk tagging
/// needs inference — read this lazily per turn instead of holding a
/// construction-time handle. The mutex (not a `OnceLock`) is deliberate:
/// the inference stack re-wires when the default model resolves late, and
/// the re-wire must be able to replace the port.
static GLOBAL_INFERENCE_PORT: std::sync::Mutex<Option<std::sync::Arc<dyn InferencePort>>> =
    std::sync::Mutex::new(None);

/// Publish the app-wide inference port. Called by `wire_kask_inference_stack`
/// on every successful (re)wire. Poisoned-lock recovery mirrors
/// `set_inference_timeout_secs` — a poisoned global is recovered via
/// `into_inner`, never silently dropped.
pub fn set_global_inference_port(port: std::sync::Arc<dyn InferencePort>) {
    let mut guard = match GLOBAL_INFERENCE_PORT.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::warn!(
                target: "hkask.inference",
                "GLOBAL_INFERENCE_PORT mutex poisoned — recovering via into_inner"
            );
            poisoned.into_inner()
        }
    };
    *guard = Some(port);
}

/// Clear the app-wide inference port. Production never clears — the port is
/// replaced on re-wire, never removed; this exists so tests that install a
/// stub port can restore the pre-test state and parallel tests never
/// observe a stale stub.
#[cfg(test)]
pub fn clear_global_inference_port() {
    let mut guard = match GLOBAL_INFERENCE_PORT.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::warn!(
                target: "hkask.inference",
                "GLOBAL_INFERENCE_PORT mutex poisoned — recovering via into_inner"
            );
            poisoned.into_inner()
        }
    };
    *guard = None;
}

/// Read the app-wide inference port, if the inference stack has wired one.
/// Returns a clone of the `Arc` — the caller holds it only for the duration
/// of its request.
pub fn global_inference_port() -> Option<std::sync::Arc<dyn InferencePort>> {
    #[cfg(test)]
    {
        // D61-style scoped override: a test-thread port wins over the
        // process global (see `set_scoped_inference_port`). Production
        // builds compile this leg away entirely.
        let scoped = SCOPED_INFERENCE_PORT.with(|slot| slot.borrow().clone());
        if scoped.is_some() {
            return scoped;
        }
    }
    match GLOBAL_INFERENCE_PORT.lock() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => {
            tracing::warn!(
                target: "hkask.inference",
                "GLOBAL_INFERENCE_PORT mutex poisoned on read — recovering via into_inner"
            );
            poisoned.into_inner().clone()
        }
    }
}

#[cfg(test)]
thread_local! {
    /// D61-style test scoping for the inference port (the memory::ingest
    /// classifier race): a test-thread override read BEFORE the process
    /// global in `global_inference_port`, so parallel tests cannot inherit
    /// each other's recorder ports and a sibling test's install/clear of the
    /// global slot can never land mid-flight on another test's turns.
    /// Production builds never set this slot.
    static SCOPED_INFERENCE_PORT: std::cell::RefCell<
        Option<std::sync::Arc<dyn InferencePort>>,
    > = std::cell::RefCell::new(None);
}

/// RAII restore for [`set_scoped_inference_port`] — dropping clears the
/// thread's slot, panic unwinding included. The `Rc` marker is the D61
/// ownership discipline: the guard cannot move to another thread, so it can
/// never clear another thread's slot.
#[cfg(test)]
pub struct ScopedInferencePortGuard {
    _same_thread: std::rc::Rc<()>,
}

#[cfg(test)]
impl Drop for ScopedInferencePortGuard {
    fn drop(&mut self) {
        SCOPED_INFERENCE_PORT.with(|slot| *slot.borrow_mut() = None);
    }
}

/// Install a test-thread-scoped inference port — the D61 scoped-override
/// pattern at the bridge's inference seam. Tests that record or capture
/// inference calls install through this, NOT the process-global slot: the
/// scoped port is invisible to parallel tests on other threads, the
/// process global stays untouched for production wiring, and a rogue test
/// writing the global cannot disturb a scoped test either. The returned
/// guard restores the slot on drop.
#[cfg(test)]
pub fn set_scoped_inference_port(
    port: std::sync::Arc<dyn InferencePort>,
) -> ScopedInferencePortGuard {
    SCOPED_INFERENCE_PORT.with(|slot| *slot.borrow_mut() = Some(port));
    ScopedInferencePortGuard {
        _same_thread: std::rc::Rc::new(()),
    }
}

/// Request sent from the tokio side (trait method) to the GPUI side (executor).
struct RequestLifetime {
    _admission: tokio::sync::OwnedSemaphorePermit,
    circuit: InferenceCircuitPermit,
    deadline: Option<RequestDeadline>,
}

/// Per-server inference infrastructure shared by every admission task.
///
/// `run_admission_task` takes this as one value so per-request state
/// (`RequestLifetime`) stays distinct from the server-wide machinery.
struct AdmissionContext<'a> {
    model: &'a Arc<LanguageModel>,
    semaphore: &'a Arc<tokio::sync::Semaphore>,
    in_flight: Arc<std::sync::atomic::AtomicUsize>,
    recent_timeouts: &'a Arc<std::sync::Mutex<Vec<std::time::Instant>>>,
    cx: &'a AsyncApp,
}

struct RequestDeadline {
    expires_at: std::time::Instant,
    executor: gpui::BackgroundExecutor,
    timer: gpui::Task<()>,
}

struct InFlightGuard(Arc<std::sync::atomic::AtomicUsize>);
impl InFlightGuard {
    fn new(counter: Arc<std::sync::atomic::AtomicUsize>) -> Self {
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(counter)
    }
}
impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

struct InferenceRequest {
    lifetime: RequestLifetime,
    request: LanguageModelRequest,
    /// Provider-prefixed model name (e.g. "openrouter/z-ai/glm-5.2").
    /// When `Some`, the receiver resolves the model from
    /// `LanguageModelRegistry` and dispatches to it instead of the
    /// default model. `None` selects the default; a failed explicit resolution
    /// returns a typed error without substitution.
    model_override: Option<String>,
    reply: oneshot::Sender<Result<InferenceResult, InferenceError>>,
}

/// Streaming request — forwards `InferenceStreamChunk`s as they arrive
/// instead of collecting the full result. Used by `generate_stream`.
struct StreamInferenceRequest {
    lifetime: RequestLifetime,
    request: LanguageModelRequest,
    model_override: Option<String>,
    reply: tokio::sync::mpsc::UnboundedSender<Result<InferenceStreamChunk, InferenceError>>,
}

/// Render a completion error for an `InferenceError` string payload,
/// preserving the wire fields a `ProviderRejection` carries.
///
/// `InferenceError` (hkask-types) is deliberately string-carrying: hkask
/// crates must not depend on zed-side types (`StatusCode`,
/// `ProviderErrorCategory`), so the variant stays the programmatic
/// classification and this function is where the diagnostic detail is
/// attached — at the bridge boundary, the one place that sees both worlds.
/// Without it, every provider rejection flattens to its Display (the wire
/// message only), which made the 2026-09-10 "Provider returned error"
/// incident unrootable from MCP-server inference logs: credit exhaustion
/// (402), rate limiting (429), upstream outage (502) and statusless
/// mid-stream rejections are indistinguishable yet demand different
/// operator action. Mirrors the agent-side D43 helper
/// (`KaskThreadState::provider_rejection_turn_end_warning`); the
/// classification verdict here states the class only — retry behavior is
/// the caller's policy, not the bridge's to claim.
fn completion_error_detail(error: &LanguageModelCompletionError) -> String {
    let LanguageModelCompletionError::ProviderRejection {
        provider,
        status,
        code,
        message,
        retry_after,
        category,
    } = error
    else {
        return error.to_string();
    };
    let status = status
        .map(|status| status.as_u16().to_string())
        .unwrap_or_else(|| "none (mid-stream rejection)".to_string());
    let code = code.clone().unwrap_or_else(|| "none".to_string());
    let retry_after = retry_after
        .map(|delay| format!("{delay:?}"))
        .unwrap_or_else(|| "none".to_string());
    let classification = if error.is_transient() {
        "transient"
    } else {
        "permanent"
    };
    format!(
        "provider rejection — provider: {}, status: {status}, code: {code}, \
         category: {category:?}, retry_after: {retry_after}, classification: {classification}. \
         Wire message: {message:?}",
        provider.0
    )
}

fn inference_error_from_completion(error: LanguageModelCompletionError) -> InferenceError {
    let detail = completion_error_detail(&error);
    match &error {
        LanguageModelCompletionError::NoApiKey { .. }
        | LanguageModelCompletionError::ProviderRejection {
            category: ProviderErrorCategory::Authentication | ProviderErrorCategory::Permission,
            ..
        } => InferenceError::Auth(detail),
        LanguageModelCompletionError::DataRetentionConsentRequired { .. }
        | LanguageModelCompletionError::SerializeRequest { .. }
        | LanguageModelCompletionError::BuildRequestBody { .. } => {
            InferenceError::NotConfigured(detail)
        }
        LanguageModelCompletionError::ProviderRejection {
            category: ProviderErrorCategory::EndpointNotFound,
            ..
        }
        | LanguageModelCompletionError::ModelUnavailable { .. } => InferenceError::Model(detail),
        LanguageModelCompletionError::ApiReadResponseError { .. }
        | LanguageModelCompletionError::HttpSend { .. } => InferenceError::Connection(detail),
        LanguageModelCompletionError::ProviderRejection { .. }
        | LanguageModelCompletionError::DeserializeResponse { .. }
        | LanguageModelCompletionError::StreamEndedUnexpectedly { .. }
        // Mirrors D36 (see DIVERGENCE.md): a generation stream cut mid-tool-call. Generation
        // error with a non-transient detail (no "classification: transient"
        // marker), so `is_transient_inference_failure` reports false —
        // matching the zed-side non-retryable classification.
        | LanguageModelCompletionError::ToolCallTruncated { .. }
        | LanguageModelCompletionError::Other(_) => InferenceError::Generation(detail),
    }
}

fn is_transient_inference_failure(error: &InferenceError) -> bool {
    match error {
        InferenceError::Timeout(_) | InferenceError::Connection(_) => true,
        InferenceError::Generation(detail) => detail.contains("classification: transient"),
        InferenceError::InvalidArgument(_) | InferenceError::Unknown { .. } => false,
        InferenceError::Overloaded(_)
        | InferenceError::Model(_)
        | InferenceError::Json(_)
        | InferenceError::CircuitOpen(_)
        | InferenceError::VisionUnsupported(_)
        | InferenceError::NotConfigured(_)
        | InferenceError::Auth(_) => false,
    }
}

fn permanent_inference_failure(
    error: &InferenceError,
) -> Option<(hkask_regulation::InferencePermanentFailureKind, String)> {
    use hkask_regulation::InferencePermanentFailureKind;
    let kind = match error {
        InferenceError::Auth(_) => InferencePermanentFailureKind::Authorization,
        InferenceError::NotConfigured(_) => InferencePermanentFailureKind::Configuration,
        InferenceError::Model(_) => InferencePermanentFailureKind::Model,
        InferenceError::Generation(detail) if !detail.contains("classification: transient") => {
            InferencePermanentFailureKind::Provider
        }
        InferenceError::InvalidArgument(_) => InferencePermanentFailureKind::Model,
        InferenceError::Unknown { .. } => return None,
        InferenceError::Overloaded(_)
        | InferenceError::Timeout(_)
        | InferenceError::Connection(_)
        | InferenceError::Generation(_)
        | InferenceError::Json(_)
        | InferenceError::CircuitOpen(_)
        | InferenceError::VisionUnsupported(_) => return None,
    };
    Some((kind, error.to_string()))
}

/// Shared accumulator for `collect_completion`: non-streaming calls collect
/// all events; streaming calls forward text/thinking deltas immediately and
/// accumulate metadata for the final chunk.
///
/// `Text` and `Thinking` events are handled by the caller (collected or
/// forwarded) — this struct handles `ToolUse`, `Stop`, and `UsageUpdate`,
/// which are identical in both paths.
struct StreamAccumulator {
    model_name: String,
    text: String,
    reasoning: String,
    tool_calls: Vec<StructuredToolCall>,
    finish_reason: Option<String>,
    usage: InferenceUsage,
}

impl StreamAccumulator {
    fn new(model_name: String) -> Self {
        Self {
            model_name,
            text: String::new(),
            reasoning: String::new(),
            tool_calls: Vec::new(),
            finish_reason: None,
            usage: InferenceUsage::default(),
        }
    }

    /// Process any `LanguageModelCompletionEvent`. In the streaming path, the
    /// caller filters `Text`/`Thinking` (forwarding them immediately) and passes
    /// only metadata events here; in the non-streaming path, all events are
    /// passed. The `Text`/`Thinking` arms accumulate into `self.text`/
    /// `self.reasoning` for `into_result()` (non-streaming) and are dead in the
    /// streaming path (`into_final_chunk()` doesn't read them). Returns `Err`
    /// on stream errors.
    fn process_event(
        &mut self,
        event: Result<LanguageModelCompletionEvent, LanguageModelCompletionError>,
    ) -> Result<(), InferenceError> {
        match event {
            Ok(LanguageModelCompletionEvent::Text(delta)) => {
                self.text.push_str(&delta);
            }
            Ok(LanguageModelCompletionEvent::Thinking { text, .. }) => {
                self.reasoning.push_str(&text);
            }
            Ok(LanguageModelCompletionEvent::ToolUse(tool_use)) if tool_use.is_input_complete => {
                let args = match &tool_use.input {
                    LanguageModelToolUseInput::Json(json) => json.clone(),
                    LanguageModelToolUseInput::Text(text) => {
                        serde_json::from_str(text).unwrap_or(serde_json::Value::Null)
                    }
                };
                self.tool_calls.push(StructuredToolCall {
                    server: String::new(),
                    tool: tool_use.name.to_string(),
                    args,
                    call_id: Some(tool_use.id.to_string()),
                });
            }
            Ok(LanguageModelCompletionEvent::Stop(reason)) => {
                self.finish_reason = Some(
                    match reason {
                        StopReason::EndTurn => "stop",
                        StopReason::MaxTokens => "length",
                        StopReason::ToolUse => "tool_calls",
                        StopReason::Refusal(_) => "refusal",
                    }
                    .to_string(),
                );
            }
            Ok(LanguageModelCompletionEvent::UsageUpdate(token_usage)) => {
                let prompt = token_usage
                    .input_tokens
                    .checked_add(token_usage.cache_creation_input_tokens)
                    .and_then(|n| n.checked_add(token_usage.cache_read_input_tokens));
                let total = prompt
                    .and_then(|n| n.checked_add(token_usage.output_tokens))
                    .and_then(|n| u32::try_from(n).ok());
                self.usage = InferenceUsage {
                    prompt_tokens: prompt.and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
                    completion_tokens: u32::try_from(token_usage.output_tokens).unwrap_or(0),
                    total_tokens: total.unwrap_or(0),
                    // Unrepresentable totals are unknown, never wrapped or truncated.
                    reported: total.is_some(),
                };
            }
            Ok(_) => {}
            Err(error) => return Err(inference_error_from_completion(error)),
        }
        Ok(())
    }

    fn ensure_terminal_stop(&self) -> Result<(), InferenceError> {
        if self.finish_reason.is_some() {
            Ok(())
        } else {
            Err(InferenceError::Connection(
                "provider stream ended without a terminal Stop event".to_string(),
            ))
        }
    }

    /// Build an unchecked `InferenceResult` from accumulated state.
    /// `collect_completion` enforces the terminal event before this conversion.
    fn into_result(self) -> InferenceResult {
        InferenceResult {
            text: self.text,
            model: self.model_name,
            usage: self.usage,
            finish_reason: self
                .finish_reason
                .unwrap_or_else(|| "missing_stop".to_string()),
            tool_calls: self.tool_calls,
            reasoning: if self.reasoning.is_empty() {
                None
            } else {
                Some(self.reasoning)
            },
        }
    }

    /// Build an unchecked final chunk carrying accumulated metadata.
    /// `collect_completion` enforces the terminal event before this conversion.
    fn into_final_chunk(self) -> InferenceStreamChunk {
        InferenceStreamChunk {
            text_delta: String::new(),
            reasoning_delta: String::new(),
            model: self.model_name,
            finish_reason: Some(
                self.finish_reason
                    .unwrap_or_else(|| "missing_stop".to_string()),
            ),
            usage: Some(self.usage),
            tool_calls: self.tool_calls,
        }
    }
}

/// `InferencePort` implementation over zed's `LanguageModel`.
///
/// Has two paths: non-streaming (`generate`) collects the stream into a
/// single `InferenceResult`; streaming (`generate_stream`) forwards chunks
/// as they arrive for live thinking traces. The model is selected at
/// construction time — one adapter instance per model.
///
/// The adapter holds only channel senders (`Send + Sync`); the actual inference
/// call happens on the GPUI side via a spawned task that owns the `AsyncApp`.
///
/// Health-tracking fields (`in_flight`, `max_concurrency`, `recent_timeouts`)
/// are shared between the adapter and the receiver task via `Arc`. The
/// The `InferenceResilienceSource` impl exposes these counters with circuit
/// transitions as one coherent observation. `Clone` shares the same runtime
/// state between request dispatch and regulation observation.
/// The reply channel one dispatch arm delivers its completion on — the
/// oneshot completion channel or the unbounded streaming channel. The
/// admission protocol (permit, in-flight guard, reply-close/deadline race,
/// circuit completion) is shared; only the channel kind, its progress
/// sender, and the final mapping differ.
trait DispatchReply {
    type Item;
    /// Wait for the receiving end to drop.
    async fn wait_closed(&mut self);
    /// The progress sender `collect_completion` streams interim chunks
    /// through — `None` when the channel carries only the final result.
    fn progress(
        &self,
    ) -> Option<&tokio::sync::mpsc::UnboundedSender<Result<InferenceStreamChunk, InferenceError>>>;
    /// Deliver the final result; `false` when the receiver is gone.
    fn send_result(self, result: Result<Self::Item, InferenceError>) -> bool;
}

impl DispatchReply for tokio::sync::oneshot::Sender<Result<InferenceResult, InferenceError>> {
    type Item = InferenceResult;
    async fn wait_closed(&mut self) {
        self.closed().await;
    }
    fn progress(
        &self,
    ) -> Option<&tokio::sync::mpsc::UnboundedSender<Result<InferenceStreamChunk, InferenceError>>>
    {
        None
    }
    fn send_result(self, result: Result<InferenceResult, InferenceError>) -> bool {
        self.send(result).is_ok()
    }
}

impl DispatchReply
    for tokio::sync::mpsc::UnboundedSender<Result<InferenceStreamChunk, InferenceError>>
{
    type Item = InferenceStreamChunk;
    async fn wait_closed(&mut self) {
        self.closed().await;
    }
    fn progress(
        &self,
    ) -> Option<&tokio::sync::mpsc::UnboundedSender<Result<InferenceStreamChunk, InferenceError>>>
    {
        Some(self)
    }
    fn send_result(self, result: Result<InferenceStreamChunk, InferenceError>) -> bool {
        self.send(result).is_ok()
    }
}

#[derive(Clone)]
pub struct LanguageModelInferencePort {
    admission: Arc<Semaphore>,
    background_executor: gpui::BackgroundExecutor,
    inference_timeout: Duration,
    tx: tokio::sync::mpsc::UnboundedSender<InferenceRequest>,
    stream_tx: tokio::sync::mpsc::UnboundedSender<StreamInferenceRequest>,
    in_flight: Arc<std::sync::atomic::AtomicUsize>,
    max_concurrency: Arc<std::sync::atomic::AtomicUsize>,
    recent_timeouts: Arc<std::sync::Mutex<Vec<std::time::Instant>>>,
    resilience: InferenceResilience,
}

impl LanguageModelInferencePort {
    /// Construct the adapter and spawn the GPUI-side receiver task.
    ///
    /// The receiver task runs on the GPUI foreground executor and processes
    /// inference requests. Drop the returned `Task` to stop it.
    ///
    /// `inference_timeout` bounds the wall-clock time for a single inference
    /// call from admission (queue wait + model resolution + establishment + drain). A hung provider stalls the
    /// request indefinitely without this — the cybernetics variety check
    /// flagged this as a critical gap (disturbance class D2: provider timeout,
    /// no response). `Duration::ZERO` disables the timeout (legacy behavior).
    ///
    /// `max_concurrency` bounds the number of in-flight inference calls the
    /// receiver will dispatch concurrently. Without this, a caller firing on
    /// a fixed cadence (e.g. the agent thread's retry loop, or a background
    /// curator turn) accumulates unbounded detached tasks on the GPUI
    /// foreground executor. Each task polls `stream_completion`, which needs
    /// the foreground executor to make progress; with 100+ tasks polling, the
    /// executor thrashes and no task makes progress, so they all time out.
    /// This is the deep-module puzzle: the `InferencePort` interface promises
    /// "call generate, get a result" but the implementation leaked unbounded
    /// foreground tasks. The semaphore is the enforcement point for the
    /// `kask.general.max_concurrency` setting (default 96).
    pub fn new(
        model: Arc<LanguageModel>,
        inference_timeout: Duration,
        max_concurrency: usize,
        resilience_config: InferenceResilienceConfig,
        cx: AsyncApp,
    ) -> (Self, gpui::Task<()>) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<InferenceRequest>();
        let (stream_tx, mut stream_rx) =
            tokio::sync::mpsc::unbounded_channel::<StreamInferenceRequest>();
        let model_for_task = model;
        let admission = Arc::new(Semaphore::new(
            max_concurrency
                .max(1)
                .saturating_mul(2)
                .min(Semaphore::MAX_PERMITS),
        ));
        let background_executor = cx.background_executor().clone();
        let concurrency_semaphore = Arc::new(Semaphore::new(max_concurrency.max(1)));
        let in_flight = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let max_concurrency_arc =
            Arc::new(std::sync::atomic::AtomicUsize::new(max_concurrency.max(1)));
        let recent_timeouts: Arc<std::sync::Mutex<Vec<std::time::Instant>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let resilience = InferenceResilience::new(resilience_config);

        let task = cx.spawn({
            // Clone the health counters into the receiver task scope so each
            // spawned request task can increment/decrement in-flight and push
            // timeout timestamps.
            let in_flight = in_flight.clone();
            let recent_timeouts = recent_timeouts.clone();
            async move |cx| {
            // Process both channels on the GPUI foreground executor.
            // `stream_completion` needs `&AsyncApp` which is not `Send`,
            // so both must run here. Streaming requests are spawned as
            // concurrent tasks so multiple skill execution can stream
            // inference concurrently. Awaiting each inline serialized all
            // skill execution behind whichever request the loop picked up first,
            // defeating the parallel fan-out in `skill_bundle`.
            //
            // Each spawned task acquires a permit from `concurrency_semaphore`
            // before dispatching to `stream_completion`. This bounds the
            // in-flight count to `max_concurrency`, preventing the foreground
            // executor congestion that caused the 300s timeout storm. The
            // permit is held for the lifetime of the task (including stream
            // drain) and released on drop.
            loop {
                tokio::select! {
                    Some(req) = rx.recv() => {
                        let model = model_for_task.clone();
                        let semaphore = concurrency_semaphore.clone();
                        let in_flight = in_flight.clone();
                        let recent_timeouts = recent_timeouts.clone();
                        cx.spawn(async move |cx| {
                            let InferenceRequest { request, model_override, reply, lifetime } = req;
                            let context = AdmissionContext {
                                model: &model,
                                semaphore: &semaphore,
                                in_flight,
                                recent_timeouts: &recent_timeouts,
                                cx,
                            };
                            Self::run_admission_task(
                                request,
                                model_override,
                                reply,
                                lifetime,
                                context,
                                StreamAccumulator::into_result,
                                "inference caller cancelled",
                            )
                            .await;
                        }).detach();
                    }
                    Some(req) = stream_rx.recv() => {
                        let model = model_for_task.clone();
                        let semaphore = concurrency_semaphore.clone();
                        let in_flight = in_flight.clone();
                        let recent_timeouts = recent_timeouts.clone();
                        cx.spawn(async move |cx| {
                            let StreamInferenceRequest { request, model_override, reply, lifetime } = req;
                            let context = AdmissionContext {
                                model: &model,
                                semaphore: &semaphore,
                                in_flight,
                                recent_timeouts: &recent_timeouts,
                                cx,
                            };
                            Self::run_admission_task(
                                request,
                                model_override,
                                reply,
                                lifetime,
                                context,
                                StreamAccumulator::into_final_chunk,
                                "streaming caller cancelled",
                            )
                            .await;
                        }).detach();
                    }
                    else => break,
                }
            }
            }
        });

        (
            Self {
                admission,
                background_executor,
                inference_timeout,
                tx,
                stream_tx,
                in_flight,
                max_concurrency: max_concurrency_arc,
                recent_timeouts,
                resilience,
            },
            task,
        )
    }

    /// Resolve a model, using the override if provided, else the default.
    ///
    /// Returns `None` when an explicit override cannot be resolved — the
    /// caller must surface that as a typed error, never silently substitute
    /// the default model: the default is usually a text model, and a vision
    /// override resolved to a text model drops the images and returns
    /// garbage/empty output that reads like an endpoint failure (observed:
    /// ollama OCR overrides "failing" while the local endpoint was fine).
    fn resolve_model(
        model_for_task: &Arc<LanguageModel>,
        override_name: Option<&str>,
        cx: &AsyncApp,
    ) -> Option<Arc<LanguageModel>> {
        if let Some(override_name) = override_name {
            let override_name = override_name.to_string();
            let resolved = cx.update(|cx| {
                let registry = language_model::LanguageModelRegistry::read_global(cx);
                crate::model_resolution::resolve_model_names(
                    registry,
                    std::slice::from_ref(&override_name),
                    cx,
                )
                .0
                .into_values()
                .next()
            });
            match resolved {
                Some(m) => Some(m),
                None => {
                    tracing::warn!(
                        target: "hkask.inference",
                        model_override = %override_name.as_str(),
                        "model_override could not be resolved from LanguageModelRegistry — \
                         replying with a typed error instead of substituting the default \
                         model. Ensure the model is configured in Settings → AI → LLM Providers."
                    );
                    None
                }
            }
        } else {
            Some(model_for_task.clone())
        }
    }

    fn admit(&self, timeout_hint_secs: Option<u64>) -> Result<RequestLifetime, InferenceError> {
        let circuit = self.resilience.admit().map_err(|retry_after| {
            InferenceError::CircuitOpen(format!(
                "transient inference failure threshold reached; retry after {retry_after:?}"
            ))
        })?;
        let permit = self.admission.clone().try_acquire_owned().map_err(|_| {
            InferenceError::Overloaded(
                "inference admission capacity reached; request was not dispatched".into(),
            )
        })?;
        // A request-scoped deadline hint lets the workload class that knows
        // its horizon (batch OCR) budget for provider queueing past the
        // chat-oriented global, without taxing every other consumer's
        // hung-request detection. The server caps the hint so a misbehaving
        // client cannot request unbounded waits.
        let timeout = match timeout_hint_secs {
            // A zero hint is not a caller-controlled "disable": only the
            // server's own `inference_timeout` may be zero (deadline
            // disabled). Treat it exactly like an absent hint so an IPC
            // caller cannot hold an admission permit forever.
            Some(0) | None => self.inference_timeout,
            Some(hint) => {
                let capped = hint.min(MAX_REQUEST_TIMEOUT_HINT_SECS);
                if capped != hint {
                    tracing::warn!(
                        target: "hkask.inference",
                        requested_secs = hint,
                        capped_secs = capped,
                        "request timeout hint exceeds the server maximum — capped"
                    );
                }
                std::time::Duration::from_secs(capped)
            }
        };
        let deadline = (!timeout.is_zero()).then(|| RequestDeadline {
            expires_at: self.background_executor.now() + timeout,
            executor: self.background_executor.clone(),
            timer: self.background_executor.timer(timeout),
        });
        Ok(RequestLifetime {
            _admission: permit,
            circuit,
            deadline,
        })
    }

    fn recent_timeout_count_now(&self) -> u64 {
        let now = std::time::Instant::now();
        let mut timeouts = self
            .recent_timeouts
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        timeouts.retain(|instant| now.duration_since(*instant) < RECENT_TIMEOUT_WINDOW);
        timeouts.len() as u64
    }

    /// One non-destructive snapshot shared by the resilience observation and
    /// the advisory forecast port. It never trims receipt history.
    fn inference_snapshot(&self) -> hkask_regulation::InferenceSnapshot {
        use crate::inference_resilience::CircuitState;
        let circuit_state = match self.resilience.snapshot().state {
            CircuitState::Closed => hkask_regulation::InferenceCircuitState::Closed,
            CircuitState::Open { .. } => hkask_regulation::InferenceCircuitState::Open,
            CircuitState::HalfOpen { .. } => hkask_regulation::InferenceCircuitState::HalfOpen,
        };
        hkask_regulation::InferenceSnapshot {
            observed_at: chrono::Utc::now(),
            in_flight: self.in_flight.load(std::sync::atomic::Ordering::Relaxed),
            max_concurrency: self
                .max_concurrency
                .load(std::sync::atomic::Ordering::Relaxed),
            recent_timeout_count: self.recent_timeout_count_now(),
            circuit_state,
        }
    }

    async fn wait_deadline(deadline: Option<RequestDeadline>) {
        match deadline {
            // A timer task may not have run yet even when its clock has expired.
            // The biased select must deny dispatch before polling work in that case.
            Some(mut deadline) => {
                futures::future::poll_fn(|context| {
                    if deadline.executor.now() >= deadline.expires_at {
                        std::task::Poll::Ready(())
                    } else {
                        deadline.timer.poll_unpin(context)
                    }
                })
                .await
            }
            None => futures::future::pending().await,
        }
    }

    /// Feed one request's outcome to the resilience circuit — the shared
    /// classification tail of both receiver arms. Consumes the permit, as
    /// `InferenceCircuitPermit::complete` records one completion per permit.
    fn complete_circuit(
        circuit: InferenceCircuitPermit,
        result: &Result<StreamAccumulator, InferenceError>,
    ) {
        let transient_failure = result
            .as_ref()
            .err()
            .is_some_and(is_transient_inference_failure);
        let permanent_failure = result.as_ref().err().and_then(permanent_inference_failure);
        circuit.complete(result.is_ok(), transient_failure, permanent_failure);
    }

    /// Acquire a concurrency permit, register the in-flight guard, and
    /// collect the completion — the work body both receiver arms race
    /// against the reply-close and the admission deadline. The permit is
    /// held for the work's lifetime and released on drop; `progress`
    /// streams interim chunks (the streaming arm) or stays `None` (the
    /// completion arm).
    async fn acquire_and_collect(
        request: LanguageModelRequest,
        model_override: Option<String>,
        model_for_task: &Arc<LanguageModel>,
        cx: &AsyncApp,
        semaphore: &Arc<tokio::sync::Semaphore>,
        in_flight: Arc<std::sync::atomic::AtomicUsize>,
        progress: Option<
            tokio::sync::mpsc::UnboundedSender<Result<InferenceStreamChunk, InferenceError>>,
        >,
    ) -> Result<StreamAccumulator, InferenceError> {
        let _permit = semaphore
            .acquire()
            .await
            .map_err(|error| InferenceError::Connection(error.to_string()))?;
        let _in_flight = InFlightGuard::new(in_flight);
        Self::collect_completion(
            request,
            model_override,
            model_for_task,
            cx,
            progress.as_ref(),
        )
        .await
    }

    /// Record the deadline miss on the recent-timeouts ring and build the
    /// typed timeout error — the deadline-exceeded arm body both receiver
    /// arms share.
    fn record_deadline_exceeded(
        recent_timeouts: &Arc<std::sync::Mutex<Vec<std::time::Instant>>>,
    ) -> Result<StreamAccumulator, InferenceError> {
        recent_timeouts
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(std::time::Instant::now());
        Err(InferenceError::Timeout(
            "inference admission-to-completion deadline exceeded".into(),
        ))
    }

    /// Run one dispatched request's admission protocol — the shared task
    /// body of both receiver arms: acquire a permit, register in-flight,
    /// collect the completion raced against the caller's reply-close and
    /// the admission deadline, feed the outcome to the resilience circuit,
    /// and deliver the mapped result on `reply`. Returns early when the
    /// receiver drops mid-flight.
    async fn run_admission_task<R: DispatchReply>(
        request: LanguageModelRequest,
        model_override: Option<String>,
        mut reply: R,
        lifetime: RequestLifetime,
        context: AdmissionContext<'_>,
        finish: fn(StreamAccumulator) -> R::Item,
        cancelled_label: &'static str,
    ) {
        let RequestLifetime {
            _admission,
            circuit,
            deadline,
        } = lifetime;
        let AdmissionContext {
            model,
            semaphore,
            in_flight,
            recent_timeouts,
            cx,
        } = context;
        let progress = reply.progress().cloned();
        let work = Self::acquire_and_collect(
            request,
            model_override,
            model,
            cx,
            semaphore,
            in_flight,
            progress,
        );
        let result = tokio::select! {
            biased;
            _ = reply.wait_closed() => return,
            _ = Self::wait_deadline(deadline) => Self::record_deadline_exceeded(recent_timeouts),
            result = work => result,
        };
        Self::complete_circuit(circuit, &result);
        if !reply.send_result(result.map(finish)) {
            tracing::trace!(target: "hkask.inference", "{cancelled_label}");
        }
    }

    async fn collect_completion(
        request: LanguageModelRequest,
        model_override: Option<String>,
        model_for_task: &Arc<LanguageModel>,
        cx: &AsyncApp,
        progress: Option<
            &tokio::sync::mpsc::UnboundedSender<Result<InferenceStreamChunk, InferenceError>>,
        >,
    ) -> Result<StreamAccumulator, InferenceError> {
        let model = Self::resolve_model(model_for_task, model_override.as_deref(), cx).ok_or_else(
            || {
                InferenceError::Model(format!(
                    "model_override '{}' not found; no default substitution",
                    model_override.as_deref().unwrap_or("")
                ))
            },
        )?;
        let provider = cx
            .update(|cx| {
                language_model::LanguageModelRegistry::read_global(cx).provider_for_model(&model)
            })
            .map_err(inference_error_from_completion)?;
        let mut stream = provider
            .stream_completion(&model, request, cx)
            .await
            .map_err(inference_error_from_completion)?;
        let model_name = model.name.0.to_string();
        let mut accumulator = StreamAccumulator::new(model_name.clone());
        while let Some(event) = stream.next().await {
            let delta = match (progress, event) {
                (Some(_), Ok(LanguageModelCompletionEvent::Text(text))) => {
                    Some((text, String::new()))
                }
                (Some(_), Ok(LanguageModelCompletionEvent::Thinking { text, .. })) => {
                    Some((String::new(), text))
                }
                (_, other) => {
                    accumulator.process_event(other)?;
                    None
                }
            };
            if let (Some(reply), Some((text_delta, reasoning_delta))) = (progress, delta) {
                reply
                    .send(Ok(InferenceStreamChunk {
                        text_delta,
                        reasoning_delta,
                        model: model_name.clone(),
                        finish_reason: None,
                        usage: None,
                        tool_calls: Vec::new(),
                    }))
                    .map_err(|_| {
                        InferenceError::Connection("inference stream receiver closed".into())
                    })?;
            }
        }
        accumulator.ensure_terminal_stop()?;
        Ok(accumulator)
    }

    fn stream_request(
        &self,
        request: LanguageModelRequest,
        model_override: Option<String>,
        timeout_hint_secs: Option<u64>,
    ) -> std::pin::Pin<
        Box<dyn futures_util::Stream<Item = Result<InferenceStreamChunk, InferenceError>> + Send>,
    > {
        let lifetime = match self.admit(timeout_hint_secs) {
            Ok(lifetime) => lifetime,
            Err(error) => return Box::pin(futures_util::stream::once(async { Err(error) })),
        };
        let (reply, receiver) = tokio::sync::mpsc::unbounded_channel();
        if self
            .stream_tx
            .send(StreamInferenceRequest {
                lifetime,
                request,
                model_override,
                reply,
            })
            .is_err()
        {
            return Box::pin(futures_util::stream::once(async {
                Err(InferenceError::Connection(
                    "inference stream channel closed".into(),
                ))
            }));
        }
        Box::pin(futures_util::stream::unfold(
            receiver,
            |mut receiver| async move { receiver.recv().await.map(|chunk| (chunk, receiver)) },
        ))
    }

    /// Dispatch a built request through the completion channel and await the
    /// reply — the shared tail of `generate_with_messages` and
    /// `generate_vision`.
    fn dispatch_completion(
        &self,
        request: LanguageModelRequest,
        model_override: Option<String>,
        timeout_hint_secs: Option<u64>,
    ) -> hkask_types::InferenceFuture<'_> {
        let (tx_reply, rx_reply) = oneshot::channel();
        async move {
            self.tx
                .send(InferenceRequest {
                    lifetime: self.admit(timeout_hint_secs)?,
                    request,
                    model_override,
                    reply: tx_reply,
                })
                .map_err(|e| InferenceError::Connection(e.to_string()))?;
            rx_reply
                .await
                .map_err(|e| InferenceError::Connection(e.to_string()))?
        }
        .boxed()
    }

    fn build_request(
        &self,
        messages: &[ChatMessage],
        parameters: &LLMParameters,
        tools: Option<&[ChatToolDefinition]>,
    ) -> LanguageModelRequest {
        self.build_request_with_images(messages, &[], parameters, tools)
    }

    /// Build a multimodal request with optional base64-encoded images.
    ///
    /// When `images` is non-empty, the user message content array includes
    /// `MessageContent::Image` parts alongside the text prompt. This is the
    /// OpenAI multimodal content-array format that zed's `LanguageModel`
    /// implementations (Anthropic, OpenAI, etc.) already handle.
    fn build_request_with_images(
        &self,
        messages: &[ChatMessage],
        images: &[String],
        parameters: &LLMParameters,
        tools: Option<&[ChatToolDefinition]>,
    ) -> LanguageModelRequest {
        // Images should only be attached to the last user message, not every
        // user message in the conversation. This prevents image duplication in
        // multi-turn conversations. Positive matching on "user" avoids
        // incorrectly attaching images to "tool" role messages (ChatMessage
        // supports 4 roles: system, user, assistant, tool).
        let last_user_idx = messages.iter().rposition(|m| m.role.as_str() == "user");

        let req_messages: Vec<LanguageModelRequestMessage> = messages
            .iter()
            .enumerate()
            .map(|(idx, m)| {
                let role = match m.role.as_str() {
                    "system" => Role::System,
                    "assistant" => Role::Assistant,
                    _ => Role::User,
                };
                // Attach images only to the last user message.
                let content =
                    if role == Role::User && !images.is_empty() && Some(idx) == last_user_idx {
                        let mut parts = Vec::with_capacity(1 + images.len());
                        parts.push(MessageContent::Text(m.content.clone()));
                        for img in images {
                            parts.push(MessageContent::Image(LanguageModelImage {
                                source: img.clone().into(),
                            }));
                        }
                        parts
                    } else {
                        vec![MessageContent::Text(m.content.clone())]
                    };
                LanguageModelRequestMessage {
                    role,
                    content,
                    cache: false,
                    reasoning_details: None,
                }
            })
            .collect();

        let req_tools: Vec<LanguageModelRequestTool> = tools
            .unwrap_or(&[])
            .iter()
            .map(|t| {
                LanguageModelRequestTool::function(
                    t.function.name.clone(),
                    t.function.description.clone(),
                    t.function.parameters.clone(),
                    false,
                )
            })
            .collect();

        LanguageModelRequest {
            messages: req_messages,
            tools: req_tools,
            temperature: Some(parameters.temperature),
            thinking_allowed: parameters.thinking_allowed,
            // The sole emit_result tool denotes the structured-output protocol.
            // Ordinary tools are capabilities, not a requirement to act again;
            // forcing them would prevent the agent loop from finishing.
            tool_choice: match tools.unwrap_or(&[]) {
                [] => None,
                [tool] if tool.function.name == "emit_result" => Some(LanguageModelToolChoice::Any),
                _ => Some(LanguageModelToolChoice::Auto),
            },
            ..Default::default()
        }
    }
}

/// The rendered template is a system prompt (role definition, output
/// format, constraints) — not a user message. Sending it as `system`
/// gives it the semantic weight providers reserve for system-level
/// directives (stronger instruction adherence, better tool-call
/// compliance). The minimal user message triggers generation — some
/// providers require at least one user message to produce output.
fn prompt_messages(prompt: &str) -> Vec<ChatMessage> {
    vec![
        ChatMessage::system(prompt.to_string()),
        ChatMessage::user("Execute the instructions above.".to_string()),
    ]
}

impl InferencePort for LanguageModelInferencePort {
    fn generate(
        &self,
        prompt: &str,
        parameters: &LLMParameters,
        tools: Option<&[ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        self.generate_with_model(prompt, parameters, None, tools)
    }

    fn generate_with_model(
        &self,
        prompt: &str,
        parameters: &LLMParameters,
        model_override: Option<&str>,
        tools: Option<&[ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        let messages = prompt_messages(prompt);
        self.generate_with_messages(&messages, parameters, model_override, tools)
    }

    fn generate_with_messages(
        &self,
        messages: &[ChatMessage],
        parameters: &LLMParameters,
        model_override: Option<&str>,
        tools: Option<&[ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        let request = self.build_request(messages, parameters, tools);
        self.dispatch_completion(
            request,
            model_override.map(|s| s.to_string()),
            parameters.timeout_hint_secs,
        )
    }

    /// Vision inference — send base64-encoded images to a multimodal model.
    ///
    /// Builds a multimodal `LanguageModelRequest` with `MessageContent::Image`
    /// parts and dispatches it through the same channel-based path as text
    /// inference. The model must be vision-capable; if it isn't, the upstream
    /// provider will return an error.
    fn generate_vision(
        &self,
        prompt: &str,
        images: &[String],
        parameters: &LLMParameters,
        model_override: Option<&str>,
    ) -> hkask_types::InferenceFuture<'_> {
        // Vision models receive the task with its image, matching their multimodal
        // user-message contract rather than relying on a separate system instruction.
        let messages = vec![ChatMessage::user(prompt.to_string())];
        let request = self.build_request_with_images(&messages, images, parameters, None);
        self.dispatch_completion(
            request,
            model_override.map(|s| s.to_string()),
            parameters.timeout_hint_secs,
        )
    }

    /// Streaming override — forwards `InferenceStreamChunk`s as they arrive
    /// from zed's `LanguageModel::stream_completion`. This is the live
    /// thinking-trace path used by skill execution: `reasoning_delta` chunks
    /// appear in the thinking trace in real time, not after the full response
    /// completes.
    ///
    /// Without this override, the default trait impl wraps `generate()` in
    /// `stream::once` — the entire response is collected before any chunk is
    /// emitted, so the thinking trace appears all at once after the LLM
    /// finishes, not live during generation.
    fn generate_stream(
        &self,
        prompt: &str,
        parameters: &LLMParameters,
        tools: Option<&[ChatToolDefinition]>,
    ) -> std::pin::Pin<
        Box<
            dyn futures_util::Stream<Item = Result<InferenceStreamChunk, InferenceError>>
                + Send
                + '_,
        >,
    > {
        let request = self.build_request(&prompt_messages(prompt), parameters, tools);
        self.stream_request(request, None, parameters.timeout_hint_secs)
    }

    /// Stream with optional model override.
    ///
    /// Overrides the default trait impl so a `model_override` threads through
    /// the streaming channel (`StreamInferenceRequest.model_override`) instead
    /// of falling back to non-streaming `generate_with_model` — the default impl
    /// collects the full response before emitting any chunk, losing the live
    /// thinking trace the cascade relies on. When `model_override` is `None`,
    /// this delegates to `generate_stream` (the common path).
    fn generate_stream_with_model(
        &self,
        prompt: &str,
        parameters: &LLMParameters,
        model_override: Option<&str>,
        tools: Option<&[ChatToolDefinition]>,
    ) -> std::pin::Pin<
        Box<
            dyn futures_util::Stream<Item = Result<InferenceStreamChunk, InferenceError>>
                + Send
                + '_,
        >,
    > {
        let Some(model_override) = model_override else {
            return self.generate_stream(prompt, parameters, tools);
        };
        let request = self.build_request(&prompt_messages(prompt), parameters, tools);
        self.stream_request(
            request,
            Some(model_override.to_string()),
            parameters.timeout_hint_secs,
        )
    }

    /// F11: Streaming variant of `generate_with_messages`.
    ///
    /// The cascade calls `generate_stream_with_messages` (not
    /// `generate_stream`) to pass the full message array — prior turns,
    /// memory snippets, and the rendered template as a system message.
    /// Without this override, the default trait impl wraps
    /// `generate_with_messages` in `stream::once`, collecting the full
    /// response before emitting any chunk. That loses the live thinking
    /// trace the cascade relies on for user feedback and steering.
    ///
    /// This override routes through the same streaming channel as
    /// `generate_stream` and `generate_stream_with_model`.
    fn generate_stream_with_messages(
        &self,
        messages: &[ChatMessage],
        parameters: &LLMParameters,
        model_override: Option<&str>,
        tools: Option<&[ChatToolDefinition]>,
    ) -> std::pin::Pin<
        Box<
            dyn futures_util::Stream<Item = Result<InferenceStreamChunk, InferenceError>>
                + Send
                + '_,
        >,
    > {
        let request = self.build_request(messages, parameters, tools);
        let model_override = model_override.map(|s| s.to_string());
        self.stream_request(request, model_override, parameters.timeout_hint_secs)
    }
}

/// The server-side cap on per-request timeout hints — a misbehaving client
/// cannot request unbounded admission-to-completion waits.
const MAX_REQUEST_TIMEOUT_HINT_SECS: u64 = 1800;

/// Window for recent timeout tracking — timeouts older than this are evicted
/// on each read. 5 minutes matches the cybernetics loop's tick cadence (10s)
/// × 30 ticks, so the sensor sees a storm of ~30 timeouts before evicting.
const RECENT_TIMEOUT_WINDOW: Duration = Duration::from_secs(300);

#[async_trait::async_trait]
impl hkask_regulation::InferenceResilienceSource for LanguageModelInferencePort {
    async fn observe_since(
        &self,
        cursor: u64,
    ) -> Result<hkask_regulation::InferenceObservation, hkask_regulation::InferenceObservationError>
    {
        use crate::inference_resilience::{CircuitState, CircuitTransition};
        use hkask_regulation::{
            InferenceCircuitState, InferenceInterventionKind, InferenceInterventionReceipt,
            InferenceObservation, InferenceSnapshot,
        };

        let circuit = self.resilience.observe_since(cursor);
        let circuit_state = match circuit.state {
            CircuitState::Closed => InferenceCircuitState::Closed,
            CircuitState::Open { .. } => InferenceCircuitState::Open,
            CircuitState::HalfOpen { .. } => InferenceCircuitState::HalfOpen,
        };
        let snapshot = self.inference_snapshot();
        let interventions: Vec<_> = circuit
            .receipts
            .into_iter()
            .map(|receipt| InferenceInterventionReceipt {
                id: receipt.id,
                kind: match receipt.transition {
                    CircuitTransition::Opened => InferenceInterventionKind::CircuitOpened,
                    CircuitTransition::HalfOpened => InferenceInterventionKind::CircuitHalfOpened,
                    CircuitTransition::Closed => InferenceInterventionKind::CircuitClosed,
                    CircuitTransition::Reopened => InferenceInterventionKind::CircuitReopened,
                },
                occurred_at: receipt.occurred_at,
            })
            .collect();
        let permanent_failures = circuit.permanent_failures;
        let gap = circuit.gap;
        let next_cursor = circuit.next_cursor;

        Ok(InferenceObservation {
            snapshot: InferenceSnapshot {
                // Keep the receipt-consistent circuit state read above; the
                // shared helper supplies the non-receipt fields.
                circuit_state,
                ..snapshot
            },
            interventions,
            permanent_failures,
            gap,
            next_cursor,
        })
    }
}

#[async_trait::async_trait]
impl hkask_regulation::InferenceSnapshotSource for LanguageModelInferencePort {
    async fn snapshot(
        &self,
    ) -> Result<hkask_regulation::InferenceSnapshot, hkask_regulation::InferenceObservationError>
    {
        Ok(self.inference_snapshot())
    }
}

// ── NoModelInferencePort ────────────────────────────────────────────────────
//
// An `InferencePort` that returns a clear "no default model configured" error
// on every call. Used to start the `InferenceIpcServer` unconditionally —
// even when no default `LanguageModel` is configured at startup — so MCP
// server child processes receive `HKASK_INFERENCE_SOCKET` and route inference
//
// Without this, the `else` branch of the model-dependent wiring block (in
// `crates/zed/src/main.rs`) left `INFERENCE_SOCKET_PATH` unset, forcing the
// curator and other MCP servers into the env-var-only fallback path.
// API keys are injected as env vars by `build_mcp_server_env` (which reads
// from zed's `CredentialsProvider` under `kask://credentials/<key>`), so
// without the socket env var the server starts but inference calls fail.
// The result was a silent "IPC bridge not configured" error that operators
// could not trace back to the missing IPC socket.
//
// This port closes that gap: the IPC server starts with a no-op port, MCP
// servers connect to the socket, and any inference request returns a
// diagnostic error naming the remediation (configure a default model). When
// the deferred task later observes a default model, it replaces this port
// with a real `LanguageModelInferencePort` (the `OnceLock`-based hooks are
// not used here — the IPC server holds an `Arc<dyn InferencePort>` that
// can be swapped on re-wiring). For the initial implementation, the port
// is constructed once at startup; a future enhancement can make it
// upgradeable when the model registry populates.

/// An `InferencePort` that rejects every request with a "no default model"
/// error. See the module-level comment for the rationale.
pub struct NoModelInferencePort;

impl InferencePort for NoModelInferencePort {
    fn generate(
        &self,
        _prompt: &str,
        _parameters: &LLMParameters,
        _tools: Option<&[ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        Box::pin(async {
            Err(InferenceError::Generation(
                "No default LanguageModel configured — configure one in Settings → AI \
                 so inference routed through the zed IPC bridge can dispatch to it. \
                 Until then, this MCP server cannot run inference."
                    .to_string(),
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use hkask_types::ChatMessage;
    use hkask_types::ChatToolDefinition;
    use hkask_types::ChatToolFunction;
    use hkask_types::template::LLMParameters;
    use hkask_types::{InferenceError, InferencePort};
    use language_model_core::LanguageModelToolChoice;
    use language_model_core::ProviderErrorCategory;
    use language_model_core::{LanguageModelCompletionError, LanguageModelProviderName};
    use std::sync::Arc;
    use std::time::Duration;

    /// D61-style scoping pin (the memory::ingest classifier race): a scoped
    /// port on this thread is served regardless of a parallel thread writing
    /// the process-global slot — the exact interference that made the
    /// classifier test fail nondeterministically in the parallel suite —
    /// the scoped install never touches the global, and the guard's drop
    /// restores the global read on this thread.
    #[test]
    fn scoped_port_isolates_a_thread_from_global_slot_interference() {
        let scoped: std::sync::Arc<dyn InferencePort> =
            std::sync::Arc::new(crate::NoModelInferencePort);
        let guard = super::set_scoped_inference_port(std::sync::Arc::clone(&scoped));

        // The saboteur hammers the process-global slot from another thread.
        std::thread::spawn(|| {
            super::set_global_inference_port(std::sync::Arc::new(crate::NoModelInferencePort));
            super::clear_global_inference_port();
            super::set_global_inference_port(std::sync::Arc::new(crate::NoModelInferencePort));
        })
        .join()
        .expect("saboteur thread");

        let served = super::global_inference_port().expect("the scoped port is served");
        assert!(
            std::sync::Arc::ptr_eq(&served, &scoped),
            "the thread's scoped port wins over any process-global interference"
        );

        // The scoped install never wrote the global: another thread still
        // sees the saboteur's last write, not the scoped port.
        let other_thread = std::thread::spawn(super::global_inference_port);
        let global_seen = other_thread
            .join()
            .expect("probe thread")
            .expect("the global slot holds the saboteur's port");
        assert!(
            !std::sync::Arc::ptr_eq(&global_seen, &scoped),
            "the scoped port never leaked into the process-global slot"
        );

        drop(guard);
        let after = super::global_inference_port().expect("the global read is restored");
        assert!(
            std::sync::Arc::ptr_eq(&after, &global_seen),
            "guard drop restores the process-global read on this thread"
        );

        // Test hygiene: leave the global slot as production expects it.
        super::clear_global_inference_port();
    }

    fn test_resilience_config() -> crate::InferenceResilienceConfig {
        crate::InferenceResilienceConfig {
            transient_failure_threshold: 3,
            open_duration: Duration::from_secs(30),
        }
    }

    /// Build a `LanguageModelInferencePort` over a fresh fake provider —
    /// the construction every resilience test repeats, varying only the
    /// timeout, the concurrency bound, and the resilience config. Returns the
    /// provider and its model too: the fake-driving tests send events through
    /// the provider (`fake.send_last_*(&model, ..)`).
    fn test_port(
        cx: &mut gpui::TestAppContext,
        timeout: Duration,
        max_concurrency: usize,
        resilience: crate::InferenceResilienceConfig,
    ) -> (
        super::LanguageModelInferencePort,
        Arc<language_model::fake_provider::FakeLanguageModelProvider>,
        language_model::LanguageModel,
        gpui::Task<()>,
    ) {
        // Upstream #64750 made LanguageModel plain data served by its
        // provider: completions resolve the provider through the global
        // registry (`read_global` → `provider_for_model`), so the fixture
        // must install a registry — and it must hold the same fake
        // instance the tests assert against. A bare fake (the pre-merge
        // fixture) panics with "no state of type
        // GlobalLanguageModelRegistry exists" on every completion.
        let fake = cx.update(|cx| language_model::LanguageModelRegistry::test(cx));
        let model = fake.model("fake");
        let (port, task) = super::LanguageModelInferencePort::new(
            Arc::new(model.clone()),
            timeout,
            max_concurrency,
            resilience,
            cx.to_async(),
        );
        (port, fake, model, task)
    }

    /// The canned `ProviderRejection` the resilience tests inject through the
    /// fake — provider and wire message constant, varying in status, code,
    /// and retryability class. The auth-rejection detail test keeps its own
    /// construction (a different wire message).
    fn provider_rejection(
        status: Option<http_client::StatusCode>,
        code: &str,
        category: ProviderErrorCategory,
    ) -> LanguageModelCompletionError {
        LanguageModelCompletionError::ProviderRejection {
            provider: LanguageModelProviderName::new("OpenRouter"),
            status,
            code: Some(code.to_string()),
            message: "Provider returned error".to_string(),
            retry_after: None,
            category,
        }
    }

    /// expect: "Inference reports include cached prompt categories and preserve provider cost" [P8]
    #[test]
    fn completion_usage_includes_cached_tokens() {
        let mut accumulator = super::StreamAccumulator::new("fixture".into());
        accumulator
            .process_event(Ok(
                language_model_core::LanguageModelCompletionEvent::UsageUpdate(
                    language_model_core::TokenUsage {
                        input_tokens: 4,
                        output_tokens: 7,
                        cache_creation_input_tokens: 3,
                        cache_read_input_tokens: 5,
                    },
                ),
            ))
            .expect("usage event");
        let result = accumulator.into_result();
        assert_eq!(result.usage.prompt_tokens, 12);
        assert_eq!(result.usage.total_tokens, 19);
        assert!(result.usage.reported);
    }

    #[test]
    fn completion_requires_explicit_terminal_stop() {
        let mut incomplete = super::StreamAccumulator::new("test-model".to_string());
        incomplete
            .process_event(Ok(language_model_core::LanguageModelCompletionEvent::Text(
                "partial JSON".to_string(),
            )))
            .expect("text event");
        assert!(matches!(
            incomplete.ensure_terminal_stop(),
            Err(InferenceError::Connection(_))
        ));
        assert_eq!(incomplete.into_result().finish_reason, "missing_stop");

        let mut complete = super::StreamAccumulator::new("test-model".to_string());
        complete
            .process_event(Ok(language_model_core::LanguageModelCompletionEvent::Stop(
                language_model_core::StopReason::EndTurn,
            )))
            .expect("terminal stop event");
        complete
            .ensure_terminal_stop()
            .expect("explicit terminal stop");
        assert_eq!(complete.into_result().finish_reason, "stop");
    }

    #[test]
    fn tool_call_truncation_maps_to_non_transient_generation_error() {
        // Mirrors D36 (see DIVERGENCE.md): a generation stream cut mid-tool-call reaches
        // MCP-server inference as a Generation error whose detail names the
        // tool and the cut, with no "classification: transient" marker —
        // matching the zed-side non-retryable classification.
        let error = LanguageModelCompletionError::ToolCallTruncated {
            tool_name: "corpus_query".to_string(),
            json_parse_error: "EOF while parsing a value at line 1 column 9".to_string(),
            raw_input_chars: 9,
        };
        let inference_error = super::inference_error_from_completion(error);
        let InferenceError::Generation(detail) = &inference_error else {
            panic!("truncation must map to a Generation error");
        };
        assert!(detail.contains("corpus_query"));
        assert!(detail.contains("truncated mid-JSON"));
        assert!(!detail.contains("classification: transient"));
        assert!(!super::is_transient_inference_failure(&inference_error));
    }

    // ── Provider-rejection detail preservation (D43-adjacent, bridge path) ──

    #[test]
    fn completion_error_detail_carries_rejection_wire_fields() {
        // The 2026-09-10 incident class: without enrichment, a rejection's
        // Display is the wire message only — 402/429/502/statusless all read
        // "Provider returned error". The detail must carry every preserved
        // wire field plus the retryability class.
        let rejection = provider_rejection(
            Some(http_client::StatusCode::BAD_GATEWAY),
            "502",
            ProviderErrorCategory::InternalServer,
        );
        let detail = super::completion_error_detail(&rejection);
        assert!(detail.contains("OpenRouter"));
        assert!(detail.contains("502"));
        assert!(detail.contains("InternalServer"));
        assert!(detail.contains("transient"));
        assert!(detail.contains("Provider returned error"));
    }

    #[test]
    fn completion_error_detail_marks_statusless_rejections_permanent() {
        // Mid-stream rejections carry no HTTP status; a code mapping to no
        // known category is permanent-class — the sub-second failure
        // signature from the incident log.
        let rejection = provider_rejection(None, "499", ProviderErrorCategory::Other);
        let detail = super::completion_error_detail(&rejection);
        assert!(detail.contains("none (mid-stream rejection)"));
        assert!(detail.contains("499"));
        assert!(detail.contains("Other"));
        assert!(detail.contains("permanent"));
    }

    #[test]
    fn completion_auth_rejection_maps_to_typed_auth_error() {
        let rejection = LanguageModelCompletionError::ProviderRejection {
            provider: LanguageModelProviderName::new("OpenRouter"),
            status: Some(http_client::StatusCode::UNAUTHORIZED),
            code: Some("401".to_string()),
            message: "invalid credential".to_string(),
            retry_after: None,
            category: ProviderErrorCategory::Authentication,
        };
        assert!(matches!(
            super::inference_error_from_completion(rejection),
            InferenceError::Auth(_)
        ));
    }

    /// expect: "Permanent completion failures preserve the operator action they require"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: completion fails through configuration, model, or non-retryable provider paths
    /// post: each path maps to its distinct permanent-failure category
    #[test]
    fn permanent_completion_errors_preserve_typed_categories() {
        let configuration = super::inference_error_from_completion(
            LanguageModelCompletionError::DataRetentionConsentRequired {
                model_name: "retained-model".to_string(),
            },
        );
        assert!(matches!(configuration, InferenceError::NotConfigured(_)));
        assert_eq!(
            super::permanent_inference_failure(&configuration).map(|(kind, _)| kind),
            Some(hkask_regulation::InferencePermanentFailureKind::Configuration)
        );

        let model = super::inference_error_from_completion(
            LanguageModelCompletionError::ProviderRejection {
                provider: LanguageModelProviderName::new("OpenRouter"),
                status: Some(http_client::StatusCode::NOT_FOUND),
                code: Some("404".to_string()),
                message: "model not found".to_string(),
                retry_after: None,
                category: ProviderErrorCategory::EndpointNotFound,
            },
        );
        assert!(matches!(model, InferenceError::Model(_)));
        assert_eq!(
            super::permanent_inference_failure(&model).map(|(kind, _)| kind),
            Some(hkask_regulation::InferencePermanentFailureKind::Model)
        );

        let provider = super::inference_error_from_completion(LanguageModelCompletionError::Other(
            anyhow::anyhow!("permanent provider failure"),
        ));
        assert!(matches!(provider, InferenceError::Generation(_)));
        assert_eq!(
            super::permanent_inference_failure(&provider).map(|(kind, _)| kind),
            Some(hkask_regulation::InferencePermanentFailureKind::Provider)
        );
    }

    /// expect: "A missing provider credential remains an authorization failure and never quarantines inference"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: three sequential provider streams fail because their API key is absent
    /// post: the circuit remains closed and all three failures are observable as authorization receipts
    #[gpui::test]
    async fn missing_api_key_failures_do_not_open_the_transient_circuit(
        cx: &mut gpui::TestAppContext,
    ) {
        let (port, fake, model, _task) =
            test_port(cx, Duration::from_secs(300), 1, test_resilience_config());

        for attempt_index in 0..3 {
            let attempt_port = port.clone();
            let prompt = format!("missing-key-{attempt_index}");
            let attempt = cx.spawn(async move |_cx| {
                attempt_port
                    .generate(&prompt, &LLMParameters::default(), None)
                    .await
            });
            cx.run_until_parked();
            fake.send_last_error(
                &model,
                LanguageModelCompletionError::NoApiKey {
                    provider: LanguageModelProviderName::new("OpenRouter"),
                },
            );
            cx.run_until_parked();
            assert!(matches!(attempt.await, Err(InferenceError::Auth(_))));
        }

        let observation = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
            .await
            .expect("in-process resilience observation");
        assert_eq!(
            observation.snapshot.circuit_state,
            hkask_regulation::InferenceCircuitState::Closed
        );
        assert_eq!(observation.permanent_failures.len(), 3);
        assert!(observation.permanent_failures.iter().all(|receipt| {
            receipt.kind == hkask_regulation::InferencePermanentFailureKind::Authorization
        }));
    }

    /// expect: "An unobserved inference receipt backlog is bounded and names the lost interval"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: 260 permanent failures and one circuit transition occur while the cursor stays at zero
    /// post: 256 events remain observable, gap names 1..=5, and the next cursor acknowledges the rest
    #[gpui::test]
    async fn inference_observation_overflow_is_bounded_and_names_lost_ids(
        cx: &mut gpui::TestAppContext,
    ) {
        let (port, _fake, _model, _task) =
            test_port(cx, Duration::from_secs(300), 1, test_resilience_config());

        for index in 0..260u64 {
            let permit = port
                .resilience
                .admit()
                .expect("closed circuit admits observation setup");
            permit.complete(
                false,
                false,
                Some((
                    hkask_regulation::InferencePermanentFailureKind::Provider,
                    format!("failure {index}"),
                )),
            );
        }
        for _ in 0..test_resilience_config().transient_failure_threshold {
            let permit = port
                .resilience
                .admit()
                .expect("closed circuit admits transition setup");
            permit.complete(false, true, None);
        }

        let observation = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
            .await
            .expect("in-process resilience observation");

        assert_eq!(
            observation.gap,
            Some(hkask_regulation::InferenceObservationGap {
                first_lost_id: 1,
                last_lost_id: 5,
            })
        );
        assert_eq!(observation.permanent_failures.len(), 255);
        assert_eq!(
            observation
                .permanent_failures
                .first()
                .map(|receipt| receipt.id),
            Some(6)
        );
        assert_eq!(
            observation
                .permanent_failures
                .last()
                .map(|receipt| receipt.id),
            Some(260)
        );
        assert_eq!(observation.interventions.len(), 1);
        assert_eq!(
            observation.interventions.first().map(|receipt| receipt.id),
            Some(261)
        );
        assert_eq!(observation.next_cursor, 261);

        let partial = hkask_regulation::InferenceResilienceSource::observe_since(&port, 3)
            .await
            .expect("partial-cursor observation");
        assert_eq!(
            partial.gap,
            Some(hkask_regulation::InferenceObservationGap {
                first_lost_id: 4,
                last_lost_id: 5,
            }),
            "only the unacknowledged part of the interval is reported"
        );

        let retried = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
            .await
            .expect("retry from the same cursor");
        assert_eq!(
            retried.gap, observation.gap,
            "an unacknowledged overflow remains reportable"
        );
        assert_eq!(retried.permanent_failures.len(), 255);
        assert_eq!(retried.interventions.len(), 1);

        let acknowledged = hkask_regulation::InferenceResilienceSource::observe_since(&port, 261)
            .await
            .expect("acknowledged observation");
        assert_eq!(acknowledged.gap, None);
        assert!(acknowledged.permanent_failures.is_empty());
        assert!(acknowledged.interventions.is_empty());
        assert_eq!(acknowledged.next_cursor, 261);
    }

    #[test]
    fn completion_error_detail_passes_non_rejections_through() {
        let transport = LanguageModelCompletionError::Other(anyhow::anyhow!("transport error"));
        assert_eq!(
            super::completion_error_detail(&transport),
            "transport error"
        );
    }

    #[gpui::test]
    async fn mid_stream_rejection_surfaces_wire_detail_through_the_port(
        cx: &mut gpui::TestAppContext,
    ) {
        // Behavioral pin of the mid-stream conversion site: a ProviderRejection
        // arriving mid-stream must reach the MCP-server caller as
        // InferenceError::Generation carrying the wire fields, not the bare
        // "Provider returned error" Display.
        let (port, fake, model, _task) =
            test_port(cx, Duration::from_secs(300), 2, test_resilience_config());

        let generate =
            cx.spawn(async move |_cx| port.generate("test", &LLMParameters::default(), None).await);
        // Let the request reach the fake and open its stream.
        cx.run_until_parked();
        fake.send_last_error(
            &model,
            provider_rejection(
                Some(http_client::StatusCode::BAD_GATEWAY),
                "502",
                ProviderErrorCategory::InternalServer,
            ),
        );
        cx.run_until_parked();

        let Err(error) = generate.await else {
            panic!("the injected stream error must fail the generate call");
        };
        let InferenceError::Generation(detail) = error else {
            panic!("mid-stream rejection must surface as Generation, got: {error:?}");
        };
        assert!(detail.contains("OpenRouter"));
        assert!(detail.contains("502"));
        assert!(detail.contains("InternalServer"));
        assert!(detail.contains("Provider returned error"));
    }

    /// expect: "Repeated transient provider failures open the live inference circuit"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: three sequential requests receive retryable provider rejections
    /// post: the next request fails before dispatch with `InferenceError::CircuitOpen`
    /// [P2] Constraining: automatic control is bounded to reversible admission denial
    #[gpui::test]
    async fn transient_provider_storm_opens_live_inference_circuit(cx: &mut gpui::TestAppContext) {
        let (port, fake, model, _task) =
            test_port(cx, Duration::from_secs(300), 2, test_resilience_config());

        for attempt_index in 0..3 {
            let attempt_port = port.clone();
            let prompt = format!("test-{attempt_index}");
            let attempt = cx.spawn(async move |_cx| {
                attempt_port
                    .generate(&prompt, &LLMParameters::default(), None)
                    .await
            });
            cx.run_until_parked();
            fake.send_last_error(
                &model,
                provider_rejection(
                    Some(http_client::StatusCode::BAD_GATEWAY),
                    "502",
                    ProviderErrorCategory::InternalServer,
                ),
            );
            cx.run_until_parked();
            assert!(matches!(attempt.await, Err(InferenceError::Generation(_))));
        }

        assert!(matches!(
            port.generate("blocked", &LLMParameters::default(), None)
                .await,
            Err(InferenceError::CircuitOpen(_))
        ));
    }

    /// expect: "A successful half-open inference probe restores live service"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: one transient failure opens a zero-delay test circuit
    /// post: one probe reaches the provider, succeeds, and closes the observed circuit
    #[gpui::test]
    async fn successful_live_half_open_probe_closes_circuit(cx: &mut gpui::TestAppContext) {
        let (port, fake, model, _task) = test_port(
            cx,
            Duration::from_secs(300),
            1,
            crate::InferenceResilienceConfig {
                transient_failure_threshold: 1,
                open_duration: Duration::ZERO,
            },
        );

        let failed_port = port.clone();
        let failed = cx.spawn(async move |_cx| {
            failed_port
                .generate("failure", &LLMParameters::default(), None)
                .await
        });
        cx.run_until_parked();
        fake.send_last_error(
            &model,
            provider_rejection(
                Some(http_client::StatusCode::BAD_GATEWAY),
                "502",
                ProviderErrorCategory::InternalServer,
            ),
        );
        cx.run_until_parked();
        assert!(matches!(failed.await, Err(InferenceError::Generation(_))));

        let probe_port = port.clone();
        let probe = cx.spawn(async move |_cx| {
            probe_port
                .generate("probe", &LLMParameters::default(), None)
                .await
        });
        cx.run_until_parked();
        fake.send_last_event(
            &model,
            language_model_core::LanguageModelCompletionEvent::Stop(
                language_model_core::StopReason::EndTurn,
            ),
        );
        fake.end_last(&model);
        cx.run_until_parked();
        assert!(probe.await.is_ok());

        let observation = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
            .await
            .expect("in-process resilience observation");
        assert_eq!(
            observation.snapshot.circuit_state,
            hkask_regulation::InferenceCircuitState::Closed
        );
        let transitions: Vec<_> = observation
            .interventions
            .iter()
            .map(|receipt| receipt.kind)
            .collect();
        assert_eq!(
            transitions,
            vec![
                hkask_regulation::InferenceInterventionKind::CircuitOpened,
                hkask_regulation::InferenceInterventionKind::CircuitHalfOpened,
                hkask_regulation::InferenceInterventionKind::CircuitClosed,
            ]
        );
    }

    /// expect: "Repeated inference deadlines open the live circuit before more work dispatches"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: three sequential requests exceed the admission-to-completion deadline
    /// post: the next request fails before dispatch with `InferenceError::CircuitOpen`
    #[gpui::test]
    async fn timeout_storm_opens_live_inference_circuit(cx: &mut gpui::TestAppContext) {
        let (port, _fake, _model, _task) =
            test_port(cx, Duration::from_secs(2), 1, test_resilience_config());

        for attempt_index in 0..3 {
            let attempt_port = port.clone();
            let prompt = format!("timeout-{attempt_index}");
            let attempt = cx.spawn(async move |_cx| {
                attempt_port
                    .generate(&prompt, &LLMParameters::default(), None)
                    .await
            });
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_secs(3));
            cx.run_until_parked();
            assert!(matches!(attempt.await, Err(InferenceError::Timeout(_))));
        }

        assert!(matches!(
            port.generate("blocked", &LLMParameters::default(), None)
                .await,
            Err(InferenceError::CircuitOpen(_))
        ));
    }

    /// expect: "A request-scoped timeout hint overrides the global deadline"
    /// [P1] Motivating: the workload class that knows its horizon sets its
    ///       own budget — batch OCR queues past the chat-oriented global.
    /// pre: the global deadline is 600s; the request hints 2s.
    /// post: the request times out at the hint, not the global.
    #[gpui::test]
    async fn request_timeout_hint_overrides_the_global_deadline(cx: &mut gpui::TestAppContext) {
        let (port, _fake, _model, _task) =
            test_port(cx, Duration::from_secs(600), 1, test_resilience_config());
        let mut params = LLMParameters::default();
        params.timeout_hint_secs = Some(2);
        let attempt_port = port.clone();
        let attempt =
            cx.spawn(async move |_cx| attempt_port.generate("hinted", &params, None).await);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(
            matches!(attempt.await, Err(InferenceError::Timeout(_))),
            "the 2s hint must fire before the 600s global"
        );
    }

    /// expect: "A request timeout hint above the server maximum is capped"
    /// [P2] Constraining: a misbehaving client cannot request unbounded waits.
    /// pre: the hint requests 999999s.
    /// post: the deadline fires at the 1800s server cap.
    #[gpui::test]
    async fn request_timeout_hint_is_capped_at_the_server_maximum(cx: &mut gpui::TestAppContext) {
        let (port, _fake, _model, _task) =
            test_port(cx, Duration::from_secs(600), 1, test_resilience_config());
        let mut params = LLMParameters::default();
        params.timeout_hint_secs = Some(999_999);
        let attempt_port = port.clone();
        let attempt =
            cx.spawn(async move |_cx| attempt_port.generate("uncapped-hint", &params, None).await);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1801));
        cx.run_until_parked();
        assert!(
            matches!(attempt.await, Err(InferenceError::Timeout(_))),
            "the hint must be capped at {}s, not the requested 999999s",
            super::MAX_REQUEST_TIMEOUT_HINT_SECS
        );
    }

    /// expect: "A zero timeout hint cannot disable the server deadline"
    /// [P1] Motivating: `timeout_hint_secs` is caller-supplied; a zero must
    ///       not turn `Duration::from_secs(0)` into a disabled deadline that
    ///       pins an admission permit indefinitely.
    /// pre: the server deadline is 600s; the request hints 0.
    /// post: the request carries the server deadline, exactly as with no hint.
    #[gpui::test]
    async fn zero_request_timeout_hint_uses_the_server_deadline(cx: &mut gpui::TestAppContext) {
        let (port, _fake, _model, _task) =
            test_port(cx, Duration::from_secs(600), 1, test_resilience_config());
        let no_hint = port.admit(None).expect("admit without hint");
        let server_deadline = no_hint
            .deadline
            .as_ref()
            .map(|deadline| deadline.expires_at)
            .expect("server deadline is enabled");
        drop(no_hint);

        let zero_hint = port.admit(Some(0)).expect("zero hint is not rejected");
        let zero_deadline = zero_hint
            .deadline
            .as_ref()
            .map(|deadline| deadline.expires_at)
            .expect("a zero hint must not disable the deadline");
        assert_eq!(
            zero_deadline, server_deadline,
            "Some(0) must be treated exactly like None"
        );
        drop(zero_hint);

        // Only the server configuration may disable a deadline.
        let (disabled_port, _fake, _model, _task) =
            test_port(cx, Duration::ZERO, 1, test_resilience_config());
        assert!(
            disabled_port
                .admit(Some(0))
                .expect("zero hint with disabled server timeout")
                .deadline
                .is_none(),
            "the server's zero timeout remains the only way to disable the deadline"
        );
        assert!(
            disabled_port
                .admit(Some(5))
                .expect("a real hint still creates a deadline")
                .deadline
                .is_some(),
            "a positive caller hint may enable a deadline even when the server disabled its own"
        );
    }

    /// expect: "Permanent provider failures remain visible without tripping transient resilience"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: a provider returns a non-retryable rejection
    /// post: the circuit stays closed and a permanent-failure receipt is observable
    #[gpui::test]
    async fn permanent_provider_failure_is_observed_without_opening_circuit(
        cx: &mut gpui::TestAppContext,
    ) {
        let (port, fake, model, _task) =
            test_port(cx, Duration::from_secs(300), 2, test_resilience_config());
        let attempt_port = port.clone();
        let attempt = cx.spawn(async move |_cx| {
            attempt_port
                .generate("permanent", &LLMParameters::default(), None)
                .await
        });
        cx.run_until_parked();
        fake.send_last_error(
            &model,
            provider_rejection(None, "499", ProviderErrorCategory::Other),
        );
        cx.run_until_parked();
        assert!(matches!(attempt.await, Err(InferenceError::Generation(_))));

        let observation = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
            .await
            .expect("in-process resilience observation");
        assert_eq!(
            observation.snapshot.circuit_state,
            hkask_regulation::InferenceCircuitState::Closed
        );
        assert_eq!(observation.permanent_failures.len(), 1);
        assert_eq!(
            observation
                .permanent_failures
                .first()
                .map(|receipt| receipt.kind),
            Some(hkask_regulation::InferencePermanentFailureKind::Provider)
        );
    }

    #[test]
    fn establishment_errors_route_through_the_detail_helper() {
        // The establishment path (stream_completion returning Err before any
        // events) cannot be driven with a ProviderRejection through
        // FakeLanguageModel (its forbidden-request path hardcodes an `Other`
        // error), so the wiring is pinned structurally. The needle
        // is assembled from pieces so this test's own source cannot satisfy
        // it.
        let source = include_str!("inference_chat.rs");
        let needle = concat!("map_err(inference_error_from_", "completion)");
        assert!(
            source.contains(needle),
            "the stream-establishment path must preserve typed provider classification"
        );
    }

    // ── build_request_with_images: image attachment targeting ───────────
    //
    // Images must attach only to the last "user" role message, never to
    // "tool" role messages. The old negation matching (`!= "system" &&
    // != "assistant"`) would match "tool" as a user message and attach
    // images to it. Positive matching on `== "user"` fixes this.
    //
    // We test via `build_request` which delegates to
    // `build_request_with_images` with an empty images slice. To test the
    // image-attachment logic directly, we need to verify the `rposition`
    // predicate. Since `build_request_with_images` is private, we test the
    // behavioral contract: a message array with a "tool" role message
    // followed by a "user" message must attach images only to the "user"
    // message, not the "tool" message.

    #[test]
    fn rposition_user_predicate_excludes_tool_role() {
        // This is a pure logic test for the predicate used in
        // build_request_with_images. The predicate is `m.role == "user"`.
        // A "tool" message must NOT match.
        //
        // The bug scenario: a "tool" message appears AFTER the last "user"
        // message. The old negation predicate (`!= "system" && != "assistant"`)
        // would match the "tool" message as the last non-system/non-assistant,
        // attaching images to it instead of the user message.
        let messages = [
            ChatMessage::system("system prompt"),
            ChatMessage::user("user question"),
            ChatMessage {
                role: "assistant".to_string(),
                content: "assistant response".to_string(),
            },
            ChatMessage {
                role: "tool".to_string(),
                content: "tool output".to_string(),
            },
        ];

        // The new predicate `m.role == "user"` must find index 1 (the user
        // message), not index 3 (the "tool" message).
        let last_user_idx = messages.iter().rposition(|m| m.role.as_str() == "user");
        assert_eq!(last_user_idx, Some(1));

        // The old predicate `m.role != "system" && m.role != "assistant"`
        // would find index 3 (the "tool" message) — this is the bug.
        let old_predicate_idx = messages
            .iter()
            .rposition(|m| m.role.as_str() != "system" && m.role.as_str() != "assistant");
        assert_eq!(old_predicate_idx, Some(3)); // would match "tool" — the bug
    }

    // ── concurrency semaphore bounds in-flight inference calls ─────────
    //
    // Regression test for the 300s timeout storm. Without the semaphore,
    // `LanguageModelInferencePort::new` spawned a detached `cx.spawn` per
    // request with no bound. A caller firing on a fixed cadence accumulated
    // 100+ in-flight tasks on the GPUI foreground executor, which thrashed
    // and timed out. The `max_concurrency` setting (default 96) was dead —
    // read into the struct but never consumed.
    //
    // This test fires 5 requests with `max_concurrency = 2` against a
    // `FakeLanguageModel` that never completes streams on its own. The
    // semaphore must block the 3rd request from reaching `stream_completion`,
    // so `completion_count()` (open stream senders) must never exceed 2.
    #[gpui::test]
    async fn concurrency_semaphore_bounds_in_flight_calls(cx: &mut gpui::TestAppContext) {
        let (port, fake, model, _task) =
            test_port(cx, Duration::from_secs(300), 2, test_resilience_config());

        // Start 4 calls
        // Fire 5 non-streaming requests. Each returns a future that resolves
        // when the reply arrives — but the FakeLanguageModel never completes
        // streams, so these futures stay pending. The semaphore should block
        // requests 3-5 from reaching `stream_completion`.
        //
        // We join all 5 futures in a single spawned task so they are polled
        // concurrently by the foreground executor. Without spawning, the
        // returned `BoxFuture`s are never polled and the requests never reach
        // the receiver task.
        let _all_requests = cx.spawn(async move |_cx| {
            let futs: Vec<_> = (0..5)
                .map(|_| {
                    port.generate(
                        "test",
                        &hkask_types::template::LLMParameters::default(),
                        None,
                    )
                })
                .collect();
            // Drive all 5 concurrently. They will all stay pending because
            // the FakeLanguageModel never completes streams.
            futures_util::future::join_all(futs).await
        });

        // Let the foreground executor drain the spawned tasks. The first 2
        // acquire permits and reach `stream_completion`; the remaining 3 block
        // on `semaphore.acquire().await`.
        cx.run_until_parked();

        // Only 2 streams should be open — the semaphore blocked the rest.
        assert_eq!(
            fake.completion_count(),
            2,
            "max_concurrency=2 must bound in-flight stream_completion calls to 2; \
             got {} — the semaphore is not enforcing the limit",
            fake.completion_count()
        );

        // Close one fake stream — regardless of its terminal validity, dropping
        // the request releases a permit and allows the 3rd request through.
        let first_request = fake
            .pending_completions_for(&model)
            .into_iter()
            .next()
            .unwrap();
        fake.end_stream(&model, &first_request);
        cx.run_until_parked();

        assert_eq!(
            fake.completion_count(),
            2,
            "after completing one stream, the next queued request should acquire \
             the released permit — expected 2 open streams, got {}",
            fake.completion_count()
        );
    }

    /// expect: "Queue wait and stalled stream drain share the admission deadline" [P1]
    #[gpui::test]
    async fn queued_and_established_requests_share_deadline(cx: &mut gpui::TestAppContext) {
        let (port, fake, _model, _receiver) =
            test_port(cx, Duration::from_secs(2), 1, test_resilience_config());
        let first = {
            let port = port.clone();
            cx.spawn(async move |_| {
                port.generate("first", &LLMParameters::default(), None)
                    .await
            })
        };
        let queued = {
            let port = port.clone();
            cx.spawn(async move |_| {
                port.generate("queued", &LLMParameters::default(), None)
                    .await
            })
        };
        cx.run_until_parked();
        assert_eq!(fake.completion_count(), 1);
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(matches!(first.await, Err(InferenceError::Timeout(_))));
        assert!(matches!(queued.await, Err(InferenceError::Timeout(_))));
        assert_eq!(
            fake.completion_count(),
            1,
            "expired queued request must never dispatch"
        );
        assert_eq!(port.in_flight.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(port.admission.available_permits(), 2);
    }

    /// expect: "Streaming deadlines start at admission, even before the receiver polls, and cover the drain" [P1]
    #[gpui::test]
    async fn streaming_deadline_covers_unpolled_queue_and_drain(cx: &mut gpui::TestAppContext) {
        use futures_util::StreamExt;
        for poll_receiver in [false, true] {
            let (port, fake, _model, _receiver) =
                test_port(cx, Duration::from_secs(2), 1, test_resilience_config());
            let mut stream = port.generate_stream("stream", &LLMParameters::default(), None);
            assert_eq!(port.admission.available_permits(), 1);
            if poll_receiver {
                cx.run_until_parked();
                assert_eq!(fake.completion_count(), 1);
            }
            // advance_clock runs ready tasks first; advance only the clock to
            // exercise admission before the receiver's first poll.
            cx.dispatcher
                .scheduler()
                .clock()
                .advance(Duration::from_secs(3));
            cx.run_until_parked();
            assert!(matches!(
                stream.next().await,
                Some(Err(InferenceError::Timeout(_)))
            ));
            assert!(stream.next().await.is_none());
            assert_eq!(fake.completion_count(), usize::from(poll_receiver));
            assert_eq!(port.in_flight.load(std::sync::atomic::Ordering::Relaxed), 0);
            assert_eq!(port.admission.available_permits(), 2);
        }
    }

    /// expect: "Disabled deadlines still allow cancellation to release active work" [P1]
    #[gpui::test]
    async fn streaming_cancellation_releases_permits_with_disabled_deadline(
        cx: &mut gpui::TestAppContext,
    ) {
        let (port, _fake, _model, _receiver) =
            test_port(cx, Duration::ZERO, 1, test_resilience_config());
        let stream = port.generate_stream("stream", &LLMParameters::default(), None);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(3600));
        cx.run_until_parked();
        assert_eq!(port.in_flight.load(std::sync::atomic::Ordering::Relaxed), 1);
        drop(stream);
        cx.run_until_parked();
        assert_eq!(port.in_flight.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(port.admission.available_permits(), 2);
    }

    // ── tool_choice: Any for the structured result protocol ─────────────
    //
    // When a structured-output tool (emit_result) is offered, the built
    // request must carry tool_choice: Any ("required" in OpenAI's API) so
    // the provider enforces a tool call instead of prose — the executor
    // extracts args from tool_calls[0], and parse_json_response cannot
    // recover JSON from free text. Without tools, tool_choice must stay
    // None: forcing a tool call when no tool was offered is an invalid
    // request.
    #[gpui::test]
    async fn structured_emit_result_remains_required(cx: &mut gpui::TestAppContext) {
        let (port, _fake, _model, _task) =
            test_port(cx, Duration::from_secs(300), 2, test_resilience_config());

        let messages = [ChatMessage::user(
            "Execute the instructions above.".to_string(),
        )];
        let parameters = LLMParameters::default();
        let tools = [ChatToolDefinition {
            tool_type: "function".to_string(),
            function: ChatToolFunction {
                name: "emit_result".to_string(),
                description: "Emit the structured result.".to_string(),
                parameters: serde_json::json!({
                    "type": "object",
                    "properties": {},
                }),
            },
        }];

        let with_tools = port.build_request(&messages, &parameters, Some(&tools));
        assert!(
            matches!(with_tools.tool_choice, Some(LanguageModelToolChoice::Any)),
            "a sole structured result tool must remain required"
        );

        let empty_tools = port.build_request(&messages, &parameters, Some(&[]));
        assert!(empty_tools.tool_choice.is_none());
        let without_tools = port.build_request(&messages, &parameters, None);
        assert!(
            without_tools.tool_choice.is_none(),
            "without tools, tool_choice must be None — forcing a tool call \
             with no tools offered would make the request invalid"
        );
    }
}
