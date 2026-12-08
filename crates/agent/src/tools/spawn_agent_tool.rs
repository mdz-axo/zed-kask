use acp_thread::{SUBAGENT_SESSION_INFO_META_KEY, SubagentSessionInfo};
use agent_client_protocol::v2::schema as acp_v2;
use anyhow::Result;
use gpui::{App, SharedString, Task};
use language_model::LanguageModelToolResultContent;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use std::rc::Rc;
use std::sync::Arc;

use acp_thread::AgentModelId;

use crate::{AgentTool, ThreadEnvironment, ToolCallEventStream, ToolInput};

/// Spawn a sub-agent for a well-scoped task.
///
/// ### Designing delegated subtasks
/// - An agent does not see your conversation history. Include all relevant context (file paths, requirements, constraints) in the message.
/// - Subtasks must be concrete, well-defined, and self-contained.
/// - Delegated subtasks must materially advance the main task.
/// - Do not duplicate work between your work and delegated subtasks.
/// - Do not use this tool for tasks you could accomplish directly with one or two tool calls. For example, don't ask the agent to read a single file and return the contents, you can do this yourself.
/// - When you delegate work, focus on coordinating and synthesizing results instead of duplicating the same work yourself.
/// - Avoid issuing multiple delegate calls for the same unresolved subproblem unless the new delegated task is genuinely different and necessary.
/// - Narrow the delegated ask to the concrete output you need next.
/// - For code-edit subtasks, decompose work so each delegated task has a disjoint write set.
/// - When sending a follow-up using an existing agent session_id, the agent already has the context from the previous turn. Send only a short, direct message. Do NOT repeat the original task or context.
///
/// ### Parallel delegation patterns
/// - Run multiple independent information-seeking subtasks in parallel when you have distinct questions that can be answered independently.
/// - Split implementation into disjoint codebase slices and spawn multiple agents for them in parallel when the write scopes do not overlap.
/// - When a plan has multiple independent steps, prefer delegating those steps in parallel rather than serializing them unnecessarily.
/// - Reuse the returned session_id when you want to follow up on the same delegated subproblem instead of creating a duplicate session.
///
/// ### Model selection
/// - When the user requests a particular model or asks you to choose based on cost or capability, call `list_agents_and_models` first, then pass the exact `models[].id` from the native Zed agent entry (`is_native: true`) in `model`.
/// - Omit `model` to use the user's configured subagent model, or the parent model when no subagent model is configured.
/// - Do not silently choose a different model when an explicit model is unavailable unless the user allowed fallback.
/// - A resumed session keeps its existing model, so `model` cannot be combined with `session_id`.
///
/// ### Output
/// - You will receive only the agent's final message as output.
/// - Successful calls return a session_id that you can use for follow-up messages.
/// - Successful calls also return `usage` (input/output/cache tokens, wall-clock
///   milliseconds, entry count) so orchestrators can record per-run cost.
/// - Error results may also include a session_id if a session was already created.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub struct SpawnAgentToolInput {
    /// Short label displayed in the UI while the agent runs (e.g., "Researching alternatives")
    pub label: String,
    /// The prompt for the agent. For new sessions, include full context needed for the task. For follow-ups (with session_id), you can rely on the agent already having the previous message.
    pub message: String,
    /// Session ID of an existing agent session to continue instead of creating a new one. Omit to create a new agent.
    #[serde(default, deserialize_with = "deserialize_session_id")]
    pub session_id: Option<acp_v2::SessionId>,
    /// Optional model override. Pass the exact `models[].id` returned for the
    /// native Zed agent (`is_native: true`) by `list_agents_and_models`.
    /// Omit to preserve default behavior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// System-prompt variant for controlled prompt experiments
    /// (`full` (default), `without_onto_anchor`, `selective_onto_anchor`).
    /// `without_onto_anchor` removes the `onto_anchor` mandate from the system
    /// prompt and hides the tool from the subagent; `selective_onto_anchor`
    /// swaps in the selective (load-bearing terms only, `core:5w1h_core` →
    /// coarse-anchor no-stall) mandate and keeps the tool. Fixed for the
    /// lifetime of the subagent; cannot be changed on resume.
    #[serde(
        default,
        skip_serializing_if = "crate::harness_profile::PromptVariant::is_default"
    )]
    pub prompt_variant: crate::harness_profile::PromptVariant,
    /// Isolate the subagent from memory: no memory/skills context injection
    /// into its turns, and its turns are not ingested into memory. Use for
    /// controlled measurement runs (e.g. sealed experiments) so the subject
    /// answers from its own knowledge, not from prior session recall.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub isolate_memory: bool,
}

