use std::{collections::VecDeque, sync::Arc};

use agent_client_protocol::v2::schema::SessionId;
use anyhow::{Result, anyhow};
use futures::{FutureExt as _, StreamExt as _, future::BoxFuture, stream};
use gpui::{App, AsyncApp, Entity, Task};
use language_model::{
    AuthenticateError, LanguageModel, LanguageModelClient, LanguageModelCompletionError,
    LanguageModelCompletionEvent, LanguageModelCompletionStream, LanguageModelId,
    LanguageModelName, LanguageModelProvider, LanguageModelProviderId, LanguageModelProviderName,
    LanguageModelProviderState, LanguageModelRegistry, LanguageModelRequest, LanguageModelToolUse,
    LanguageModelToolUseId, LanguageModelToolUseInput, MessageContent, ProviderSettingsView, Role,
};
use parking_lot::Mutex;

pub enum ExpectedRequest {
    UserMarker(String),
    SpawnResult(LanguageModelToolUseId),
}

pub enum ScriptedReply {
    Text(String),
    Spawn {
        call_id: String,
        label: String,
        prompt: String,
        resume: Option<SessionId>,
    },
}

pub struct ScriptedStep {
    pub request: ExpectedRequest,
    pub reply: ScriptedReply,
}

pub struct ScriptedModel {
    model: LanguageModel,
    script: Mutex<Script>,
}

struct Script {
    remaining: VecDeque<ScriptedStep>,
    consumed: usize,
    failure: Option<String>,
}

impl ScriptedModel {
    /// Register only in an isolated audit workspace, before creating its first thread.
    pub fn install(cx: &mut App) -> Arc<Self> {
        let provider = Arc::new(Self {
            model: LanguageModel::new(
                LanguageModelId::from("script".to_owned()),
                LanguageModelName::from("Memory audit script".to_owned()),
                LanguageModelProviderId::from("memory-audit".to_owned()),
                LanguageModelProviderName::from("Memory audit".to_owned()),
                "memory-audit",
                1_000_000,
            ),
            script: Mutex::new(Script {
                remaining: VecDeque::new(),
                consumed: 0,
                failure: None,
            }),
        });
        LanguageModelRegistry::global(cx).update(cx, |registry, cx| {
            registry.register_provider(provider.clone(), cx);
            registry.set_default_model(Some(provider.model.clone()), cx);
        });
        provider
    }

    pub(super) fn matches_model(&self, model: &LanguageModel) -> bool {
        model.provider_id() == self.model.provider_id() && model.id() == self.model.id()
    }

    pub fn enqueue(&self, steps: impl IntoIterator<Item = ScriptedStep>) -> Result<()> {
        let mut script = self.script.lock();
        script.assert_drained()?;
        script.remaining.extend(steps);
        Ok(())
    }

    pub fn assert_drained(&self) -> Result<()> {
        self.script.lock().assert_drained()
    }

    pub(super) fn is_drained(&self) -> Result<bool> {
        self.script.lock().is_drained()
    }
}

impl Script {
    fn is_drained(&self) -> Result<bool> {
        if let Some(failure) = &self.failure {
            anyhow::bail!("{failure}");
        }
        Ok(self.remaining.is_empty())
    }

    fn assert_drained(&self) -> Result<()> {
        anyhow::ensure!(
            self.is_drained()?,
            "{} audit model steps were not consumed",
            self.remaining.len()
        );
        Ok(())
    }

    fn take(&mut self, request: &LanguageModelRequest) -> Result<ScriptedReply> {
        let step_number = self.consumed + 1;
        self.is_drained()?;
        let spawn_offered = request.tools.iter().any(|tool| tool.name == "spawn_agent");
        let step = self.remaining.front();
        let refused = match step {
            None => Some("script exhausted"),
            Some(step) if !step.request.matches(request) => Some("latest message did not match"),
            Some(step) if matches!(step.reply, ScriptedReply::Spawn { .. }) && !spawn_offered => {
                Some("native spawn_agent not offered")
            }
            Some(_) => None,
        };
        if let Some(reason) = refused {
            let latest = request
                .messages
                .iter()
                .rev()
                .find(|message| message.role != Role::System);
            let spawn_result = latest.and_then(|message| {
                message.content.iter().find_map(|part| match part {
                    MessageContent::ToolResult(result)
                        if result.tool_name.as_ref() == "spawn_agent" =>
                    {
                        Some(result.is_error)
                    }
                    _ => None,
                })
            });
            let latest_role = latest.map(|message| message.role);
            let latest_parts = latest.map_or(0, |message| message.content.len());
            let latest_dump: String = latest
                .map(|message| format!("{message:?}"))
                .unwrap_or_else(|| "none".to_owned())
                .chars()
                .take(800)
                .collect();
            let failure = format!(
                "unexpected audit model request at step {step_number}: {reason}; spawn offered={spawn_offered}, spawn result error={spawn_result:?}, messages={}, intent={:?}, thread_id={:?}, latest role={latest_role:?}, latest parts={latest_parts}, latest={latest_dump}",
                request.messages.len(),
                request.intent,
                request.thread_id,
            );
            self.failure = Some(failure.clone());
            return Err(anyhow!(failure));
        }
        self.consumed = step_number;
        Ok(self
            .remaining
            .pop_front()
            .expect("matching script step")
            .reply)
    }
}

