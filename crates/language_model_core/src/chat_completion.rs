//! Wire types and event mapping for streaming responses of OpenAI-compatible
//! Chat Completions APIs.
//!
//! Multiple providers (OpenAI, OpenRouter, LM Studio, llama.cpp, and various
//! OpenAI-compatible proxies) share this format, so the types are deliberately
//! lenient: every field a consumer does not strictly require is optional or
//! defaulted, because real-world providers routinely omit fields or send
//! explicit `null`s where the OpenAI reference implementation would not.

use crate::util::{fix_streamed_json, parse_tool_arguments, tool_call_truncation_error};
use crate::{
    LanguageModelCompletionError, LanguageModelCompletionEvent, LanguageModelToolUse,
    LanguageModelToolUseInput, StopReason, TokenUsage,
};
use collections::HashMap;
use futures::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::pin::Pin;

/// Upper bound on the arguments accumulated for one streamed tool call.
///
/// A model that loses count while emitting a long repetitive argument (a
/// 606-byte form can stream out as hundreds of kilobytes of repeated
/// fragments) would otherwise grow this buffer without bound. The bound is
/// deliberately aligned with the largest single tool argument the harness
/// admits today — the `lisp_eval` source ceiling (`hkask_lisp::MAX_SOURCE_BYTES`,
/// 64 KiB) — so an oversized call is cut off and reported instead of being
/// buffered to completion and rejected later by the tool.
const MAX_TOOL_CALL_ARGUMENTS_BYTES: usize = 65_536;

/// A single decoded Chat Completions stream chunk: either an event or a
/// provider error envelope (`{"error": {...}}`).
///
/// The error payload is generic so providers with richer error envelopes
/// (e.g. OpenRouter) can preserve their extra fields.
#[derive(Serialize, Debug)]
#[serde(untagged)]
pub enum ResponseStreamResult<E = ResponseStreamError> {
    Ok(ResponseStreamEvent),
    Err { error: E },
}

/// `#[derive(Deserialize)]` with `#[serde(untagged)]` is avoided here because
/// untagged enums report unhelpful errors ("data did not match any variant")
/// and, with the lenient event type below, would silently swallow error
/// envelopes as empty events. Instead:
///
/// * A non-null top-level `error` field decodes as an error, taking
///   precedence over any event payload in the same chunk.
/// * A chunk with a `choices` or `usage` field decodes as an event,
///   preserving the underlying deserialization error message on failure.
/// * Anything else (e.g. non-standard error envelopes like `{"detail": ...}`
///   or `{"object": "error", ...}`) is rejected so it surfaces as a stream
///   error instead of being silently dropped as an empty event.
impl<'de, E> Deserialize<'de> for ResponseStreamResult<E>
where
    E: serde::de::DeserializeOwned,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        match value.get("error") {
            Some(error) if !error.is_null() => {
                let error = E::deserialize(error).map_err(serde::de::Error::custom)?;
                Ok(ResponseStreamResult::Err { error })
            }
            _ => {
                if value.get("choices").is_none() && value.get("usage").is_none() {
                    return Err(serde::de::Error::custom(format!(
                        "unrecognized chat completion stream chunk: {value}"
                    )));
                }
                let event =
                    ResponseStreamEvent::deserialize(&value).map_err(serde::de::Error::custom)?;
                Ok(ResponseStreamResult::Ok(event))
            }
        }
    }
}

/// The error payload most OpenAI-compatible providers send inside an
/// `{"error": {...}}` envelope.
#[derive(Serialize, Deserialize, Debug)]
pub struct ResponseStreamError {
    #[serde(default, deserialize_with = "deserialize_error_code")]
    pub code: Option<String>,
    #[serde(default, rename = "type")]
    pub error_type: Option<String>,
    pub message: String,
}

fn deserialize_error_code<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match Value::deserialize(deserializer)? {
        Value::String(code) => Some(code),
        Value::Number(code) => Some(code.to_string()),
        _ => None,
    })
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct ResponseStreamEvent {
    /// Usage-only chunks from some providers omit `choices` entirely or send
    /// an explicit `null` instead of an empty array.
    #[serde(default, deserialize_with = "null_as_default")]
    pub choices: Vec<ChoiceDelta>,
    pub usage: Option<Usage>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ChoiceDelta {
    #[serde(default, deserialize_with = "null_as_default")]
    pub index: u32,
    pub delta: Option<ResponseMessageDelta>,
    pub finish_reason: Option<String>,
}

/// Deserializes a missing field or an explicit `null` as the type's default,
/// honoring this module's leniency guarantee for fields that are not
/// themselves optional.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Serialize, Deserialize, Debug, Default, Eq, PartialEq)]
pub struct ResponseMessageDelta {
    pub content: Option<ResponseContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    /// Reasoning text as sent by OpenRouter and compatible providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    /// Reasoning text as sent by DeepSeek-style providers and `llama-server`
    /// (when started with a reasoning format, e.g. `--reasoning-format deepseek`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCallChunk>>,
    /// Provider-defined structured reasoning metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_details: Option<Value>,
}

/// Incremental content, which may change representation between chunks.
#[derive(Clone, Serialize, Debug, Eq, PartialEq)]
#[serde(untagged)]
pub enum ResponseContent {
    Text(String),
    Parts(Vec<ResponseContentPart>),
}

impl<'de> Deserialize<'de> for ResponseContent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        if value.is_array() {
            Vec::<ResponseContentPart>::deserialize(value)
                .map(Self::Parts)
                .map_err(serde::de::Error::custom)
        } else {
            String::deserialize(value)
                .map(Self::Text)
                .map_err(serde::de::Error::custom)
        }
    }
}

/// Text and reasoning blocks carried by compatible streaming APIs.
#[derive(Clone, Serialize, Deserialize, Debug, Eq, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseContentPart {
    Text { text: String },
    Thinking { thinking: Vec<ResponseThinkingPart> },
}

/// A text fragment within a structured reasoning block.
#[derive(Clone, Serialize, Deserialize, Debug, Eq, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseThinkingPart {
    Text { text: String },
}

#[derive(Serialize, Deserialize, Debug, Eq, PartialEq)]
pub struct ToolCallChunk {
    /// `None` when the provider omits the index, sends `null`, or sends a
    /// negative sentinel such as `-1` (#42584).
    #[serde(
        default,
        deserialize_with = "lenient_index",
        skip_serializing_if = "Option::is_none"
    )]
    pub index: Option<usize>,
    pub id: Option<String>,

    // There is also an optional `type` field that would determine if a
    // function is there. Sometimes this streams in with the `function` before
    // it streams in the `type`
    pub function: Option<FunctionChunk>,
}

/// Treats an explicit `null` and negative sentinels like `-1` (#42584) as an
/// absent index rather than a malformed chunk.
fn lenient_index<'de, D>(deserializer: D) -> Result<Option<usize>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<i64>::deserialize(deserializer)?.and_then(|index| usize::try_from(index).ok()))
}

#[derive(Serialize, Deserialize, Debug, Eq, PartialEq)]
pub struct FunctionChunk {
    pub name: Option<String>,
    pub arguments: Option<String>,
    /// Provider-defined metadata required to replay a reasoning tool call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
pub struct Usage {
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    // zed-kask: D20 — preserve observed cost across every compatible provider.
    /// Prompt-cache usage when reported by the provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens_details: Option<PromptTokensDetails>,
}

/// Reports prompt-cache token usage from compatible providers.
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
pub struct PromptTokensDetails {
    /// Tokens read from a prompt cache.
    pub cached_tokens: Option<u64>,
    /// Tokens written to a prompt cache.
    pub cache_write_tokens: Option<u64>,
}

impl Usage {
    /// Converts to a [`TokenUsage`] update, splitting cache reads and writes
    /// out of `prompt_tokens` when the provider reports them.
    ///
    /// Returns `None` unless both `prompt_tokens` and `completion_tokens` are
    /// present, because a partial usage object carries no usable totals.
    pub fn token_usage(&self) -> Option<TokenUsage> {
        let prompt_tokens = self.prompt_tokens?;
        let completion_tokens = self.completion_tokens?;
        let details = self.prompt_tokens_details.as_ref();
        let cache_creation_input_tokens = details
            .and_then(|details| details.cache_write_tokens)
            .unwrap_or(0);
        let cache_read_input_tokens = details
            .and_then(|details| details.cached_tokens)
            .unwrap_or(0);
        Some(TokenUsage {
            input_tokens: prompt_tokens
                .saturating_sub(cache_creation_input_tokens)
                .saturating_sub(cache_read_input_tokens),
            output_tokens: completion_tokens,
            cache_creation_input_tokens,
            cache_read_input_tokens,
        })
    }
}

/// Accumulates structured reasoning metadata from compatible providers.
///
/// Array entries are matched by `index` and then `id`. Fragmented `text`,
/// `summary`, and `data` fields are concatenated while other non-null fields
/// replace their previous values.
///
/// # Examples
///
/// ```
/// use language_model_core::chat_completion::ReasoningDetailsAccumulator;
/// use serde_json::json;
///
/// let mut accumulator = ReasoningDetailsAccumulator::default();
/// accumulator.push(json!([{"index": 0, "text": "first "}]));
/// let details = accumulator
///     .push(json!([{"index": 0, "text": "second"}]))
///     .expect("non-empty reasoning details");
///
/// assert_eq!(details[0]["text"], "first second");
/// ```
#[derive(Debug, Default)]
pub struct ReasoningDetailsAccumulator {
    accumulated: Option<Value>,
}

impl ReasoningDetailsAccumulator {
    /// Merges `chunk` and returns the updated metadata snapshot.
    ///
    /// `null` and empty arrays do not replace previously accumulated metadata
    /// and return `None`.
    pub fn push(&mut self, chunk: Value) -> Option<Value> {
        match chunk {
            Value::Null => None,
            Value::Array(chunks) if chunks.is_empty() => None,
            Value::Array(chunks) => {
                let mut details = match self.accumulated.take() {
                    Some(Value::Array(details)) => details,
                    _ => Vec::new(),
                };
                for chunk in chunks {
                    merge_reasoning_detail(&mut details, chunk);
                }
                let accumulated = Value::Array(details);
                self.accumulated = Some(accumulated.clone());
                Some(accumulated)
            }
            chunk => {
                self.accumulated = Some(chunk.clone());
                Some(chunk)
            }
        }
    }
}

fn merge_reasoning_detail(details: &mut Vec<Value>, chunk: Value) {
    let index = chunk.get("index").and_then(Value::as_u64);
    let target_index = index
        .and_then(|index| {
            details
                .iter()
                .position(|detail| detail.get("index").and_then(Value::as_u64) == Some(index))
        })
        .or_else(|| {
            let id = chunk.get("id").and_then(Value::as_str)?;
            details
                .iter()
                .position(|detail| detail.get("id").and_then(Value::as_str) == Some(id))
        });
    let Some(target_index) = target_index else {
        details.push(chunk);
        return;
    };
    let (Some(target), Some(chunk)) = (details[target_index].as_object_mut(), chunk.as_object())
    else {
        return;
    };
    for (key, value) in chunk {
        if matches!(key.as_str(), "text" | "summary" | "data")
            && let Some(fragment) = value.as_str()
            && let Some(existing) = target.get(key).and_then(Value::as_str)
        {
            target.insert(key.clone(), Value::String(format!("{existing}{fragment}")));
        } else if !value.is_null() {
            target.insert(key.clone(), value.clone());
        }
    }
}

#[derive(Default)]
struct RawToolCall {
    index: Option<usize>,
    id: String,
    name: String,
    arguments: String,
    thought_signature: Option<String>,
    /// Set once the accumulated arguments hit `MAX_TOOL_CALL_ARGUMENTS_BYTES`;
    /// further fragments are dropped and the call is reported as oversized.
    oversized: bool,
}

/// Accumulates streamed tool calls, matching chunks by their ID and index when
/// both are present. Either value alone is unreliable because some providers
/// omit indices (#42584), reuse indices, or repeat IDs across parallel calls.
#[derive(Default)]
struct ToolCallAccumulator {
    calls: Vec<RawToolCall>,
    calls_by_index: HashMap<usize, usize>,
}

#[derive(Debug, thiserror::Error)]
#[error(
    "cannot unambiguously attribute a tool call chunk to one of the \
     {calls_in_flight} tool calls in progress"
)]
struct AmbiguousToolCallChunk {
    calls_in_flight: usize,
}