fn deserialize_session_id<'de, D>(deserializer: D) -> Result<Option<acp_v2::SessionId>, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(value) = Option::<serde_json::Value>::deserialize(deserializer)? else {
        return Ok(None);
    };

    if value
        .as_str()
        .is_some_and(|session_id| session_id.trim().is_empty())
    {
        return Ok(None);
    }

    serde_json::from_value(value)
        .map(Some)
        .map_err(serde::de::Error::custom)
}

/// Token and latency telemetry for a spawned subagent, returned to the
/// caller so orchestrators can measure arms without leaving the thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub cache_creation_input_tokens: u64,
    /// Wall-clock time from send to completion, in milliseconds.
    pub elapsed_ms: u64,
    /// Entries added to the subagent thread by this send.
    pub entries: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
#[serde(rename_all = "snake_case")]
pub enum SpawnAgentToolOutput {
    Success {
        session_id: acp_v2::SessionId,
        output: String,
        session_info: SubagentSessionInfo,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<SubagentUsage>,
    },
    Error {
        #[serde(skip_serializing_if = "Option::is_none")]
        #[serde(default)]
        session_id: Option<acp_v2::SessionId>,
        error: String,
        session_info: Option<SubagentSessionInfo>,
    },
}

impl From<SpawnAgentToolOutput> for LanguageModelToolResultContent {
    fn from(output: SpawnAgentToolOutput) -> Self {
        match output {
            SpawnAgentToolOutput::Success {
                session_id,
                output,
                session_info: _, // Don't show this to the model
                usage,
            } => serde_json::to_string(
                &serde_json::json!({ "session_id": session_id, "output": output, "usage": usage }),
            )
            .unwrap_or_else(|e| format!("Failed to serialize spawn_agent output: {e}"))
            .into(),
            SpawnAgentToolOutput::Error {
                session_id,
                error,
                session_info: _, // Don't show this to the model
            } => serde_json::to_string(
                &serde_json::json!({ "session_id": session_id, "error": error }),
            )
            .unwrap_or_else(|e| format!("Failed to serialize spawn_agent output: {e}"))
            .into(),
        }
    }
}

/// Tool that spawns an agent thread to work on a task.
pub struct SpawnAgentTool {
    environment: Rc<dyn ThreadEnvironment>,
}

impl SpawnAgentTool {
    pub fn new(environment: Rc<dyn ThreadEnvironment>) -> Self {
        Self { environment }
    }
}

impl AgentTool for SpawnAgentTool {
    type Input = SpawnAgentToolInput;
    type Output = SpawnAgentToolOutput;

    const NAME: &'static str = "spawn_agent";

    fn kind() -> acp_v2::ToolKind {
        acp_v2::ToolKind::Other
    }

    fn initial_title(
        &self,
        input: Result<Self::Input, serde_json::Value>,
        _cx: &mut App,
    ) -> SharedString {
        match input {
            Ok(i) => i.label.into(),
            Err(value) => value
                .get("label")
                .and_then(|v| v.as_str())
                .map(|s| SharedString::from(s.to_owned()))
                .unwrap_or_else(|| "Spawning agent".into()),
        }
    }

