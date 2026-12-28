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

use futures::{FutureExt, StreamExt};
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

use hkask_regulation::inference_circuit::{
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
        use hkask_regulation::inference_circuit::CircuitState;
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
        Box<dyn futures::Stream<Item = Result<InferenceStreamChunk, InferenceError>> + Send>,
    > {
        let lifetime = match self.admit(timeout_hint_secs) {
            Ok(lifetime) => lifetime,
            Err(error) => return Box::pin(futures::stream::once(async { Err(error) })),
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
            return Box::pin(futures::stream::once(async {
                Err(InferenceError::Connection(
                    "inference stream channel closed".into(),
                ))
            }));
        }
        Box::pin(futures::stream::unfold(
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
        Box<dyn futures::Stream<Item = Result<InferenceStreamChunk, InferenceError>> + Send + '_>,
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
        Box<dyn futures::Stream<Item = Result<InferenceStreamChunk, InferenceError>> + Send + '_>,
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
        Box<dyn futures::Stream<Item = Result<InferenceStreamChunk, InferenceError>> + Send + '_>,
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
        use hkask_regulation::inference_circuit::{CircuitState, CircuitTransition};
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
mod tests;