impl ToolCallAccumulator {
    /// Returns the call `chunk` belongs to, creating it if the chunk starts
    /// a new call. Fails rather than guessing (and corrupting arguments) when
    /// the available identity matches multiple calls in flight.
    fn entry(&mut self, chunk: &ToolCallChunk) -> Result<&mut RawToolCall, AmbiguousToolCallChunk> {
        let id = chunk.id.as_deref().filter(|id| !id.is_empty());
        let call = match (id, chunk.index) {
            (Some(id), index) => self.call_for_id(id, index)?,
            (None, Some(index)) => self.call_for_index(index),
            (None, None) => match self.calls.len() {
                0 => self.new_call(),
                1 => 0,
                calls_in_flight => return Err(AmbiguousToolCallChunk { calls_in_flight }),
            },
        };
        Ok(&mut self.calls[call])
    }

    fn call_for_id(
        &mut self,
        id: &str,
        index: Option<usize>,
    ) -> Result<usize, AmbiguousToolCallChunk> {
        let known_call = match index {
            Some(index) => self
                .calls
                .iter()
                .rposition(|call| call.id == id && call.index == Some(index))
                .or_else(|| {
                    // A new ID continues the call at its index only while that
                    // call is anonymous; a different ID means the index was
                    // reused for another parallel call.
                    let call = self.calls_by_index.get(&index).copied()?;
                    self.calls[call].id.is_empty().then_some(call)
                })
                .or_else(|| {
                    self.calls
                        .iter()
                        .rposition(|call| call.id == id && call.index.is_none())
                }),
            None => {
                let matching_calls = self.calls.iter().filter(|call| call.id == id).count();
                if matching_calls > 1 {
                    return Err(AmbiguousToolCallChunk {
                        calls_in_flight: matching_calls,
                    });
                }
                self.calls
                    .iter()
                    .position(|call| call.id == id)
                    .or_else(|| {
                        // Some providers send the ID only partway through a call.
                        (self.calls.len() == 1 && self.calls[0].id.is_empty()).then_some(0)
                    })
            }
        };
        let call = known_call.unwrap_or_else(|| self.new_call());
        if self.calls[call].id.is_empty() {
            self.calls[call].id = id.to_string();
        }
        if let Some(index) = index {
            self.calls[call].index = Some(index);
            self.calls_by_index.insert(index, call);
        }
        Ok(call)
    }

    fn call_for_index(&mut self, index: usize) -> usize {
        match self.calls_by_index.get(&index) {
            Some(&call) => call,
            None => {
                let call = self.new_call();
                self.calls[call].index = Some(index);
                self.calls_by_index.insert(index, call);
                call
            }
        }
    }

    fn new_call(&mut self) -> usize {
        self.calls.push(RawToolCall::default());
        self.calls.len() - 1
    }

    /// Removes and returns every call, in the order they appeared in the stream.
    fn drain(&mut self) -> impl Iterator<Item = RawToolCall> + '_ {
        self.calls_by_index.clear();
        self.calls.drain(..)
    }
}

/// Maps a stream of Chat Completions chunks to [`LanguageModelCompletionEvent`]s.
///
/// This is shared by every provider that speaks an OpenAI-compatible Chat
/// Completions dialect (OpenAI, OpenAI-compatible endpoints, OpenRouter,
/// LM Studio, llama.cpp, Bedrock/Mantle, and others), so its behavior must
/// stay provider-neutral: any provider-specific interpretation belongs in the
/// provider's own adapter before or after this mapping.
pub struct ChatCompletionEventMapper {
    tool_calls: ToolCallAccumulator,
    refused: bool,
    tool_call_accumulation_failed: bool,
    reasoning_details: ReasoningDetailsAccumulator,
}

impl ChatCompletionEventMapper {
    pub fn new() -> Self {
        Self {
            tool_calls: ToolCallAccumulator::default(),
            refused: false,
            tool_call_accumulation_failed: false,
            reasoning_details: ReasoningDetailsAccumulator::default(),
        }
    }

    pub fn map_stream<E>(
        mut self,
        events: Pin<Box<dyn Send + Stream<Item = Result<ResponseStreamEvent, E>>>>,
    ) -> impl Stream<Item = Result<LanguageModelCompletionEvent, LanguageModelCompletionError>>
    where
        E: Into<LanguageModelCompletionError>,
    {
        events.flat_map(move |event| {
            futures::stream::iter(match event {
                Ok(event) => self.map_event(event),
                Err(error) => vec![Err(error.into())],
            })
        })
    }

    /// zed-kask: D36 — the first accumulated call whose arguments ended
    /// mid-JSON (an EOF-classified parse failure): the transport-cut
    /// signature at stream end, under any finish reason. Classification
    /// lives in the shared `tool_call_truncation_error` primitive
    /// (`util.rs`) so every provider mapper door uses one discriminator.
    /// Empty arguments are not a signature (a genuine no-argument call is
    /// indistinguishable from a cut before any argument text arrived), so
    /// they still drain and are the tool boundary's problem, not the
    /// mapper's.
    fn first_eof_truncated_tool_call(&self) -> Option<LanguageModelCompletionError> {
        self.tool_calls
            .calls
            .iter()
            .filter(|call| !call.oversized)
            .find_map(|call| tool_call_truncation_error(&call.name, &call.arguments))
    }

    /// zed-kask: D36 — record an EOF-classified mid-JSON cut as the typed
    /// truncation error: nothing is dispatched, the accumulator is cleared
    /// so no later event revives the batch, and the caller returns without
    /// a stop event so the turn cannot end cleanly.
    fn push_truncation(
        &mut self,
        events: &mut Vec<Result<LanguageModelCompletionEvent, LanguageModelCompletionError>>,
        truncation: LanguageModelCompletionError,
    ) {
        if let LanguageModelCompletionError::ToolCallTruncated {
            tool_name,
            json_parse_error,
            raw_input_chars,
        } = &truncation
        {
            log::warn!(
                "tool call '{}' arguments ended mid-JSON ({}): classifying the stream \
                 as truncated and dispatching nothing ({} chars of arguments received)",
                tool_name,
                json_parse_error,
                raw_input_chars,
            );
        }
        self.tool_call_accumulation_failed = true;
        self.tool_calls = ToolCallAccumulator::default();
        events.push(Err(truncation));
    }