    fn run(
        self: Arc<Self>,
        input: ToolInput<Self::Input>,
        event_stream: ToolCallEventStream,
        cx: &mut App,
    ) -> Task<Result<Self::Output, Self::Output>> {
        cx.spawn(async move |cx| {
            let input = input
                .recv()
                .await
                .map_err(|e| SpawnAgentToolOutput::Error {
                    session_id: None,
                    error: e.to_string(),
                    session_info: None,
                })?;

            let SpawnAgentToolInput {
                label,
                message,
                session_id,
                model,
                prompt_variant,
                isolate_memory,
            } = input;
            let (subagent, mut session_info) = cx
                .update(|cx| {
                    let subagent = match (session_id, model) {
                        (Some(_), Some(_)) => Err(anyhow::anyhow!(
                            "model cannot be changed when resuming a subagent session"
                        )),
                        (Some(session_id), None) => {
                            self.environment.resume_subagent(session_id, cx)
                        }
                        (None, model) => self.environment.create_subagent(
                            label,
                            model.map(AgentModelId::from),
                            prompt_variant,
                            isolate_memory,
                            cx,
                        ),
                    };
                    let subagent = subagent.map_err(|err| {
                        Box::new(SpawnAgentToolOutput::Error {
                            session_id: None,
                            error: err.to_string(),
                            session_info: None,
                        })
                    })?;
                    let session_info = SubagentSessionInfo {
                        session_id: subagent.id(),
                        message_start_index: subagent.num_entries(cx),
                        message_end_index: None,
                    };

                    event_stream.update_fields(|update| {
                        update.meta(acp_v2::Meta::from_iter([(
                            SUBAGENT_SESSION_INFO_META_KEY.into(),
                            serde_json::json!(&session_info),
                        )]))
                    });

                    Ok::<_, Box<SpawnAgentToolOutput>>((subagent, session_info))
                })
                .map_err(|error| *error)?;

            let send_start = std::time::Instant::now();
            let send_result = subagent.send(message, cx).await;
            let elapsed_ms = send_start.elapsed().as_millis() as u64;

            let status = if send_result.is_ok() {
                "completed"
            } else {
                "error"
            };
            telemetry::event!(
                "Subagent Completed",
                subagent_session = session_info.session_id.to_string(),
                status,
            );

            session_info.message_end_index =
                cx.update(|cx| Some(subagent.num_entries(cx).saturating_sub(1)));

            let usage = cx.update(|cx| {
                subagent.cumulative_usage(cx).map(|usage| SubagentUsage {
                    input_tokens: usage.input_tokens,
                    output_tokens: usage.output_tokens,
                    cache_read_input_tokens: usage.cache_read_input_tokens,
                    cache_creation_input_tokens: usage.cache_creation_input_tokens,
                    elapsed_ms,
                    entries: session_info
                        .message_end_index
                        .map(|end| end.saturating_sub(session_info.message_start_index) + 1)
                        .unwrap_or(0),
                })
            });

            let meta = Some(acp_v2::Meta::from_iter([(
                SUBAGENT_SESSION_INFO_META_KEY.into(),
                serde_json::json!(&session_info),
            )]));

            let (output, result) = match send_result {
                Ok(output) => (
                    output.clone(),
                    Ok(SpawnAgentToolOutput::Success {
                        session_id: session_info.session_id.clone(),
                        session_info,
                        output,
                        usage,
                    }),
                ),
                Err(e) => {
                    let error = e.to_string();
                    (
                        error.clone(),
                        Err(SpawnAgentToolOutput::Error {
                            session_id: Some(session_info.session_id.clone()),
                            error,
                            session_info: Some(session_info),
                        }),
                    )
                }
            };
            event_stream.update_fields(|update| {
                let update = update.content(vec![output.into()]);
                match meta {
                    Some(meta) => update.meta(meta),
                    None => update,
                }
            });
            result
        })
    }