impl ExpectedRequest {
    fn matches(&self, request: &LanguageModelRequest) -> bool {
        // Do not match stale markers or tool results in conversation history.
        let Some(message) = request
            .messages
            .iter()
            .rev()
            .find(|message| message.role != Role::System)
        else {
            return false;
        };
        match self {
            Self::UserMarker(marker) => message.role == Role::User && message.content.iter().any(|part| {
                matches!(part, MessageContent::Text(text) if text.lines().any(|line| line == marker))
            }) && !message.content.iter().any(|part| matches!(part, MessageContent::ToolResult(_))),
            Self::SpawnResult(id) => message.content.iter().any(|part| {
                matches!(part, MessageContent::ToolResult(result) if &result.tool_use_id == id && result.tool_name.as_ref() == "spawn_agent" && !result.is_error)
            }),
        }
    }
}

impl ScriptedReply {
    fn into_event(self) -> LanguageModelCompletionEvent {
        match self {
            Self::Text(text) => LanguageModelCompletionEvent::Text(text),
            Self::Spawn {
                call_id,
                label,
                prompt,
                resume,
            } => {
                let input =
                    serde_json::json!({"label": label, "message": prompt, "session_id": resume});
                LanguageModelCompletionEvent::ToolUse(LanguageModelToolUse {
                    id: call_id.into(),
                    name: "spawn_agent".into(),
                    raw_input: input.to_string(),
                    input: LanguageModelToolUseInput::Json(input),
                    is_input_complete: true,
                    thought_signature: None,
                })
            }
        }
    }
}

impl LanguageModelClient for ScriptedModel {
    fn stream_completion(
        &self,
        _: &LanguageModel,
        request: LanguageModelRequest,
        _: &AsyncApp,
    ) -> BoxFuture<'static, Result<LanguageModelCompletionStream, LanguageModelCompletionError>>
    {
        let reply = self.script.lock().take(&request);
        async move {
            let event = reply
                .map_err(LanguageModelCompletionError::Other)?
                .into_event();
            Ok(stream::iter([Ok(event)]).boxed())
        }
        .boxed()
    }
}

impl LanguageModelProvider for ScriptedModel {
    fn id(&self) -> LanguageModelProviderId {
        self.model.provider_id().clone()
    }
    fn name(&self) -> LanguageModelProviderName {
        self.model.provider_name().clone()
    }
    fn default_model(&self, _: &App) -> Option<LanguageModel> {
        Some(self.model.clone())
    }
    fn default_fast_model(&self, cx: &App) -> Option<LanguageModel> {
        self.default_model(cx)
    }
    fn provided_models(&self, _: &App) -> Vec<LanguageModel> {
        vec![self.model.clone()]
    }
    fn is_authenticated(&self, _: &App) -> bool {
        true
    }
    fn authenticate(&self, _: &mut App) -> Task<Result<(), AuthenticateError>> {
        Task::ready(Ok(()))
    }
    fn settings_view(&self, _: &mut App) -> Option<ProviderSettingsView> {
        None
    }
}

impl LanguageModelProviderState for ScriptedModel {
    type ObservableEntity = ();
    fn observable_entity(&self) -> Option<Entity<()>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use language_model::{LanguageModelRequestMessage, LanguageModelToolResult};

    #[test]
    fn audit_script_rejects_failed_wrong_and_duplicate_spawn_results() {
        let request = |id: &str, is_error| LanguageModelRequest {
            messages: vec![LanguageModelRequestMessage {
                role: Role::User,
                content: vec![MessageContent::ToolResult(LanguageModelToolResult {
                    tool_use_id: id.to_owned().into(),
                    tool_name: "spawn_agent".into(),
                    is_error,
                    content: Vec::new(),
                    output: None,
                })],
                cache: false,
                reasoning_details: None,
            }],
            ..Default::default()
        };
        let script = || Script {
            remaining: VecDeque::from([ScriptedStep {
                request: ExpectedRequest::SpawnResult("spawn-one".into()),
                reply: ScriptedReply::Text("complete".into()),
            }]),
            consumed: 0,
            failure: None,
        };
        for invalid in [request("spawn-two", false), request("spawn-one", true)] {
            let mut script = script();
            assert!(script.take(&invalid).is_err());
            assert!(script.take(&request("spawn-one", false)).is_err());
            assert!(script.assert_drained().is_err());
        }
        let mut script = script();
        let valid = request("spawn-one", false);
        assert!(script.take(&valid).is_ok());
        assert!(script.assert_drained().is_ok());
        assert!(script.take(&valid).is_err());
        assert!(script.assert_drained().is_err());
    }
}