    pub fn map_event(
        &mut self,
        event: ResponseStreamEvent,
    ) -> Vec<Result<LanguageModelCompletionEvent, LanguageModelCompletionError>> {
        let mut events = Vec::new();
        if let Some(token_usage) = event.usage.as_ref().and_then(|usage| usage.token_usage()) {
            events.push(Ok(LanguageModelCompletionEvent::UsageUpdate(token_usage)));
        }

        let Some(choice) = event.choices.first() else {
            return events;
        };

        if let Some(delta) = choice.delta.as_ref() {
            self.refused |= delta.refusal.as_ref().is_some_and(|text| !text.is_empty());
            if let Some(reasoning_details) = delta.reasoning_details.clone()
                && let Some(reasoning_details) = self.reasoning_details.push(reasoning_details)
            {
                events.push(Ok(LanguageModelCompletionEvent::ReasoningDetails(
                    reasoning_details,
                )));
            }
            // Gateways can mirror the same reasoning delta in both fields.
            if let Some(reasoning) = delta
                .reasoning
                .as_ref()
                .filter(|text| !text.is_empty())
                .or(delta.reasoning_content.as_ref())
            {
                push_thinking_event(reasoning.clone(), &mut events);
            }
            if let Some(content) = delta.content.as_ref() {
                match content {
                    ResponseContent::Text(text) => {
                        if !text.is_empty() {
                            events.push(Ok(LanguageModelCompletionEvent::Text(text.clone())));
                        }
                    }
                    ResponseContent::Parts(parts) => {
                        for part in parts {
                            match part {
                                ResponseContentPart::Text { text } => {
                                    if !text.is_empty() {
                                        events.push(Ok(LanguageModelCompletionEvent::Text(
                                            text.clone(),
                                        )));
                                    }
                                }
                                ResponseContentPart::Thinking { thinking } => {
                                    for ResponseThinkingPart::Text { text } in thinking {
                                        push_thinking_event(text.clone(), &mut events);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if !self.tool_call_accumulation_failed
                && let Some(tool_calls) = delta.tool_calls.as_ref()
            {
                for tool_call in tool_calls {
                    let entry = match self.tool_calls.entry(tool_call) {
                        Ok(entry) => entry,
                        Err(error) => {
                            self.tool_call_accumulation_failed = true;
                            self.tool_calls = ToolCallAccumulator::default();
                            events.push(Err(anyhow::Error::new(error).into()));
                            break;
                        }
                    };

                    if let Some(function) = tool_call.function.as_ref() {
                        if let Some(name) = function.name.clone()
                            && !name.is_empty()
                        {
                            entry.name = name;
                        }

                        if let Some(arguments) = function.arguments.clone() {
                            // Providers differ on delta shape: most stream
                            // incremental fragments, but some re-send the
                            // arguments accumulated so far as a cumulative
                            // snapshot. Once a call trips MAX_TOOL_CALL_ARGUMENTS_BYTES,
                            // drop every subsequent fragment without growing `entry.arguments`.
                            if entry.oversized {
                                // Already cut off; ignore subsequent fragments.
                            } else if !entry.arguments.is_empty()
                                && arguments.len() > entry.arguments.len()
                                && arguments.starts_with(&entry.arguments)
                                && serde_json::from_str::<serde_json::Value>(&format!(
                                    "{}{}",
                                    entry.arguments, arguments
                                ))
                                .is_err()
                            {
                                if arguments.len() > MAX_TOOL_CALL_ARGUMENTS_BYTES {
                                    entry.oversized = true;
                                } else {
                                    entry.arguments = arguments;
                                }
                            } else if entry.arguments.len().saturating_add(arguments.len())
                                > MAX_TOOL_CALL_ARGUMENTS_BYTES
                            {
                                // A runaway argument (a model that lost count
                                // mid-emission) is cut off here rather than
                                // buffered to completion; the drain reports it.
                                entry.oversized = true;
                            } else {
                                entry.arguments.push_str(&arguments);
                            }
                        }

                        if let Some(thought_signature) = function.thought_signature.clone() {
                            entry.thought_signature = Some(thought_signature);
                        }
                    }

                    if !entry.oversized && !entry.id.is_empty() && !entry.name.is_empty() {
                        if let Ok(input) =
                            serde_json::from_str::<Value>(&fix_streamed_json(&entry.arguments))
                        {
                            events.push(Ok(LanguageModelCompletionEvent::ToolUse(
                                LanguageModelToolUse {
                                    id: entry.id.clone().into(),
                                    name: entry.name.as_str().into(),
                                    is_input_complete: false,
                                    input: LanguageModelToolUseInput::Json(input),
                                    raw_input: entry.arguments.clone(),
                                    thought_signature: entry.thought_signature.clone(),
                                },
                            )));
                        }
                    }
                }
            }
        }

        // zed-kask: D36 — some providers finish tool calls with "stop" or
        // "error" (live 2026-10-14: OpenRouter emitted complete tool calls
        // followed by finish_reason="error", which left all tool calls at
        // is_input_complete=false and flushed them as "Tool canceled by user").
        // Reuse the normal drain without reviving calls rejected as ambiguous —
        // and classify any EOF-truncated argument fragment as truncation,
        // dispatching nothing and emitting no stop event.
        let finish_reason = match choice.finish_reason.as_deref() {
            Some(reason @ ("stop" | "error"))
                if !self.tool_call_accumulation_failed && !self.tool_calls.calls.is_empty() =>
            {
                if let Some(found) = self.first_eof_truncated_tool_call() {
                    self.push_truncation(&mut events, found);
                    return events;
                }
                log::warn!(
                    "finish_reason={reason:?} but {} tool calls were accumulated; draining",
                    self.tool_calls.calls.len()
                );
                Some("tool_calls")
            }
            finish_reason => finish_reason,
        };

        match finish_reason {
            Some(reason) if reason == "content_filter" || self.refused => {
                events.push(Ok(LanguageModelCompletionEvent::Stop(StopReason::Refusal(
                    Some(crate::RefusalDetails {
                        reason: if reason == "content_filter" {
                            "content_filter"
                        } else {
                            "refusal"
                        }
                        .into(),
                        categories: Vec::new(),
                        stage: Some(crate::RefusalStage::Output),
                    }),
                ))));
            }
            Some("stop") => {
                events.push(Ok(LanguageModelCompletionEvent::Stop(StopReason::EndTurn)));
            }
            Some("tool_calls") => {
                if !self.tool_call_accumulation_failed {
                    // zed-kask: D36 — an EOF-classified fragment under a
                    // genuine tool_calls finish is the same cut (the
                    // 2026-09-27 storm came through this door): classify as
                    // truncation, dispatch nothing, emit no stop. A runaway
                    // argument is reported first — a capped argument string
                    // is necessarily an incomplete JSON fragment, so the
                    // truncation classifier would otherwise mask the real
                    // cause (the bound, not a transport cut).
                    for call in self.tool_calls.calls.iter().filter(|call| call.oversized) {
                        events.push(Ok(LanguageModelCompletionEvent::ToolUseJsonParseError {
                            id: call.id.clone().into(),
                            tool_name: call.name.clone().into(),
                            raw_input: call.arguments.clone().into(),
                            json_parse_error: format!(
                                "tool call arguments exceeded the {} byte bound and were cut off; \
                                 the call was not executed — resend it with smaller arguments",
                                MAX_TOOL_CALL_ARGUMENTS_BYTES
                            ),
                        }));
                    }
                    if let Some(found) = self.first_eof_truncated_tool_call() {
                        self.push_truncation(&mut events, found);
                        return events;
                    }
                    events.extend(self.tool_calls.drain().filter(|call| !call.oversized).map(
                        |tool_call| match parse_tool_arguments(&tool_call.arguments) {
                            Ok(input) => Ok(LanguageModelCompletionEvent::ToolUse(
                                LanguageModelToolUse {
                                    id: tool_call.id.clone().into(),
                                    name: tool_call.name.as_str().into(),
                                    is_input_complete: true,
                                    input: LanguageModelToolUseInput::Json(input),
                                    raw_input: tool_call.arguments.clone(),
                                    thought_signature: tool_call.thought_signature.clone(),
                                },
                            )),
                            Err(error) => Ok(LanguageModelCompletionEvent::ToolUseJsonParseError {
                                id: tool_call.id.into(),
                                tool_name: tool_call.name.into(),
                                raw_input: tool_call.arguments.clone().into(),
                                json_parse_error: error.to_string(),
                            }),
                        },
                    ));
                }

                events.push(Ok(LanguageModelCompletionEvent::Stop(StopReason::ToolUse)));
            }
            Some("length") => {
                events.push(Ok(LanguageModelCompletionEvent::Stop(
                    StopReason::MaxTokens,
                )));
            }
            Some(stop_reason) => {
                log::error!("Unexpected chat completion stop_reason: {stop_reason:?}",);
                events.push(Ok(LanguageModelCompletionEvent::Stop(StopReason::EndTurn)));
            }
            None => {}
        }

        events
    }
}

fn push_thinking_event(
    text: String,
    events: &mut Vec<Result<LanguageModelCompletionEvent, LanguageModelCompletionError>>,
) {
    if !text.is_empty() {
        events.push(Ok(LanguageModelCompletionEvent::Thinking {
            text,
            signature: None,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LanguageModelToolUse;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn maps_mistral_mixed_content_stream() -> anyhow::Result<()> {
        let chunks = [
            json!({"choices":[{"delta":{"content":""}}]}),
            json!({"choices":[{"delta":{"content":[{"type":"thinking","thinking":[{"type":"text","text":"Hello"}]}]}}]}),
            json!({"choices":[{"delta":{"content":[{"type":"thinking","thinking":[{"type":"text","text":" there friend.\""}],"closed":true}]}}]}),
            json!({"choices":[{"delta":{"content":[{"type":"thinking","thinking":[]},{"type":"text","text":"Hello there friend"}]}}]}),
            json!({"choices":[{"delta":{"content":"."},"finish_reason":"stop"}],"usage":{"prompt_tokens":9,"completion_tokens":347,"total_tokens":356}}),
        ];
        let mut mapper = ChatCompletionEventMapper::new();
        let mut events = Vec::new();
        for chunk in chunks {
            let ResponseStreamResult::Ok(chunk) =
                serde_json::from_value::<ResponseStreamResult>(chunk)?
            else {
                anyhow::bail!("expected a completion chunk");
            };
            events.extend(
                mapper
                    .map_event(chunk)
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()?,
            );
        }
        assert_eq!(
            events,
            vec![
                LanguageModelCompletionEvent::Thinking {
                    text: "Hello".into(),
                    signature: None,
                },
                LanguageModelCompletionEvent::Thinking {
                    text: " there friend.\"".into(),
                    signature: None,
                },
                LanguageModelCompletionEvent::Text("Hello there friend".into()),
                LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
                    input_tokens: 9,
                    output_tokens: 347,
                    ..Default::default()
                }),
                LanguageModelCompletionEvent::Text(".".into()),
                LanguageModelCompletionEvent::Stop(StopReason::EndTurn),
            ]
        );
        Ok(())
    }

    fn parse(chunk: &str) -> ResponseStreamResult {
        serde_json::from_str::<ResponseStreamResult>(chunk).unwrap()
    }

    fn expect_event(chunk: &str) -> ResponseStreamEvent {
        match parse(chunk) {
            ResponseStreamResult::Ok(event) => event,
            ResponseStreamResult::Err { .. } => panic!("expected an event, got an error: {chunk}"),
        }
    }

    #[test]
    fn parses_usage_only_chunk_with_null_prompt_cache_tokens() {
        let event = expect_event(
            r#"{"choices":[],"usage":{"prompt_tokens":5,"completion_tokens":3,"total_tokens":8,"prompt_tokens_details":{"cached_tokens":0,"cache_write_tokens":null}}}"#,
        );
        let details = event.usage.unwrap().prompt_tokens_details.unwrap();
        assert_eq!(details.cached_tokens, Some(0));
        assert_eq!(details.cache_write_tokens, None);
    }

    #[test]
    fn parses_chunk_without_choices() {
        let event = expect_event(r#"{"usage":{"total_tokens":8}}"#);
        assert!(event.choices.is_empty());
        assert_eq!(event.usage.unwrap().total_tokens, Some(8));
    }

    #[test]
    fn parses_explicit_nulls_for_non_optional_fields() {
        let event = expect_event(
            r#"{"choices":[{"index":null,"delta":{"tool_calls":[{"index":null,"id":"call_1","function":null}]},"finish_reason":null}],"usage":null}"#,
        );
        let choice = &event.choices[0];
        assert_eq!(choice.index, 0);
        let tool_call = &choice.delta.as_ref().unwrap().tool_calls.as_ref().unwrap()[0];
        assert_eq!(tool_call.index, None);
        assert_eq!(tool_call.id.as_deref(), Some("call_1"));

        let event = expect_event(r#"{"choices":null,"usage":{"total_tokens":8}}"#);
        assert!(event.choices.is_empty());
        assert_eq!(event.usage.unwrap().total_tokens, Some(8));
    }

    #[test]
    fn parses_empty_usage_object() {
        let event = expect_event(r#"{"choices":[],"usage":{}}"#);
        let usage = event.usage.unwrap();
        assert_eq!(usage.prompt_tokens, None);
        assert_eq!(usage.total_tokens, None);
    }

    #[test]
    fn parses_tool_call_chunk_without_index() {
        let event = expect_event(
            r#"{"choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"id":"call_1","type":"function","function":{"name":"edit_file","arguments":""}}]}}]}"#,
        );
        let mut choices = event.choices;
        let delta = choices.remove(0).delta.unwrap();
        let tool_call = delta.tool_calls.unwrap().remove(0);
        assert_eq!(tool_call.index, None);
        assert_eq!(tool_call.id.as_deref(), Some("call_1"));
        assert_eq!(
            tool_call.function.unwrap().name.as_deref(),
            Some("edit_file")
        );
    }

    // MiniMax has sent `index: -1` on every tool call chunk (#42584).
    #[test]
    fn parses_negative_tool_call_index_as_absent() {
        let event = expect_event(
            r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":-1,"id":"call_1","function":{"name":"edit_file","arguments":"{}"}}]}}]}"#,
        );
        let tool_call = &event.choices[0]
            .delta
            .as_ref()
            .unwrap()
            .tool_calls
            .as_ref()
            .unwrap()[0];
        assert_eq!(tool_call.index, None);
        assert_eq!(tool_call.id.as_deref(), Some("call_1"));
    }

    #[test]
    fn parses_error_envelope() {
        match parse(r#"{"error":{"message":"quota exceeded"}}"#) {
            ResponseStreamResult::Err { error } => assert_eq!(error.message, "quota exceeded"),
            ResponseStreamResult::Ok(_) => panic!("expected an error"),
        }
    }

    #[test]
    fn parses_custom_error_payload() {
        #[derive(Deserialize)]
        struct CustomError {
            code: u16,
            message: String,
        }

        let chunk = r#"{"error":{"code":429,"message":"slow down"}}"#;
        match serde_json::from_str::<ResponseStreamResult<CustomError>>(chunk).unwrap() {
            ResponseStreamResult::Err { error } => {
                assert_eq!(error.code, 429);
                assert_eq!(error.message, "slow down");
            }
            ResponseStreamResult::Ok(_) => panic!("expected an error"),
        }
    }

    #[test]
    fn error_takes_precedence_over_event_payload() {
        match parse(r#"{"error":{"message":"boom"},"choices":[{"delta":{"content":"hi"}}]}"#) {
            ResponseStreamResult::Err { error } => assert_eq!(error.message, "boom"),
            ResponseStreamResult::Ok(_) => panic!("expected an error"),
        }
    }

    #[test]
    fn rejects_unrecognized_chunks() {
        for chunk in [
            r#"{"detail":"Internal Server Error"}"#,
            r#"{"object":"error","message":"engine overloaded","code":50302}"#,
            r#""catastrophe""#,
        ] {
            let error = serde_json::from_str::<ResponseStreamResult>(chunk).unwrap_err();
            assert!(
                error.to_string().contains("unrecognized"),
                "expected {chunk} to be rejected, got: {error}"
            );
        }
    }

    #[test]
    fn null_error_field_is_not_an_error() {
        let event = expect_event(r#"{"error":null,"choices":[{"delta":{"content":"hi"}}]}"#);
        assert_eq!(
            event.choices[0].delta.as_ref().unwrap().content.as_ref(),
            Some(&ResponseContent::Text("hi".into()))
        );
    }

    #[test]
    fn token_usage_requires_both_totals() {
        let usage = Usage {
            prompt_tokens: Some(10),
            completion_tokens: None,
            ..Default::default()
        };
        assert!(usage.token_usage().is_none());
    }

    #[test]
    fn token_usage_splits_cache_tokens_out_of_prompt_tokens() {
        let usage = Usage {
            prompt_tokens: Some(12),
            completion_tokens: Some(7),
            total_tokens: Some(19),
            prompt_tokens_details: Some(PromptTokensDetails {
                cached_tokens: Some(5),
                cache_write_tokens: Some(3),
            }),
        };
        let token_usage = usage.token_usage().unwrap();
        assert_eq!(token_usage.input_tokens, 4);
        assert_eq!(token_usage.output_tokens, 7);
        assert_eq!(token_usage.cache_creation_input_tokens, 3);
        assert_eq!(token_usage.cache_read_input_tokens, 5);
    }

    #[test]
    fn reports_the_underlying_field_error() {
        let error = serde_json::from_str::<ResponseStreamResult>(
            r#"{"choices":[{"index":0,"delta":{"content":42}}]}"#,
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(
            !message.contains("did not match any variant"),
            "expected a specific error, got: {message}"
        );
        assert!(
            message.contains("invalid type"),
            "expected the underlying field error, got: {message}"
        );
    }

    fn map_completion_events(
        events: Vec<ResponseStreamEvent>,
    ) -> Vec<LanguageModelCompletionEvent> {
        let mut mapper = ChatCompletionEventMapper::new();
        let mut all_events = Vec::new();
        for event in events {
            all_events.extend(mapper.map_event(event));
        }
        all_events
            .into_iter()
            .map(|event| event.expect("valid completion event"))
            .collect()
    }

    /// Like [`map_completion_events`], but preserves stream errors instead
    /// of panicking on them, so truncation tests can assert on the `Err`
    /// items.
    fn map_completion_results(
        events: Vec<ResponseStreamEvent>,
    ) -> Vec<Result<LanguageModelCompletionEvent, LanguageModelCompletionError>> {
        let mut mapper = ChatCompletionEventMapper::new();
        let mut all_events = Vec::new();
        for event in events {
            all_events.extend(mapper.map_event(event));
        }
        all_events
    }

    #[test]
    fn stream_maps_stop_with_tool_calls_to_tool_use_stop() {
        // zed-kask: D36 — GLM emits "stop" even after streaming tool calls.
        let chunks = serde_json::from_value(json!([
            {"choices": [{"delta": {
                "tool_calls": [{"index": 0, "id": "call_1", "function": {
                    "name": "corpus_query", "arguments": "{\"query\":",
                    "thought_signature": "signature"
                }}],
                "reasoning_details": [{"index": 0, "text": "first "}]
            }}]},
            {"choices": [{"delta": {
                "tool_calls": [{"index": 0, "function": {"arguments": "\"test\"}"}}],
                "reasoning_details": [{"index": 0, "text": "second"}]
            }}]},
            {"choices": [{"delta": {"reasoning_details": []}, "finish_reason": "stop"}],
             "usage": {"prompt_tokens": 10, "completion_tokens": 5, "cost": 0.001}}
        ]))
        .expect("valid streamed tool call");
        let events = map_completion_events(chunks);
        assert!(events.iter().any(|event| matches!(
            event,
            LanguageModelCompletionEvent::ReasoningDetails(details)
                if details[0]["text"] == "first second"
        )));
        assert!(matches!(
            events.as_slice(),
            [..,
                LanguageModelCompletionEvent::UsageUpdate(TokenUsage { .. }),
                LanguageModelCompletionEvent::ToolUse(tool_use),
                LanguageModelCompletionEvent::Stop(StopReason::ToolUse),
            ] if tool_use.is_input_complete
                && tool_use.id.to_string() == "call_1"
                && tool_use.name.as_ref() == "corpus_query"
                && tool_use.raw_input == r#"{"query":"test"}"#
                && tool_use.thought_signature.as_deref() == Some("signature")
        ));
        assert_eq!(events.iter().filter(|event| matches!(
            event, LanguageModelCompletionEvent::ToolUse(tool_use) if tool_use.is_input_complete
        )).count(), 1);
        assert!(!events.iter().any(|event| matches!(
            event,
            LanguageModelCompletionEvent::Stop(StopReason::EndTurn)
        )));
    }

    #[test]
    fn stop_with_truncated_tool_arguments_is_classified_as_truncated_not_a_clean_turn() {
        // zed-kask: D36 — a stream that ends mid-tool-call under
        // finish_reason="stop" is a truncated stream, not a tool-call
        // turn: it must surface as a typed truncation error naming the
        // tool and the cut, and must not end the turn with a stop event.
        // Supersedes stop_with_invalid_tool_arguments_surfaces_parse_error,
        // which pinned the fragment-drain contract this change removes.
        let event = serde_json::from_value(json!({"choices": [{
            "delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {
                "name": "corpus_query", "arguments": "{\"query\":"
            }}]},
            "finish_reason": "stop"
        }]}))
        .expect("valid stream envelope with incomplete arguments");
        let events = map_completion_results(vec![event]);
        assert!(matches!(
            events.last(),
            Some(Err(LanguageModelCompletionError::ToolCallTruncated {
                tool_name,
                json_parse_error,
                raw_input_chars: 9,
            })) if tool_name == "corpus_query"
                && json_parse_error.contains("EOF while parsing")
        ));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Ok(LanguageModelCompletionEvent::Stop(_))))
        );
    }

    #[test]
    fn truncated_tool_arguments_do_not_dispatch_a_defaulted_or_partial_call() {
        // zed-kask: D36 — the cut fragment must never reach a tool as a
        // complete (defaulted or partial) argument object, and must not
        // be handed to the run-with-invalid-json path either: it errors
        // at the boundary instead.
        let event = serde_json::from_value(json!({"choices": [{
            "delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {
                "name": "reg_query",
                "arguments": "{\"namespace\":\"reg.skill\",\"window_seconds\":24"
            }}]},
            "finish_reason": "stop"
        }]}))
        .expect("valid stream envelope with incomplete arguments");
        let events = map_completion_results(vec![event]);
        assert!(!events.iter().any(|event| matches!(
            event,
            Ok(LanguageModelCompletionEvent::ToolUse(tool_use)) if tool_use.is_input_complete
        )));
        assert!(!events.iter().any(|event| matches!(
            event,
            Ok(LanguageModelCompletionEvent::ToolUseJsonParseError { .. })
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            Err(LanguageModelCompletionError::ToolCallTruncated { tool_name, .. })
                if tool_name == "reg_query"
        )));
    }

    #[test]
    fn stop_with_one_truncated_call_truncates_the_whole_batch() {
        // zed-kask: D36 — a cut stream is unreliable as a batch: when any
        // accumulated call has incomplete arguments, none of the batch is
        // dispatched as complete input (partial streaming prefixes may
        // still be emitted during streaming, and are dropped when the
        // turn errors).
        let chunks = serde_json::from_value(json!([
            {"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "call_1", "function": {
                    "name": "corpus_query", "arguments": "{\"query\":\"test\"}"
                }},
                {"index": 1, "id": "call_2", "function": {
                    "name": "corpus_chunk", "arguments": "{\"path\":"
                }}
            ]}}]},
            {"choices": [{"finish_reason": "stop"}]}
        ]))
        .expect("valid mixed batch");
        let events = map_completion_results(chunks);
        assert!(!events.iter().any(|event| matches!(
            event,
            Ok(LanguageModelCompletionEvent::ToolUse(tool_use)) if tool_use.is_input_complete
        )));
        assert!(matches!(
            events.last(),
            Some(Err(LanguageModelCompletionError::ToolCallTruncated { tool_name, .. }))
                if tool_name == "corpus_chunk"
        ));
    }

    #[test]
    fn tool_calls_finish_with_syntax_error_arguments_still_surfaces_parse_error() {
        // zed-kask: D36 — the model-fault path is unchanged: a
        // finish_reason="tool_calls" with syntax-error JSON (complete
        // input, malformed — NOT an EOF fragment) is surfaced as a per-call
        // parse error inside a normal tool-call turn so the model can
        // correct its JSON. The EOF-fragment case is transport truncation
        // and is classified by the tests below.
        let event = serde_json::from_value(json!({"choices": [{
            "delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {
                "name": "corpus_query", "arguments": "{\"query\" \"test\"}"
            }}]},
            "finish_reason": "tool_calls"
        }]}))
        .expect("valid stream envelope with malformed arguments");
        let events = map_completion_results(vec![event]);
        assert!(matches!(events.as_slice(), [..,
            Ok(LanguageModelCompletionEvent::ToolUseJsonParseError { id, raw_input, .. }),
            Ok(LanguageModelCompletionEvent::Stop(StopReason::ToolUse)),
        ] if id.to_string() == "call_1" && raw_input.as_ref() == "{\"query\" \"test\"}"));
        assert!(!events.iter().any(|event| matches!(
            event, Ok(LanguageModelCompletionEvent::ToolUse(tool_use)) if tool_use.is_input_complete
        )));
    }

    #[test]
    fn tool_calls_finish_with_eof_fragment_is_classified_as_truncated() {
        // zed-kask: D36 — the 2026-09-27 truncation storm came through
        // this door (35 EOF parse failures in the pre-restart editor log,
        // zero stop-remap drain warns): a genuine
        // finish_reason="tool_calls" whose arguments ended mid-JSON is a
        // stream cut, not model fault. It must surface as the typed
        // truncation error, dispatch nothing, and not end as a clean
        // tool-call turn.
        let event = serde_json::from_value(json!({"choices": [{
            "delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {
                "name": "terminal", "arguments": "{\"command\":\"git stat"
            }}]},
            "finish_reason": "tool_calls"
        }]}))
        .expect("valid stream envelope with an EOF fragment");
        let events = map_completion_results(vec![event]);
        assert!(matches!(
            events.last(),
            Some(Err(LanguageModelCompletionError::ToolCallTruncated {
                tool_name,
                json_parse_error,
                ..
            })) if tool_name == "terminal"
                && json_parse_error.contains("EOF while parsing")
        ));
        assert!(!events.iter().any(|event| matches!(
            event, Ok(LanguageModelCompletionEvent::ToolUse(tool_use)) if tool_use.is_input_complete
        )));
        assert!(!events.iter().any(|event| matches!(
            event,
            Ok(LanguageModelCompletionEvent::ToolUseJsonParseError { .. })
        )));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Ok(LanguageModelCompletionEvent::Stop(_))))
        );
    }

    #[test]
    fn tool_calls_finish_with_eof_fragment_truncates_the_whole_batch() {
        // zed-kask: D36 — a cut stream is unreliable as a batch under
        // either finish reason: when any accumulated call has an EOF
        // fragment, none of the batch is dispatched as complete input.
        let chunks = serde_json::from_value(json!([
            {"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "call_1", "function": {
                    "name": "grep", "arguments": "{\"regex\":\"D36\",\"include_pattern\":\"*.rs\"}"
                }},
                {"index": 1, "id": "call_2", "function": {
                    "name": "read_file", "arguments": "{\"path\":\"crates/lang"
                }}
            ]}}]},
            {"choices": [{"finish_reason": "tool_calls"}]}
        ]))
        .expect("valid mixed batch");
        let events = map_completion_results(chunks);
        assert!(!events.iter().any(|event| matches!(
            event,
            Ok(LanguageModelCompletionEvent::ToolUse(tool_use)) if tool_use.is_input_complete
        )));
        assert!(matches!(
            events.last(),
            Some(Err(LanguageModelCompletionError::ToolCallTruncated { tool_name, .. }))
                if tool_name == "read_file"
        ));
    }

    #[test]
    fn stop_with_syntax_error_arguments_drains_as_model_fault_recovery() {
        // zed-kask: D36 — the EOF discriminator cuts both ways: a
        // syntax-error parse failure (complete input, malformed) under a
        // stop-remapped finish is model fault, not a cut, and keeps the
        // per-call parse-error recovery.
        let event = serde_json::from_value(json!({"choices": [{
            "delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {
                "name": "corpus_query", "arguments": "{\"query\" \"test\"}"
            }}]},
            "finish_reason": "stop"
        }]}))
        .expect("valid stream envelope with malformed arguments");
        let events = map_completion_results(vec![event]);
        assert!(matches!(events.as_slice(), [..,
            Ok(LanguageModelCompletionEvent::ToolUseJsonParseError { id, .. }),
            Ok(LanguageModelCompletionEvent::Stop(StopReason::ToolUse)),
        ] if id.to_string() == "call_1"));
        assert!(!events.iter().any(|event| matches!(
            event,
            Err(LanguageModelCompletionError::ToolCallTruncated { .. })
        )));
    }

    #[test]
    fn length_with_pending_tool_calls_remains_truncated() {
        // zed-kask: D36 — the stop workaround must never complete truncated input.
        let event = serde_json::from_value(json!({"choices": [{
            "delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {
                "name": "corpus_query", "arguments": "{\"query\":"
            }}]},
            "finish_reason": "length"
        }]}))
        .expect("valid truncated stream envelope");
        let events = map_completion_events(vec![event]);
        assert!(matches!(
            events.last(),
            Some(LanguageModelCompletionEvent::Stop(StopReason::MaxTokens))
        ));
        assert!(!events.iter().any(|event| matches!(
            event, LanguageModelCompletionEvent::ToolUse(tool_use) if tool_use.is_input_complete
        )));
    }

    #[test]
    fn stop_without_tool_calls_ends_turn() {
        let mut mapper = ChatCompletionEventMapper::new();
        let event = serde_json::from_value(json!({"choices": [{"finish_reason": "stop"}]}))
            .expect("valid stop chunk");
        assert!(matches!(
            mapper.map_event(event).as_slice(),
            [Ok(LanguageModelCompletionEvent::Stop(StopReason::EndTurn))]
        ));
    }

    #[test]
    fn error_finish_with_complete_tool_calls_drains_as_tool_use_stop() {
        // Live incident 2026-10-14 (kanban task b186ae67): OpenRouter emitted
        // complete tool-call arguments in delta chunks (which map_event emits
        // with is_input_complete=false) and then sent finish_reason="error" on
        // the trailing chunk. Because only finish_reason="stop" was remapped,
        // map_event logged "Unexpected chat completion stop_reason: \"error\""
        // and emitted Stop(EndTurn) without draining self.tool_calls — leaving
        // every tool call at is_input_complete=false, which
        // Thread::flush_pending_message then flushed as "Tool canceled by user".
        let chunks = serde_json::from_value(json!([
            {"choices": [{"delta": {"tool_calls": [
                {"index": 0, "id": "call_1", "function": {
                    "name": "read_file", "arguments": "{\"path\":\"src/lib.rs\"}"
                }},
                {"index": 1, "id": "call_2", "function": {
                    "name": "grep", "arguments": "{\"regex\":\"foo\"}"
                }}
            ]}}]},
            {"choices": [{"finish_reason": "error"}]}
        ]))
        .expect("valid stream chunks");
        let events = map_completion_results(chunks);
        let complete_calls: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Ok(LanguageModelCompletionEvent::ToolUse(tool_use))
                    if tool_use.is_input_complete =>
                {
                    Some(tool_use.name.as_ref())
                }
                _ => None,
            })
            .collect();
        assert_eq!(complete_calls, vec!["read_file", "grep"]);
        assert!(matches!(
            events.last(),
            Some(Ok(LanguageModelCompletionEvent::Stop(StopReason::ToolUse)))
        ));
    }

    #[test]
    fn error_finish_with_eof_fragment_is_classified_as_truncated() {
        // Companion to error_finish_with_complete_tool_calls_drains_as_tool_use_stop:
        // when finish_reason="error" arrives with an EOF-truncated argument
        // fragment, D36 classifies it as ToolCallTruncated (never Stop(EndTurn),
        // which would flush as "Tool canceled by user").
        let event = serde_json::from_value(json!({"choices": [{
            "delta": {"tool_calls": [{"index": 0, "id": "call_1", "function": {
                "name": "terminal", "arguments": "{\"command\":\"cargo test"
            }}]},
            "finish_reason": "error"
        }]}))
        .expect("valid stream envelope with an EOF fragment");
        let events = map_completion_results(vec![event]);
        assert!(matches!(
            events.last(),
            Some(Err(LanguageModelCompletionError::ToolCallTruncated {
                tool_name,
                ..
            })) if tool_name == "terminal"
        ));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Ok(LanguageModelCompletionEvent::Stop(_))))
        );
    }

    #[test]
    fn stream_maps_reasoning() {
        for (reasoning, reasoning_content, expected) in [
            (Some("thinking"), None, Some("thinking")),
            (None, Some("thinking"), Some("thinking")),
            (Some("thinking"), Some("thinking"), Some("thinking")),
            (Some("thinking"), Some("other"), Some("thinking")),
            (Some(""), Some("thinking"), Some("thinking")),
            (Some("thinking"), Some(""), Some("thinking")),
            (None, None, None),
            (Some(""), Some(""), None),
        ] {
            let mut mapper = ChatCompletionEventMapper::new();
            // Identical successive chunks are still distinct pieces of text.
            for _ in 0..2 {
                let events = mapper
                    .map_event(ResponseStreamEvent {
                        choices: vec![ChoiceDelta {
                            index: 0,
                            delta: Some(ResponseMessageDelta {
                                reasoning: reasoning.map(str::to_owned),
                                reasoning_content: reasoning_content.map(str::to_owned),
                                ..Default::default()
                            }),
                            finish_reason: None,
                        }],
                        ..Default::default()
                    })
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()
                    .expect("reasoning chunks should map successfully");

                assert_eq!(
                    events,
                    expected
                        .map(|text| LanguageModelCompletionEvent::Thinking {
                            text: text.into(),
                            signature: None,
                        })
                        .into_iter()
                        .collect::<Vec<_>>(),
                    "reasoning={reasoning:?}, reasoning_content={reasoning_content:?}"
                );
            }
        }
    }

    #[test]
    fn stream_maps_length_finish_reason_to_max_tokens_stop() {
        let events = map_completion_events(vec![ResponseStreamEvent {
            choices: vec![ChoiceDelta {
                index: 0,
                delta: None,
                finish_reason: Some("length".into()),
            }],
            usage: None,
        }]);

        assert_eq!(
            events,
            vec![LanguageModelCompletionEvent::Stop(StopReason::MaxTokens)]
        );
    }

    #[test]
    fn chat_refusals_preserve_reason_without_explanation() {
        for (finish_reason, refusal, expected_reason) in [
            ("content_filter", None, "content_filter"),
            ("stop", Some("private user text"), "refusal"),
        ] {
            let events = map_completion_events(vec![serde_json::from_value(json!({
                "choices": [{"index":0,"delta":{"refusal":refusal},"finish_reason":finish_reason}]
            })).unwrap()]);
            assert_eq!(
                events,
                vec![LanguageModelCompletionEvent::Stop(StopReason::Refusal(
                    Some(crate::RefusalDetails {
                        reason: expected_reason.into(),
                        categories: Vec::new(),
                        stage: Some(crate::RefusalStage::Output),
                    })
                )),]
            );
        }
    }

    #[test]
    fn chunk_without_choices_or_usage_maps_to_no_events() {
        let mut mapper = ChatCompletionEventMapper::new();
        assert!(mapper.map_event(ResponseStreamEvent::default()).is_empty());
    }

    #[test]
    fn usage_update_precedes_text_and_stop_events_from_the_same_chunk() {
        let mut mapper = ChatCompletionEventMapper::new();
        let events = mapper.map_event(ResponseStreamEvent {
            choices: vec![ChoiceDelta {
                index: 0,
                delta: Some(ResponseMessageDelta {
                    content: Some(ResponseContent::Text("Hello!".to_string())),
                    ..Default::default()
                }),
                finish_reason: Some("stop".to_string()),
            }],
            usage: Some(Usage {
                prompt_tokens: Some(11),
                completion_tokens: Some(7),
                total_tokens: Some(18),
                prompt_tokens_details: None,
            }),
        });

        assert!(matches!(
            events.as_slice(),
            [
                Ok(LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
                    input_tokens: 11,
                    output_tokens: 7,
                    cache_creation_input_tokens: 0,
                    cache_read_input_tokens: 0,
                })),
                Ok(LanguageModelCompletionEvent::Text(text)),
                Ok(LanguageModelCompletionEvent::Stop(StopReason::EndTurn)),
            ] if text == "Hello!"
        ));
    }

    #[test]
    fn usage_update_precedes_tool_use_and_stop_events_from_the_same_chunk() {
        let mut mapper = ChatCompletionEventMapper::new();
        let events = mapper.map_event(ResponseStreamEvent {
            choices: vec![ChoiceDelta {
                index: 0,
                delta: Some(ResponseMessageDelta {
                    tool_calls: Some(vec![ToolCallChunk {
                        index: Some(0),
                        id: Some("tool-call-id".to_string()),
                        function: Some(FunctionChunk {
                            name: Some("test_tool".to_string()),
                            arguments: Some(r#"{"value":1}"#.to_string()),
                            thought_signature: None,
                        }),
                    }]),
                    ..Default::default()
                }),
                finish_reason: Some("tool_calls".to_string()),
            }],
            usage: Some(Usage {
                prompt_tokens: Some(13),
                completion_tokens: Some(5),
                total_tokens: Some(18),
                prompt_tokens_details: None,
            }),
        });

        assert!(matches!(
            events.as_slice(),
            [
                Ok(LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
                    input_tokens: 13,
                    output_tokens: 5,
                    cache_creation_input_tokens: 0,
                    cache_read_input_tokens: 0,
                })),
                Ok(LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
                    is_input_complete: false,
                    ..
                })),
                Ok(LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
                    id,
                    name,
                    is_input_complete: true,
                    ..
                })),
                Ok(LanguageModelCompletionEvent::Stop(StopReason::ToolUse)),
            ] if id.to_string() == "tool-call-id" && name.as_ref() == "test_tool"
        ));
    }

    #[test]
    fn stream_merges_reasoning_details_and_maps_compatible_usage_and_signatures() {
        let response_events = serde_json::from_value(json!([
            {
                "choices": [{
                    "index": 0,
                    "delta": {
                        "reasoning_details": [{
                            "id": "reasoning-1",
                            "index": 0,
                            "type": "reasoning.text",
                            "text": "first "
                        }],
                        "tool_calls": [{
                            "index": 0,
                            "id": "call-1",
                            "function": {
                                "name": "search",
                                "arguments": "{",
                                "thought_signature": "signature"
                            }
                        }]
                    },
                    "finish_reason": null
                }],
                "usage": null
            },
            {
                "choices": [{
                    "index": 0,
                    "delta": {
                        "reasoning_details": [{
                            "id": "reasoning-1",
                            "index": 0,
                            "text": "second"
                        }],
                        "tool_calls": [{
                            "index": 0,
                            "function": {
                                "arguments": "}"
                            }
                        }]
                    },
                    "finish_reason": "tool_calls"
                }],
                "usage": null
            },
            {
                "choices": [],
                "usage": {
                    "prompt_tokens": 10000,
                    "completion_tokens": 500,
                    "total_tokens": 10500,
                    "prompt_tokens_details": {
                        "cached_tokens": 6000,
                        "cache_write_tokens": 1000
                    }
                }
            }
        ]))
        .expect("valid compatible Chat Completions events");
        let events = map_completion_events(response_events);

        assert!(events.iter().any(|event| {
            matches!(
                event,
                LanguageModelCompletionEvent::ReasoningDetails(details)
                    if details[0]["text"] == "first second"
            )
        }));
        assert!(events.iter().any(|event| {
            matches!(
                event,
                LanguageModelCompletionEvent::ToolUse(tool_use)
                    if tool_use.is_input_complete
                        && tool_use.thought_signature.as_deref() == Some("signature")
            )
        }));
        assert!(events.iter().any(|event| {
            matches!(
                event,
                LanguageModelCompletionEvent::UsageUpdate(TokenUsage {
                    input_tokens: 3_000,
                    output_tokens: 500,
                    cache_creation_input_tokens: 1_000,
                    cache_read_input_tokens: 6_000,
                })
            )
        }));
    }

    #[test]
    fn reasoning_details_accumulator_replaces_an_incompatible_previous_shape() {
        let mut accumulator = ReasoningDetailsAccumulator::default();
        assert_eq!(
            accumulator.push(json!({"summary": "provider-defined"})),
            Some(json!({"summary": "provider-defined"}))
        );
        assert_eq!(
            accumulator.push(json!([{"index": 0, "text": "reasoning"}])),
            Some(json!([{"index": 0, "text": "reasoning"}]))
        );
    }

    // OpenRouter sends an empty `reasoning_details` array in the finish chunk;
    // it must not wipe out details accumulated from earlier chunks.
    #[test]
    fn reasoning_details_accumulator_ignores_null_and_empty_array_chunks() {
        let mut accumulator = ReasoningDetailsAccumulator::default();
        assert!(
            accumulator
                .push(json!([{"index": 0, "type": "reasoning.text", "text": "thinking"}]))
                .is_some()
        );
        assert!(
            accumulator
                .push(
                    json!([{"index": 0, "type": "reasoning.encrypted", "data": "encrypted-blob"}])
                )
                .is_some()
        );

        assert_eq!(accumulator.push(json!([])), None);
        assert_eq!(accumulator.push(serde_json::Value::Null), None);

        let details = accumulator
            .push(json!([{"index": 0, "text": " more"}]))
            .expect("accumulated reasoning details");
        assert_eq!(details[0]["text"], "thinking more");
        assert_eq!(details[0]["data"], "encrypted-blob");
    }

    #[test]
    fn stream_maps_preserves_tool_id_and_name_across_empty_deltas() {
        // DashScope sends id="" and name="" in subsequent tool_calls delta
        // chunks after the first chunk. ChatCompletionEventMapper must not overwrite
        // the accumulated id and name with these empty strings.

        let events = vec![
            // First chunk: id and name are present
            ResponseStreamEvent {
                choices: vec![ChoiceDelta {
                    index: 0,
                    delta: Some(ResponseMessageDelta {
                        content: None,
                        reasoning: None,
                        tool_calls: Some(vec![ToolCallChunk {
                            index: Some(0),
                            id: Some("call_dashscope_test".into()),
                            function: Some(FunctionChunk {
                                name: Some("list_directory".into()),
                                arguments: Some("".into()),
                                thought_signature: None,
                            }),
                        }]),
                        reasoning_content: None,
                        reasoning_details: None,
                        refusal: None,
                    }),
                    finish_reason: None,
                }],
                usage: None,
            },
            // Subsequent chunks: DashScope sends id="" and name=""
            ResponseStreamEvent {
                choices: vec![ChoiceDelta {
                    index: 0,
                    delta: Some(ResponseMessageDelta {
                        content: None,
                        reasoning: None,
                        tool_calls: Some(vec![ToolCallChunk {
                            index: Some(0),
                            id: Some("".into()),
                            function: Some(FunctionChunk {
                                name: Some("".into()),
                                arguments: Some("{\"path\": \"".into()),
                                thought_signature: None,
                            }),
                        }]),
                        reasoning_content: None,
                        reasoning_details: None,
                        refusal: None,
                    }),
                    finish_reason: None,
                }],
                usage: None,
            },
            ResponseStreamEvent {
                choices: vec![ChoiceDelta {
                    index: 0,
                    delta: Some(ResponseMessageDelta {
                        content: None,
                        reasoning: None,
                        tool_calls: Some(vec![ToolCallChunk {
                            index: Some(0),
                            id: Some("".into()),
                            function: Some(FunctionChunk {
                                name: Some("".into()),
                                arguments: Some("blog-scraper\"}".into()),
                                thought_signature: None,
                            }),
                        }]),
                        reasoning_content: None,
                        reasoning_details: None,
                        refusal: None,
                    }),
                    finish_reason: None,
                }],
                usage: None,
            },
            // Final chunk: finish_reason = "tool_calls"
            ResponseStreamEvent {
                choices: vec![ChoiceDelta {
                    index: 0,
                    delta: None,
                    finish_reason: Some("tool_calls".into()),
                }],
                usage: None,
            },
        ];

        let mapped = map_completion_events(events);

        // Events emitted:
        //   1. Partial ToolUse from chunk 1 (fix_json("") → "{}", parseable)
        //   2. Partial ToolUse from chunk 3 (arguments fully assembled)
        //   3. Complete ToolUse from finish_reason="tool_calls" drain
        //   4. Stop(ToolUse)
        assert_eq!(mapped.len(), 4);

        // Verify the complete ToolUse event (from finish_reason drain)
        // has the correct id, name, and accumulated arguments.
        let complete_tool_use = mapped.iter().find_map(|event| {
            if let LanguageModelCompletionEvent::ToolUse(tool_use) = event {
                if tool_use.is_input_complete {
                    return Some(tool_use);
                }
            }
            None
        });
        assert!(
            complete_tool_use.is_some(),
            "expected a completed ToolUse event"
        );
        let tool_use = complete_tool_use.unwrap();
        assert_eq!(
            tool_use.id.to_string(),
            "call_dashscope_test",
            "id must survive empty-string overwrites"
        );
        assert_eq!(
            tool_use.name.as_ref(),
            "list_directory",
            "name must survive empty-string overwrites"
        );
        assert_eq!(
            tool_use.raw_input, "{\"path\": \"blog-scraper\"}",
            "arguments should accumulate across chunks"
        );

        // Verify the Stop event
        assert!(mapped.iter().any(|event| {
            matches!(
                event,
                LanguageModelCompletionEvent::Stop(StopReason::ToolUse)
            )
        }));
    }

    fn tool_call_chunk_event(tool_calls: Vec<ToolCallChunk>) -> ResponseStreamEvent {
        ResponseStreamEvent {
            choices: vec![ChoiceDelta {
                index: 0,
                delta: Some(ResponseMessageDelta {
                    tool_calls: Some(tool_calls),
                    ..Default::default()
                }),
                finish_reason: None,
            }],
            usage: None,
        }
    }

    fn finish_tool_calls_event() -> ResponseStreamEvent {
        ResponseStreamEvent {
            choices: vec![ChoiceDelta {
                index: 0,
                delta: None,
                finish_reason: Some("tool_calls".into()),
            }],
            usage: None,
        }
    }

    fn completed_tool_calls(events: &[LanguageModelCompletionEvent]) -> Vec<&LanguageModelToolUse> {
        events
            .iter()
            .filter_map(|event| match event {
                LanguageModelCompletionEvent::ToolUse(tool_use) if tool_use.is_input_complete => {
                    Some(tool_use)
                }
                _ => None,
            })
            .collect()
    }

    // Ollama has emitted parallel calls with distinct IDs that both use `index: 0`.
    #[test]
    fn separates_parallel_tool_calls_sharing_an_index() {
        let mapped = map_completion_events(vec![
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: Some("get_weather".into()),
                    arguments: Some(r#"{"city":"Berlin"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_b".into()),
                function: Some(FunctionChunk {
                    name: Some("get_weather".into()),
                    arguments: Some(r#"{"city":"Tokyo"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            finish_tool_calls_event(),
        ]);

        let tool_uses = completed_tool_calls(&mapped);
        assert_eq!(tool_uses.len(), 2);
        assert_eq!(tool_uses[0].id.to_string(), "call_a");
        assert_eq!(tool_uses[0].raw_input, r#"{"city":"Berlin"}"#);
        assert_eq!(tool_uses[1].id.to_string(), "call_b");
        assert_eq!(tool_uses[1].raw_input, r#"{"city":"Tokyo"}"#);
    }

    #[test]
    fn separates_parallel_tool_calls_sharing_an_id() {
        let mapped = map_completion_events(vec![
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: Some("get_weather".into()),
                    arguments: Some(r#"{"city":"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(1),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: Some("get_weather".into()),
                    arguments: Some(r#"{"city":"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: None,
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(r#""Berlin"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(1),
                id: None,
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(r#""Tokyo"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            finish_tool_calls_event(),
        ]);

        let tool_uses = completed_tool_calls(&mapped);
        assert_eq!(tool_uses.len(), 2);
        assert_eq!(tool_uses[0].raw_input, r#"{"city":"Berlin"}"#);
        assert_eq!(tool_uses[1].raw_input, r#"{"city":"Tokyo"}"#);
    }

    #[test]
    fn rejects_id_only_chunks_for_calls_sharing_an_id() {
        let mut mapper = ChatCompletionEventMapper::new();
        for index in [0, 1] {
            mapper.map_event(tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(index),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: Some("get_weather".into()),
                    arguments: Some("{".into()),
                    thought_signature: None,
                }),
            }]));
        }

        let events = mapper.map_event(tool_call_chunk_event(vec![ToolCallChunk {
            index: None,
            id: Some("call_a".into()),
            function: Some(FunctionChunk {
                name: None,
                arguments: Some("}".into()),
                thought_signature: None,
            }),
        }]));

        match events.as_slice() {
            [Err(error)] => {
                let message = error.to_string();
                assert!(
                    message.contains("2 tool calls in progress"),
                    "expected an attribution error, got: {message}"
                );
            }
            events => panic!("expected a single error event, got: {events:?}"),
        }
    }

    #[test]
    fn continues_the_latest_call_at_a_reused_index() {
        let mapped = map_completion_events(vec![
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: Some("get_weather".into()),
                    arguments: Some(r#"{"city":"Berlin"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_b".into()),
                function: Some(FunctionChunk {
                    name: Some("get_weather".into()),
                    arguments: Some(r#"{"city":"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: None,
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(r#""Tokyo"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            finish_tool_calls_event(),
        ]);

        let tool_uses = completed_tool_calls(&mapped);
        assert_eq!(tool_uses.len(), 2);
        assert_eq!(tool_uses[0].raw_input, r#"{"city":"Berlin"}"#);
        assert_eq!(tool_uses[1].raw_input, r#"{"city":"Tokyo"}"#);
    }

    // MiniMax identifies calls by ID alone, without usable indices (#42584).
    #[test]
    fn accumulates_tool_calls_without_indices_by_id() {
        let mapped = map_completion_events(vec![
            tool_call_chunk_event(vec![ToolCallChunk {
                index: None,
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: Some("list_directory".into()),
                    arguments: Some(r#"{"path":"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: None,
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(r#""src"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            finish_tool_calls_event(),
        ]);

        let tool_uses = completed_tool_calls(&mapped);
        assert_eq!(tool_uses.len(), 1);
        assert_eq!(tool_uses[0].id.to_string(), "call_a");
        assert_eq!(tool_uses[0].raw_input, r#"{"path":"src"}"#);
    }

    #[test]
    fn continues_the_only_call_for_chunks_without_id_or_index() {
        let mapped = map_completion_events(vec![
            tool_call_chunk_event(vec![ToolCallChunk {
                index: None,
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: Some("list_directory".into()),
                    arguments: Some(r#"{"path":"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: None,
                id: None,
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(r#""src"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            finish_tool_calls_event(),
        ]);

        let tool_uses = completed_tool_calls(&mapped);
        assert_eq!(tool_uses.len(), 1);
        assert_eq!(tool_uses[0].raw_input, r#"{"path":"src"}"#);
    }

    #[test]
    fn adopts_a_late_id_for_the_call_at_the_same_index() {
        let mapped = map_completion_events(vec![
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: None,
                function: Some(FunctionChunk {
                    name: Some("list_directory".into()),
                    arguments: Some(r#"{"path":"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(r#""src"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            finish_tool_calls_event(),
        ]);

        let tool_uses = completed_tool_calls(&mapped);
        assert_eq!(tool_uses.len(), 1);
        assert_eq!(tool_uses[0].id.to_string(), "call_a");
        assert_eq!(tool_uses[0].raw_input, r#"{"path":"src"}"#);
    }

    #[test]
    fn adopts_a_late_id_for_the_only_anonymous_call_without_an_index() {
        let mapped = map_completion_events(vec![
            tool_call_chunk_event(vec![ToolCallChunk {
                index: None,
                id: None,
                function: Some(FunctionChunk {
                    name: Some("list_directory".into()),
                    arguments: Some(r#"{"path":"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: None,
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(r#""src"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            finish_tool_calls_event(),
        ]);

        let tool_uses = completed_tool_calls(&mapped);
        assert_eq!(tool_uses.len(), 1);
        assert_eq!(tool_uses[0].id.to_string(), "call_a");
        assert_eq!(tool_uses[0].raw_input, r#"{"path":"src"}"#);
    }

    #[test]
    fn rejects_unattributable_tool_call_chunks() {
        let mut mapper = ChatCompletionEventMapper::new();
        for id in ["call_a", "call_b"] {
            mapper.map_event(tool_call_chunk_event(vec![ToolCallChunk {
                index: None,
                id: Some(id.into()),
                function: Some(FunctionChunk {
                    name: Some("list_directory".into()),
                    arguments: Some("{".into()),
                    thought_signature: None,
                }),
            }]));
        }

        let events = mapper.map_event(tool_call_chunk_event(vec![ToolCallChunk {
            index: None,
            id: None,
            function: Some(FunctionChunk {
                name: None,
                arguments: Some(r#""path":"src"}"#.into()),
                thought_signature: None,
            }),
        }]));

        match events.as_slice() {
            [Err(error)] => {
                let message = error.to_string();
                assert!(
                    message.contains("2 tool calls in progress"),
                    "expected an attribution error, got: {message}"
                );
            }
            events => panic!("expected a single error event, got: {events:?}"),
        }
    }

    #[test]
    fn does_not_emit_tool_calls_after_an_attribution_error() {
        let mut mapper = ChatCompletionEventMapper::new();
        for id in ["call_a", "call_b"] {
            mapper.map_event(tool_call_chunk_event(vec![ToolCallChunk {
                index: None,
                id: Some(id.into()),
                function: Some(FunctionChunk {
                    name: Some("list_directory".into()),
                    arguments: Some("{".into()),
                    thought_signature: None,
                }),
            }]));
        }

        let error_events = mapper.map_event(tool_call_chunk_event(vec![ToolCallChunk {
            index: None,
            id: None,
            function: Some(FunctionChunk {
                name: None,
                arguments: Some(r#""path":"src"}"#.into()),
                thought_signature: None,
            }),
        }]));
        assert!(matches!(error_events.as_slice(), [Err(_)]));

        let continuation_events = mapper.map_event(tool_call_chunk_event(vec![ToolCallChunk {
            index: None,
            id: Some("call_a".into()),
            function: Some(FunctionChunk {
                name: None,
                arguments: Some("}".into()),
                thought_signature: None,
            }),
        }]));
        assert!(continuation_events.is_empty());

        let stop_event = serde_json::from_value(json!({"choices": [{"finish_reason": "stop"}]}))
            .expect("valid stop chunk");
        assert!(matches!(
            mapper.map_event(stop_event).as_slice(),
            [Ok(LanguageModelCompletionEvent::Stop(StopReason::EndTurn))]
        ));

        let finish_events = mapper.map_event(finish_tool_calls_event());

        assert!(matches!(
            finish_events.as_slice(),
            [Ok(LanguageModelCompletionEvent::Stop(StopReason::ToolUse))]
        ));
    }

    // The `index: -1` stream shape from #42584, end to end.
    #[test]
    fn maps_parallel_tool_calls_with_negative_indices() {
        let response_events = serde_json::from_value(json!([
            {
                "choices": [{
                    "index": 0,
                    "delta": {
                        "tool_calls": [
                            {
                                "index": -1,
                                "id": "call_a",
                                "type": "function",
                                "function": {"name": "get_weather", "arguments": "{\"city\":\"Berlin\"}"}
                            },
                            {
                                "index": -1,
                                "id": "call_b",
                                "type": "function",
                                "function": {"name": "get_weather", "arguments": "{\"city\":\"Tokyo\"}"}
                            }
                        ]
                    },
                    "finish_reason": "tool_calls"
                }]
            }
        ]))
        .expect("valid compatible Chat Completions events");

        let mapped = map_completion_events(response_events);
        let tool_uses = completed_tool_calls(&mapped);
        assert_eq!(tool_uses.len(), 2);
        assert_eq!(tool_uses[0].id.to_string(), "call_a");
        assert_eq!(tool_uses[0].raw_input, r#"{"city":"Berlin"}"#);
        assert_eq!(tool_uses[1].id.to_string(), "call_b");
        assert_eq!(tool_uses[1].raw_input, r#"{"city":"Tokyo"}"#);
    }

    // zed-kask: some providers re-send the arguments accumulated so far as a
    // cumulative snapshot on every chunk. Appending those snapshots duplicated
    // the whole prefix per chunk and inflated a 606-byte form into hundreds of
    // kilobytes; a snapshot starts with everything already accumulated, so it
    // replaces instead of appending.
    #[test]
    fn replaces_cumulative_argument_snapshots_instead_of_appending() {
        let mapped = map_completion_events(vec![
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: Some("lisp_eval".into()),
                    arguments: Some(r#"{"form": "(list a"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(r#"{"form": "(list a a"#.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(r#"{"form": "(list a a a)"}"#.into()),
                    thought_signature: None,
                }),
            }]),
            finish_tool_calls_event(),
        ]);

        let tool_uses = completed_tool_calls(&mapped);
        assert_eq!(tool_uses.len(), 1);
        assert_eq!(tool_uses[0].raw_input, r#"{"form": "(list a a a)"}"#);
    }

    // zed-kask: a model that loses count mid-emission streams a runaway
    // argument (observed live: a 606-byte form arriving as 262 091 bytes).
    // The accumulation is cut off at the bound and the call is reported
    // instead of being buffered to completion and rejected by the tool.
    #[test]
    fn bounds_runaway_tool_call_arguments() {
        let mut events = Vec::new();
        for _ in 0..5_000 {
            events.push(tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_a".into()),
                function: Some(FunctionChunk {
                    name: Some("lisp_eval".into()),
                    arguments: Some(" a a a a a a a a".into()),
                    thought_signature: None,
                }),
            }]));
        }
        events.push(finish_tool_calls_event());

        let mapped = map_completion_events(events);
        let mut parse_errors = Vec::new();
        for event in &mapped {
            match event {
                LanguageModelCompletionEvent::ToolUseJsonParseError {
                    raw_input,
                    json_parse_error,
                    ..
                } => {
                    assert!(
                        raw_input.len() <= MAX_TOOL_CALL_ARGUMENTS_BYTES,
                        "oversized raw_input must stay bounded at {}, got {}",
                        MAX_TOOL_CALL_ARGUMENTS_BYTES,
                        raw_input.len()
                    );
                    parse_errors.push(json_parse_error.clone());
                }
                LanguageModelCompletionEvent::ToolUse(tool_use) => {
                    assert!(
                        tool_use.raw_input.len() <= MAX_TOOL_CALL_ARGUMENTS_BYTES,
                        "partial ToolUse must not exceed {}, got {}",
                        MAX_TOOL_CALL_ARGUMENTS_BYTES,
                        tool_use.raw_input.len()
                    );
                }
                _ => {}
            }
        }
        assert_eq!(parse_errors.len(), 1);
        assert!(parse_errors[0].contains("exceeded the 65536 byte bound"));
        assert!(completed_tool_calls(&mapped).is_empty());
    }

    #[test]
    fn bounds_runaway_cumulative_snapshot_tool_call_arguments() {
        let prefix = r#"{"form":"(list"#;
        let oversized_snapshot = format!(
            "{prefix}{})\"}}",
            " a".repeat(MAX_TOOL_CALL_ARGUMENTS_BYTES)
        );
        let events = vec![
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: Some("call_snap".into()),
                function: Some(FunctionChunk {
                    name: Some("lisp_eval".into()),
                    arguments: Some(prefix.into()),
                    thought_signature: None,
                }),
            }]),
            tool_call_chunk_event(vec![ToolCallChunk {
                index: Some(0),
                id: None,
                function: Some(FunctionChunk {
                    name: None,
                    arguments: Some(oversized_snapshot),
                    thought_signature: None,
                }),
            }]),
            finish_tool_calls_event(),
        ];

        let mapped = map_completion_events(events);
        assert!(
            completed_tool_calls(&mapped).is_empty(),
            "oversized cumulative snapshot must never emit a completed ToolUse"
        );
        let raw_lengths: Vec<usize> = mapped
            .iter()
            .filter_map(|event| match event {
                LanguageModelCompletionEvent::ToolUseJsonParseError { raw_input, .. } => {
                    Some(raw_input.len())
                }
                _ => None,
            })
            .collect();
        assert_eq!(raw_lengths, vec![prefix.len()]);
    }
}