    fn replay(
        &self,
        _input: Self::Input,
        output: Self::Output,
        event_stream: ToolCallEventStream,
        _cx: &mut App,
    ) -> Result<()> {
        let (content, session_info) = match output {
            SpawnAgentToolOutput::Success {
                output,
                session_info,
                ..
            } => (output.into(), Some(session_info)),
            SpawnAgentToolOutput::Error {
                error,
                session_info,
                ..
            } => (error.into(), session_info),
        };

        let meta = session_info.map(|session_info| {
            acp_v2::Meta::from_iter([(
                SUBAGENT_SESSION_INFO_META_KEY.into(),
                serde_json::json!(&session_info),
            )])
        });
        event_stream.update_fields(|update| {
            let update = update.content(vec![content]);
            match meta {
                Some(meta) => update.meta(meta),
                None => update,
            }
        });

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn session_ids_preserve_legacy_tool_json() -> Result<(), serde_json::Error> {
        let session_id = "  session/雪:\"quoted\"\\opaque  ";
        let input_json = json!({
            "label": "label",
            "message": "message",
            "session_id": session_id,
        });
        let input: SpawnAgentToolInput = serde_json::from_value(input_json.clone())?;
        assert_eq!(
            input.session_id.as_ref().map(|id| id.0.as_ref()),
            Some(session_id)
        );
        assert_eq!(serde_json::to_value(input)?, input_json);

        let output_json = json!({
            "session_id": session_id,
            "error": "failed after session creation",
            "session_info": null,
        });
        let output: SpawnAgentToolOutput = serde_json::from_value(output_json.clone())?;
        assert_eq!(serde_json::to_value(output)?, output_json);
        Ok(())
    }

    #[test]
    fn success_usage_serializes_token_cache_latency_and_entries() {
        let output = SpawnAgentToolOutput::Success {
            session_id: acp_v2::SessionId::new("subagent-id"),
            output: "done".to_string(),
            session_info: SubagentSessionInfo {
                session_id: acp_v2::SessionId::new("subagent-id"),
                message_start_index: 2,
                message_end_index: Some(5),
            },
            usage: Some(SubagentUsage {
                input_tokens: 1_000,
                output_tokens: 250,
                cache_read_input_tokens: 400,
                cache_creation_input_tokens: 100,
                elapsed_ms: 1_234,
                entries: 4,
            }),
        };

        let value = serde_json::to_value(&output).expect("serialize success output");
        assert_eq!(value["usage"]["input_tokens"], json!(1_000));
        assert_eq!(value["usage"]["output_tokens"], json!(250));
        assert_eq!(value["usage"]["cache_read_input_tokens"], json!(400));
        assert_eq!(value["usage"]["cache_creation_input_tokens"], json!(100));
        assert_eq!(value["usage"]["elapsed_ms"], json!(1_234));
        assert_eq!(value["usage"]["entries"], json!(4));

        let LanguageModelToolResultContent::Text(text) =
            LanguageModelToolResultContent::from(output)
        else {
            panic!("spawn_agent output must serialize as text JSON");
        };
        let tool_value: serde_json::Value =
            serde_json::from_str(&text).expect("tool result is JSON");
        assert_eq!(tool_value["usage"]["input_tokens"], json!(1_000));
        assert_eq!(tool_value["usage"]["elapsed_ms"], json!(1_234));
        assert!(
            tool_value.get("session_info").is_none(),
            "session_info stays out of the model-facing tool result"
        );
    }

    #[test]
    fn success_without_usage_omits_the_usage_key() {
        let output = SpawnAgentToolOutput::Success {
            session_id: acp_v2::SessionId::new("subagent-id"),
            output: "done".to_string(),
            session_info: SubagentSessionInfo {
                session_id: acp_v2::SessionId::new("subagent-id"),
                message_start_index: 0,
                message_end_index: None,
            },
            usage: None,
        };

        let value = serde_json::to_value(&output).expect("serialize success output");
        assert!(
            value.get("usage").is_none(),
            "absent usage must stay absent, never a fabricated zero"
        );
    }

    #[test]
    fn prompt_variant_defaults_to_full_and_round_trips() {
        let input: SpawnAgentToolInput = serde_json::from_value(json!({
            "label": "label",
            "message": "message",
        }))
        .unwrap();
        assert_eq!(
            input.prompt_variant,
            crate::harness_profile::PromptVariant::Full
        );
        // Default round-trips without the prompt_variant field (legacy wire
        // shape); `session_id` is emitted as null as before.
        assert_eq!(
            serde_json::to_value(&input).unwrap(),
            json!({"label": "label", "message": "message", "session_id": null})
        );

        for (tag, expected) in [
            (
                "without_onto_anchor",
                crate::harness_profile::PromptVariant::WithoutOntoAnchor,
            ),
            (
                "selective_onto_anchor",
                crate::harness_profile::PromptVariant::SelectiveOntoAnchor,
            ),
        ] {
            let input: SpawnAgentToolInput = serde_json::from_value(json!({
                "label": "label",
                "message": "message",
                "prompt_variant": tag,
            }))
            .unwrap();
            assert_eq!(input.prompt_variant, expected);
        }

        let with_isolation: SpawnAgentToolInput = serde_json::from_value(json!({
            "label": "label",
            "message": "message",
            "isolate_memory": true,
        }))
        .unwrap();
        assert!(with_isolation.isolate_memory);
        let default_isolation: SpawnAgentToolInput = serde_json::from_value(json!({
            "label": "label",
            "message": "message",
        }))
        .unwrap();
        assert!(!default_isolation.isolate_memory);

        let invalid = serde_json::from_value::<SpawnAgentToolInput>(json!({
            "label": "label",
            "message": "message",
            "prompt_variant": "bogus",
        }));
        assert!(invalid.is_err(), "an unknown prompt_variant is refused");
    }

    #[test]
    fn deserializes_blank_session_id_as_absent() {
        for session_id in [json!(null), json!(""), json!("   ")] {
            let input: SpawnAgentToolInput = serde_json::from_value(json!({
                "label": "label",
                "message": "message",
                "session_id": session_id,
            }))
            .unwrap();

            assert!(input.session_id.is_none());
        }

        let input: SpawnAgentToolInput = serde_json::from_value(json!({
            "label": "label",
            "message": "message",
        }))
        .unwrap();
        assert!(input.session_id.is_none());

        let input: SpawnAgentToolInput = serde_json::from_value(json!({
            "label": "label",
            "message": "message",
            "session_id": "existing-session",
        }))
        .unwrap();
        assert_eq!(input.session_id.unwrap().to_string(), "existing-session");
    }
}
