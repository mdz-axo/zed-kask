use anyhow::Result;
use credentials_provider::CredentialsProvider;
use futures::{FutureExt, StreamExt, future::BoxFuture};
use gpui::{App, AppContext, AsyncApp, Context, Entity, Task};
use http_client::{CustomHeaders, HttpClient};
use language_model::chat_completion::ChatCompletionEventMapper;
use language_model::{
    AuthenticateError, IconOrSvg, LanguageModel, LanguageModelClient, LanguageModelCompletionError,
    LanguageModelCompletionStream, LanguageModelEffortLevel, LanguageModelId, LanguageModelName,
    LanguageModelProvider, LanguageModelProviderId, LanguageModelProviderName,
    LanguageModelProviderState, LanguageModelRequest, LanguageModelToolChoiceSupport,
    ModelRateLimiters, PromptCompactionStrategy, ProviderSettingsView, RateLimiter,
    SubPageProviderSettings, unavailable_error,
};
use open_ai::{
    ResponseStreamEvent,
    completion::{OpenAiResponseEventMapper, into_open_ai, into_open_ai_response},
    list_models::list_models,
    responses::{Request as ResponseRequest, StreamEvent as ResponsesStreamEvent, stream_response},
    stream_completion,
};
use settings::Settings;
use std::sync::Arc;
use ui::IconName;

use crate::provider::api_compatible::{
    ApiCompatibleProviderConfigurationView, ApiCompatibleProviderSettings,
    ApiCompatibleProviderState,
};
pub use settings::OpenAiCompatibleAvailableModel as AvailableModel;
pub use settings::OpenAiCompatibleModelCapabilities as ModelCapabilities;

const API_KEY_PLACEHOLDER: &str = "000000000000000000000000000000000000000000000000000";

#[derive(Default, Clone, Debug, PartialEq)]
pub struct OpenAiCompatibleSettings {
    pub api_url: String,
    pub available_models: Vec<AvailableModel>,
    pub custom_headers: CustomHeaders,
    /// Whether to auto-discover models via the provider's `/v1/models` endpoint.
    /// Defaults to `true` — API key presence is the effective opt-in.
    pub auto_discover: bool,
}

impl ApiCompatibleProviderSettings for OpenAiCompatibleSettings {
    fn api_url(&self) -> &str {
        &self.api_url
    }
}

pub type State = ApiCompatibleProviderState<OpenAiCompatibleSettings>;

/// Discovery state for auto-discovering models via the provider's `/v1/models`
/// endpoint. Held alongside the shared `ApiCompatibleProviderState` so the
/// generic state stays generic (Anthropic-compatible providers don't carry
/// unused discovery fields).
///
/// Mirrors the OpenRouter `State` pattern: a `fetch_models_task` is spawned on
/// authenticate / settings change, and `fetched_models` is merged into
/// `provided_models` by the provider.
const MODEL_DISCOVERY_RETRY_DELAYS: [std::time::Duration; 4] = [
    std::time::Duration::from_secs(2),
    std::time::Duration::from_secs(5),
    std::time::Duration::from_secs(15),
    std::time::Duration::from_secs(30),
];

fn is_transient_list_models_error(error: &open_ai::list_models::ListModelsError) -> bool {
    match error {
        open_ai::list_models::ListModelsError::HttpSend(_)
        | open_ai::list_models::ListModelsError::ReadResponse(_) => true,
        open_ai::list_models::ListModelsError::ApiError { status, .. } => {
            *status == 408 || *status == 429 || *status >= 500
        }
        open_ai::list_models::ListModelsError::BuildRequest(_)
        | open_ai::list_models::ListModelsError::DeserializeResponse(_) => false,
    }
}

pub struct DiscoveryState {
    /// Models discovered via `/v1/models`. Empty until a successful fetch.
    fetched_models: Vec<AvailableModel>,
    /// In-flight fetch task. Replaced on re-authentication or settings change.
    fetch_models_task: Option<Task<Result<()>>>,
}

impl DiscoveryState {
    fn new() -> Self {
        Self {
            fetched_models: Vec::new(),
            fetch_models_task: None,
        }
    }

    /// Spawn (or replace) the fetch-models task. Reads the api_key and api_url
    /// from the shared state. When `auto_discover` is false, this is a no-op.
    fn restart_fetch_models_task(
        &mut self,
        state: Entity<State>,
        http_client: Arc<dyn HttpClient>,
        provider_name: LanguageModelProviderName,
        cx: &mut Context<Self>,
    ) {
        let state_read = state.read(cx);
        let auto_discover = state_read.settings.auto_discover;
        let api_url = state_read.settings.api_url.clone();
        let extra_headers = state_read.settings.custom_headers.clone();
        let api_key = state_read
            .api_key_state
            .key(&api_url)
            .map(|k| k.to_string());
        // Release the borrow before spawning the task.
        let _ = state_read;

        if !auto_discover {
            self.fetch_models_task = None;
            if !self.fetched_models.is_empty() {
                self.fetched_models.clear();
                cx.notify();
            }
            return;
        }

        let Some(api_key) = api_key else {
            self.fetch_models_task = None;
            if !self.fetched_models.is_empty() {
                self.fetched_models.clear();
                cx.notify();
            }
            log::warn!(
                "OpenAI-compatible provider {provider_name}: auto_discover is enabled but no API key is set — set the {provider_name} API key to discover models"
            );
            return;
        };

        let task = cx.spawn(async move |this, cx| {
            for attempt in 0..=MODEL_DISCOVERY_RETRY_DELAYS.len() {
                let result = list_models(http_client.as_ref(), &api_url, &api_key, &extra_headers)
                    .await
                    .map(|models| {
                        models
                            .into_iter()
                            .map(|m| {
                                let supports_tools = m.supports_tools();
                                let supports_images = m.supports_images();
                                let display_name = {
                                    let name = m.name.clone().unwrap_or_default();
                                    if name.is_empty() { None } else { Some(name) }
                                };
                                AvailableModel {
                                    name: m.id,
                                    display_name,
                                    max_tokens: m.context_length.unwrap_or(128_000),
                                    max_output_tokens: m.max_output_tokens,
                                    max_completion_tokens: None,
                                    reasoning_effort: None,
                                    capabilities: ModelCapabilities {
                                        tools: supports_tools,
                                        images: supports_images,
                                        parallel_tool_calls: supports_tools,
                                        prompt_cache_key: false,
                                        chat_completions: true,
                                        interleaved_reasoning: false,
                                        max_tokens_parameter: false,
                                    },
                                }
                            })
                            .collect::<Vec<_>>()
                    });
                match result {
                    Ok(models) => {
                        // The registry observes this entity directly (see
                        // `subscribe`), so the shared state is left untouched:
                        // notifying it re-triggered discovery (D76).
                        this.update(cx, |this, cx| {
                            this.fetched_models = models;
                            cx.notify();
                        })
                        .ok();
                        break;
                    }
                    Err(e) => {
                        let is_transient = is_transient_list_models_error(&e);
                        // zed-kask (D76): `{e:#}` (anyhow's alternate format)
                        // includes the full source chain — connect vs DNS vs TLS
                        // vs timeout. The top-level Display alone logged "error
                        // sending request" with no cause, leaving transport
                        // failures undiagnosable (observed 2026-09-04: DeepInfra
                        // discovery failure whose root cause could not be
                        // recovered from the log).
                        log::warn!(
                            "OpenAI-compatible provider {provider_name}: model discovery from {api_url} failed: {e:#}"
                        );
                        if !is_transient || attempt == MODEL_DISCOVERY_RETRY_DELAYS.len() {
                            break;
                        }
                        let delay = MODEL_DISCOVERY_RETRY_DELAYS[attempt];
                        log::warn!(
                            "OpenAI-compatible provider {provider_name}: retrying model discovery (attempt {}/{}) in {}s",
                            attempt + 2,
                            MODEL_DISCOVERY_RETRY_DELAYS.len() + 1,
                            delay.as_secs()
                        );
                        cx.background_executor().timer(delay).await;
                    }
                }
            }
            Ok(())
        });
        self.fetch_models_task.replace(task);
    }
}

pub struct OpenAiCompatibleLanguageModelProvider {
    id: LanguageModelProviderId,
    name: LanguageModelProviderName,
    http_client: Arc<dyn HttpClient>,
    state: Entity<State>,
    discovery_state: Entity<DiscoveryState>,
    request_limiters: ModelRateLimiters,
}

impl OpenAiCompatibleLanguageModelProvider {
    pub fn new(
        id: Arc<str>,
        http_client: Arc<dyn HttpClient>,
        credentials_provider: Arc<dyn CredentialsProvider>,
        cx: &mut App,
    ) -> Self {
        let state = State::new(
            id.clone(),
            credentials_provider,
            |id, cx| {
                crate::AllLanguageModelSettings::get_global(cx)
                    .openai_compatible
                    .get(id)
            },
            cx,
        );

        let provider_name = LanguageModelProviderName::from(id.clone());
        let http_client_for_discovery = http_client.clone();
        let state_for_discovery = state.clone();
        let discovery_state = cx.new(|cx| {
            // Re-trigger discovery when the shared state notifies (settings or
            // api-key change). The shared state calls cx.notify() in
            // `update_settings` and after `authenticate`/`set_api_key`.
            let observe_http = http_client_for_discovery.clone();
            let observe_name = provider_name.clone();
            cx.observe(
                &state,
                move |this: &mut DiscoveryState, observed_state, cx| {
                    this.restart_fetch_models_task(
                        observed_state,
                        observe_http.clone(),
                        observe_name.clone(),
                        cx,
                    );
                },
            )
            .detach();
            let mut discovery = DiscoveryState::new();
            discovery.restart_fetch_models_task(
                state_for_discovery.clone(),
                http_client_for_discovery.clone(),
                provider_name.clone(),
                cx,
            );
            discovery
        });

        Self {
            id: id.clone().into(),
            name: id.into(),
            http_client,
            state,
            discovery_state,
            request_limiters: ModelRateLimiters::default(),
        }
    }

    /// Every model this provider offers, in settings order.
    fn available_models<'a>(&self, cx: &'a App) -> &'a [AvailableModel] {
        &self.state.read(cx).settings.available_models
    }

    fn language_model(&self, model: &AvailableModel) -> LanguageModel {
        LanguageModel {
            supports_tools: model.capabilities.tools,
            supports_images: model.capabilities.images,
            tool_choice_support: LanguageModelToolChoiceSupport {
                auto: model.capabilities.tools,
                any: model.capabilities.tools,
                none: true,
            },
            prompt_compaction_strategy: PromptCompactionStrategy::RebuildPrompt,
            supports_streaming_tools: true,
            supports_thinking: default_thinking_reasoning_effort(model).is_some(),
            supported_effort_levels: supported_reasoning_effort_levels(model).into(),
            supports_split_token_display: true,
            max_output_tokens: model.max_output_tokens,
            ..LanguageModel::new(
                LanguageModelId::from(model.name.clone()),
                LanguageModelName::from(
                    model
                        .display_name
                        .clone()
                        .unwrap_or_else(|| model.name.clone()),
                ),
                self.id.clone(),
                self.name.clone(),
                format!("openai/{}", model.name),
                model.max_tokens,
            )
        }
    }

    /// The current configuration of `model`, if this provider still offers it.
    /// Searches user-configured `available_models` first (taking precedence),
    /// then dynamically discovered models (`GI-112`).
    fn config(
        &self,
        model: &LanguageModel,
        cx: &App,
    ) -> Result<AvailableModel, LanguageModelCompletionError> {
        self.available_models(cx)
            .iter()
            .find(|available| available.name == model.id.0.as_ref())
            .or_else(|| {
                self.discovery_state
                    .read(cx)
                    .fetched_models
                    .iter()
                    .find(|available| available.name == model.id.0.as_ref())
            })
            .cloned()
            .ok_or_else(|| unavailable_error(model))
    }

    fn stream_chat_completion(
        &self,
        request_limiter: &RateLimiter,
        request: open_ai::Request,
        cx: &AsyncApp,
    ) -> BoxFuture<
        'static,
        Result<
            futures::stream::BoxStream<
                'static,
                Result<ResponseStreamEvent, LanguageModelCompletionError>,
            >,
            LanguageModelCompletionError,
        >,
    > {
        let http_client = self.http_client.clone();

        let (api_key, api_url, extra_headers) = self.state.read_with(cx, |state, _cx| {
            let api_url = &state.settings.api_url;
            (
                state.api_key_state.key(api_url),
                state.settings.api_url.clone(),
                state.settings.custom_headers.clone(),
            )
        });

        let provider = self.name.clone();
        let future = request_limiter.stream(async move {
            let Some(api_key) = api_key else {
                return Err(LanguageModelCompletionError::NoApiKey { provider });
            };
            let request = stream_completion(
                http_client.as_ref(),
                provider.0.as_str(),
                &api_url,
                &api_key,
                request,
                &extra_headers,
            );
            let response = request.await?;
            Ok(response)
        });

        async move { Ok(future.await?.boxed()) }.boxed()
    }

    fn stream_response(
        &self,
        request_limiter: &RateLimiter,
        request: ResponseRequest,
        cx: &AsyncApp,
    ) -> BoxFuture<
        'static,
        Result<
            futures::stream::BoxStream<
                'static,
                Result<ResponsesStreamEvent, open_ai::RequestError>,
            >,
        >,
    > {
        let http_client = self.http_client.clone();

        let (api_key, api_url, extra_headers) = self.state.read_with(cx, |state, _cx| {
            let api_url = &state.settings.api_url;
            (
                state.api_key_state.key(api_url),
                state.settings.api_url.clone(),
                state.settings.custom_headers.clone(),
            )
        });

        let provider = self.name.clone();
        let future = request_limiter.stream(async move {
            let Some(api_key) = api_key else {
                return Err(LanguageModelCompletionError::NoApiKey { provider });
            };
            let request = stream_response(
                http_client.as_ref(),
                provider.0.as_str(),
                &api_url,
                &api_key,
                request,
                &extra_headers,
            );
            let response = request.await?;
            Ok(response)
        });

        async move { Ok(future.await?.boxed()) }.boxed()
    }
}

impl LanguageModelProviderState for OpenAiCompatibleLanguageModelProvider {
    type ObservableEntity = State;

    fn observable_entity(&self) -> Option<Entity<Self::ObservableEntity>> {
        Some(self.state.clone())
    }

    /// zed-kask (D76): observe discovered models as well as the shared state.
    fn subscribe<T: 'static>(
        &self,
        cx: &mut Context<T>,
        callback: impl Fn(&mut T, &mut Context<T>) + 'static,
    ) -> Option<gpui::Subscription> {
        let callback = std::rc::Rc::new(callback);
        let on_state = callback.clone();
        Some(gpui::Subscription::join(
            cx.observe(&self.state, move |this, _, cx| on_state(this, cx)),
            cx.observe(&self.discovery_state, move |this, _, cx| callback(this, cx)),
        ))
    }
}

impl LanguageModelProvider for OpenAiCompatibleLanguageModelProvider {
    fn id(&self) -> LanguageModelProviderId {
        self.id.clone()
    }

    fn name(&self) -> LanguageModelProviderName {
        self.name.clone()
    }

    fn icon(&self) -> IconOrSvg {
        IconOrSvg::Icon(IconName::AiOpenAiCompat)
    }

    fn default_model(&self, cx: &App) -> Option<LanguageModel> {
        let settings_models = &self.state.read(cx).settings.available_models;
        if let Some(model) = settings_models.first() {
            return Some(self.language_model(model));
        }
        // Fall back to the first discovered model when no static models are configured.
        self.discovery_state
            .read(cx)
            .fetched_models
            .first()
            .map(|model| self.language_model(model))
    }

    fn default_fast_model(&self, _cx: &App) -> Option<LanguageModel> {
        None
    }

    fn provided_models(&self, cx: &App) -> Vec<LanguageModel> {
        let settings_models = &self.state.read(cx).settings.available_models;
        let discovered_models = &self.discovery_state.read(cx).fetched_models;

        // Merge: settings models first (user-configured takes precedence),
        // then discovered models not already present by name.
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut models: Vec<AvailableModel> = Vec::new();
        for model in settings_models {
            seen.insert(model.name.clone());
            models.push(model.clone());
        }
        for model in discovered_models {
            if seen.insert(model.name.clone()) {
                models.push(model.clone());
            }
        }
        models
            .into_iter()
            .map(|model| self.language_model(&model))
            .collect()
    }

    fn is_authenticated(&self, cx: &App) -> bool {
        self.state.read(cx).is_authenticated()
    }

    fn authenticate(&self, cx: &mut App) -> Task<Result<(), AuthenticateError>> {
        self.state.update(cx, |state, cx| state.authenticate(cx))
    }

    fn refresh_models(&self, cx: &mut App) {
        let state = self.state.clone();
        let http_client = self.http_client.clone();
        let provider_name = self.name.clone();
        self.discovery_state.update(cx, |discovery, cx| {
            discovery.restart_fetch_models_task(state, http_client, provider_name, cx);
        });
    }

    fn settings_view(&self, _cx: &mut App) -> Option<ProviderSettingsView> {
        let state = self.state.clone();
        Some(ProviderSettingsView::SubPage(SubPageProviderSettings::new(
            move |window, cx| {
                cx.new(|cx| {
                    ApiCompatibleProviderConfigurationView::new(
                        state.clone(),
                        "OpenAI",
                        API_KEY_PLACEHOLDER,
                        window,
                        cx,
                    )
                })
                .into()
            },
        )))
    }

    fn set_api_key(&self, api_key: Option<String>, cx: &mut App) -> Task<Result<()>> {
        self.state
            .update(cx, |state, cx| state.set_api_key(api_key, cx))
    }
}

impl LanguageModelClient for OpenAiCompatibleLanguageModelProvider {
    fn stream_completion(
        &self,
        model: &LanguageModel,
        mut request: LanguageModelRequest,
        cx: &AsyncApp,
    ) -> BoxFuture<'static, Result<LanguageModelCompletionStream, LanguageModelCompletionError>>
    {
        let config = match cx.update(|cx| self.config(model, cx)) {
            Ok(config) => config,
            Err(error) => return async move { Err(error) }.boxed(),
        };
        let request_limiter = self.request_limiters.for_model(&model.id);
        // `speed` can leak in from a parent thread's model; this provider never
        // supports fast mode, and arbitrary compatible endpoints reject `service_tier`.
        request.speed = None;

        if config.capabilities.chat_completions {
            let reasoning_effort = chat_completion_reasoning_effort(&request, &config);
            let request = match into_open_ai(
                request,
                &config.name,
                config.capabilities.parallel_tool_calls,
                config.capabilities.prompt_cache_key,
                config.max_output_tokens,
                chat_completion_max_tokens_parameter(&config),
                reasoning_effort,
                config.capabilities.interleaved_reasoning,
            ) {
                Ok(request) => request,
                Err(error) => return async move { Err(error.into()) }.boxed(),
            };
            let completions = self.stream_chat_completion(&request_limiter, request, cx);
            let executor = cx.background_executor().clone();
            async move {
                let mapper = ChatCompletionEventMapper::new();
                Ok(language_model::stream_in_background(
                    mapper.map_stream(completions.await?).boxed(),
                    executor,
                ))
            }
            .boxed()
        } else {
            disable_response_thinking_for_none_effort(&mut request, &config);
            let request = match into_open_ai_response(
                request,
                &config.name,
                config.capabilities.parallel_tool_calls,
                config.capabilities.prompt_cache_key,
                config.max_output_tokens,
                default_thinking_reasoning_effort(&config),
                &self.id,
            ) {
                Ok(request) => request,
                Err(error) => return async move { Err(error.into()) }.boxed(),
            };
            let completions = self.stream_response(&request_limiter, request, cx);
            let compaction_state_owner = self.id.clone();
            let executor = cx.background_executor().clone();
            async move {
                let mapper = OpenAiResponseEventMapper::new(compaction_state_owner);
                Ok(language_model::stream_in_background(
                    mapper.map_stream(completions.await?).boxed(),
                    executor,
                ))
            }
            .boxed()
        }
    }
}

fn default_thinking_reasoning_effort(model: &AvailableModel) -> Option<open_ai::ReasoningEffort> {
    model
        .reasoning_effort
        .filter(|effort| *effort != open_ai::ReasoningEffort::None)
}

fn supported_reasoning_effort_levels(model: &AvailableModel) -> Vec<LanguageModelEffortLevel> {
    let Some(default_effort) = default_thinking_reasoning_effort(model) else {
        return Vec::new();
    };

    open_ai::ReasoningEffort::OPENAI_COMPATIBLE_SELECTABLE
        .into_iter()
        .map(|effort| LanguageModelEffortLevel {
            name: effort.label().into(),
            value: effort.value().into(),
            is_default: effort == default_effort,
            supports_disabling_thinking: None,
        })
        .collect()
}

fn selected_thinking_reasoning_effort(
    request: &LanguageModelRequest,
) -> Option<open_ai::ReasoningEffort> {
    request
        .thinking_effort
        .as_deref()
        .and_then(|effort| effort.parse::<open_ai::ReasoningEffort>().ok())
        .filter(|effort| *effort != open_ai::ReasoningEffort::None)
}

fn chat_completion_max_tokens_parameter(
    model: &AvailableModel,
) -> open_ai::completion::ChatCompletionMaxTokensParameter {
    if model.capabilities.max_tokens_parameter {
        open_ai::completion::ChatCompletionMaxTokensParameter::MaxTokens
    } else {
        open_ai::completion::ChatCompletionMaxTokensParameter::MaxCompletionTokens
    }
}

fn chat_completion_reasoning_effort(
    request: &LanguageModelRequest,
    model: &AvailableModel,
) -> Option<open_ai::ReasoningEffort> {
    if model.reasoning_effort == Some(open_ai::ReasoningEffort::None) {
        return Some(open_ai::ReasoningEffort::None);
    }

    if request.thinking_allowed {
        selected_thinking_reasoning_effort(request)
            .or_else(|| default_thinking_reasoning_effort(model))
    } else {
        Some(open_ai::ReasoningEffort::None)
    }
}

fn disable_response_thinking_for_none_effort(
    request: &mut LanguageModelRequest,
    model: &AvailableModel,
) {
    if model.reasoning_effort == Some(open_ai::ReasoningEffort::None) {
        request.thinking_allowed = false;
        request.thinking_effort = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    fn available_model(reasoning_effort: Option<open_ai::ReasoningEffort>) -> AvailableModel {
        AvailableModel {
            name: "custom-model".to_string(),
            display_name: None,
            max_tokens: 128_000,
            max_output_tokens: None,
            max_completion_tokens: None,
            reasoning_effort,
            capabilities: ModelCapabilities {
                chat_completions: false,
                ..Default::default()
            },
        }
    }

    #[test]
    fn configured_reasoning_effort_supports_thinking() {
        assert_eq!(
            default_thinking_reasoning_effort(&available_model(Some(
                open_ai::ReasoningEffort::High
            ))),
            Some(open_ai::ReasoningEffort::High)
        );
    }

    #[test]
    fn missing_or_none_reasoning_effort_does_not_support_thinking() {
        assert_eq!(
            default_thinking_reasoning_effort(&available_model(None)),
            None
        );
        assert_eq!(
            default_thinking_reasoning_effort(&available_model(Some(
                open_ai::ReasoningEffort::None
            ))),
            None
        );
    }

    #[test]
    fn supported_reasoning_effort_levels_use_configured_effort_as_default() {
        let effort_levels = supported_reasoning_effort_levels(&available_model(Some(
            open_ai::ReasoningEffort::High,
        )));
        let values = effort_levels
            .iter()
            .map(|level| level.value.as_ref())
            .collect::<Vec<_>>();

        assert_eq!(values, ["minimal", "low", "medium", "high", "xhigh", "max"]);
        assert_eq!(
            effort_levels
                .iter()
                .find(|level| level.is_default)
                .map(|level| level.value.as_ref()),
            Some("high")
        );
    }

    #[test]
    fn supported_reasoning_effort_levels_hide_missing_or_none_effort() {
        assert!(supported_reasoning_effort_levels(&available_model(None)).is_empty());
        assert!(
            supported_reasoning_effort_levels(&available_model(Some(
                open_ai::ReasoningEffort::None
            )))
            .is_empty()
        );
    }

    #[test]
    fn chat_completion_reasoning_effort_honors_request_and_configured_effort() {
        let model = available_model(Some(open_ai::ReasoningEffort::Medium));
        let mut request = LanguageModelRequest {
            thinking_allowed: true,
            ..Default::default()
        };

        assert_eq!(
            chat_completion_reasoning_effort(&request, &model),
            Some(open_ai::ReasoningEffort::Medium)
        );

        request.thinking_effort = Some("high".to_string());
        assert_eq!(
            chat_completion_reasoning_effort(&request, &model),
            Some(open_ai::ReasoningEffort::High)
        );

        request.thinking_effort = Some("not-supported".to_string());
        assert_eq!(
            chat_completion_reasoning_effort(&request, &model),
            Some(open_ai::ReasoningEffort::Medium)
        );

        request.thinking_allowed = false;
        assert_eq!(
            chat_completion_reasoning_effort(&request, &model),
            Some(open_ai::ReasoningEffort::None)
        );
    }

    #[test]
    fn chat_completion_reasoning_effort_sends_none_when_thinking_disallowed() {
        // Deliberate fork behavior (2026-08-23): when thinking is disallowed,
        // always send `ReasoningEffort::None` rather than omitting the field.
        let model = available_model(None);
        let request = LanguageModelRequest {
            thinking_allowed: false,
            ..Default::default()
        };

        assert_eq!(
            chat_completion_reasoning_effort(&request, &model),
            Some(open_ai::ReasoningEffort::None)
        );
    }

    #[test]
    fn chat_completion_reasoning_effort_preserves_explicit_none() {
        let model = available_model(Some(open_ai::ReasoningEffort::None));
        let request = LanguageModelRequest {
            thinking_allowed: true,
            thinking_effort: Some("high".to_string()),
            ..Default::default()
        };

        assert_eq!(
            chat_completion_reasoning_effort(&request, &model),
            Some(open_ai::ReasoningEffort::None)
        );
    }

    #[test]
    fn chat_completion_max_tokens_parameter_defaults_to_max_completion_tokens() {
        let model = available_model(Some(open_ai::ReasoningEffort::Medium));

        assert_eq!(
            chat_completion_max_tokens_parameter(&model),
            open_ai::completion::ChatCompletionMaxTokensParameter::MaxCompletionTokens
        );
    }

    #[test]
    fn chat_completion_max_tokens_parameter_uses_max_tokens_when_configured() {
        let mut model = available_model(Some(open_ai::ReasoningEffort::Medium));
        model.capabilities.max_tokens_parameter = true;

        assert_eq!(
            chat_completion_max_tokens_parameter(&model),
            open_ai::completion::ChatCompletionMaxTokensParameter::MaxTokens
        );
    }

    #[test]
    fn response_request_includes_reasoning_when_effort_is_configured() {
        let model = available_model(Some(open_ai::ReasoningEffort::High));
        let request = LanguageModelRequest {
            thinking_allowed: true,
            ..Default::default()
        };

        let request = into_open_ai_response(
            request,
            &model.name,
            model.capabilities.parallel_tool_calls,
            model.capabilities.prompt_cache_key,
            model.max_output_tokens,
            default_thinking_reasoning_effort(&model),
            &LanguageModelProviderId::new("test-compatible-provider"),
        )
        .unwrap();
        let serialized = serde_json::to_value(request).unwrap();

        assert_eq!(
            serialized["reasoning"],
            json!({ "effort": "high", "summary": "auto" })
        );
        assert_eq!(
            serialized["include"],
            json!(["reasoning.encrypted_content"])
        );
    }

    #[test]
    fn response_request_omits_reasoning_when_effort_is_missing() {
        let model = available_model(None);
        let request = LanguageModelRequest {
            thinking_allowed: true,
            ..Default::default()
        };

        let request = into_open_ai_response(
            request,
            &model.name,
            model.capabilities.parallel_tool_calls,
            model.capabilities.prompt_cache_key,
            model.max_output_tokens,
            default_thinking_reasoning_effort(&model),
            &LanguageModelProviderId::new("test-compatible-provider"),
        )
        .unwrap();
        let serialized = serde_json::to_value(request).unwrap();

        assert_eq!(serialized.get("reasoning"), None);
        assert_eq!(serialized.get("include"), None);
    }

    #[test]
    fn chat_completion_request_includes_selected_reasoning_effort() {
        let mut model = available_model(Some(open_ai::ReasoningEffort::Medium));
        model.capabilities.chat_completions = true;
        let request = LanguageModelRequest {
            thinking_allowed: true,
            thinking_effort: Some("high".to_string()),
            ..Default::default()
        };
        let reasoning_effort = chat_completion_reasoning_effort(&request, &model);

        let request = into_open_ai(
            request,
            &model.name,
            model.capabilities.parallel_tool_calls,
            model.capabilities.prompt_cache_key,
            model.max_output_tokens,
            chat_completion_max_tokens_parameter(&model),
            reasoning_effort,
            model.capabilities.interleaved_reasoning,
        )
        .unwrap();
        let serialized = serde_json::to_value(request).unwrap();

        assert_eq!(serialized["reasoning_effort"], json!("high"));
    }

    #[test]
    fn response_reasoning_effort_preserves_explicit_none() {
        let model = available_model(Some(open_ai::ReasoningEffort::None));
        let mut request = LanguageModelRequest {
            thinking_allowed: true,
            thinking_effort: Some("high".to_string()),
            ..Default::default()
        };

        disable_response_thinking_for_none_effort(&mut request, &model);
        assert!(!request.thinking_allowed);
        assert_eq!(request.thinking_effort, None);
    }

    struct NoCredentialsProvider;

    impl CredentialsProvider for NoCredentialsProvider {
        fn read_credentials<'a>(
            &'a self,
            _url: &'a str,
            _cx: &'a AsyncApp,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Option<(String, Vec<u8>)>>> + 'a>,
        > {
            Box::pin(async { Ok(None) })
        }

        fn write_credentials<'a>(
            &'a self,
            _url: &'a str,
            _username: &'a str,
            _password: &'a [u8],
            _cx: &'a AsyncApp,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>> {
            Box::pin(async { Ok(()) })
        }

        fn delete_credentials<'a>(
            &'a self,
            _url: &'a str,
            _cx: &'a AsyncApp,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>> {
            Box::pin(async { Ok(()) })
        }
    }

    /// D76 pin: a successful discovery must not re-trigger discovery. The
    /// fetch task notifies the shared provider state so the model registry
    /// re-reads `provided_models`; discovery also observes that state, so
    /// without a guard every success started the next fetch — a continuous
    /// `/models` polling loop that kept the foreground thread and every model
    /// picker busy (live 2026-09-24: ~12 discovery completions per 5 s and
    /// ~1,000 model-picker notifies per 5 s while idle).
    #[gpui::test]
    async fn successful_discovery_does_not_restart_itself(cx: &mut gpui::TestAppContext) {
        use gpui::UpdateGlobal as _;
        use http_client::{AsyncBody, FakeHttpClient, Response};
        use settings::SettingsStore;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let requests = Arc::new(AtomicUsize::new(0));
        let http_client = FakeHttpClient::create({
            let requests = requests.clone();
            move |request| {
                let requests = requests.clone();
                async move {
                    if request.uri().path().ends_with("/models") {
                        requests.fetch_add(1, Ordering::SeqCst);
                    }
                    Ok(Response::builder()
                        .status(200)
                        .body(AsyncBody::from(r#"{"data":[{"id":"discovered-model"}]}"#))?)
                }
            }
        });

        let provider = cx.update(|cx| {
            let settings_store = SettingsStore::test(cx);
            cx.set_global(settings_store);
            crate::AllLanguageModelSettings::register(cx);
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings
                        .language_models
                        .get_or_insert_default()
                        .openai_compatible = Some(
                        [(
                            Arc::from("TestDiscovery"),
                            settings::OpenAiCompatibleSettingsContent {
                                api_url: "https://example.test/v1".to_string(),
                                available_models: Vec::new(),
                                custom_headers: None,
                                auto_discover: true,
                            },
                        )]
                        .into_iter()
                        .collect(),
                    );
                });
            });
            OpenAiCompatibleLanguageModelProvider::new(
                Arc::from("TestDiscovery"),
                http_client,
                Arc::new(NoCredentialsProvider),
                cx,
            )
        });
        let store = provider.state.update(cx, |state, cx| {
            state.set_api_key(Some("key".to_string()), cx)
        });
        // Bounded ticks, not `run_until_parked`: a self-restarting discovery
        // loop never parks, which would hang the test instead of failing it.
        for _ in 0..500 {
            if !cx.executor().tick() {
                break;
            }
        }
        store.await.unwrap();
        for _ in 0..500 {
            if !cx.executor().tick() {
                break;
            }
        }

        assert_eq!(
            requests.load(Ordering::SeqCst),
            1,
            "storing a key must discover models exactly once, not poll /models"
        );
        cx.update(|cx| {
            assert!(
                provider
                    .provided_models(cx)
                    .iter()
                    .any(|model| model.id().0.as_ref() == "discovered-model"),
                "the discovered model must reach provided_models"
            );
        });

        cx.run_until_parked();
        assert_eq!(
            requests.load(Ordering::SeqCst),
            1,
            "a completed discovery must not start another /models request"
        );

        // The registry learns about discovered models through `subscribe`,
        // which must fire on discovery completion now that the shared state
        // is no longer notified.
        let notified = Arc::new(AtomicUsize::new(0));
        let observer = cx.update(|cx| {
            cx.new(|cx: &mut Context<()>| {
                let notified = notified.clone();
                provider
                    .subscribe(cx, move |_, _| {
                        notified.fetch_add(1, Ordering::SeqCst);
                    })
                    .expect("provider exposes a subscription")
                    .detach();
            })
        });
        provider.discovery_state.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(notified.load(Ordering::SeqCst), 1);
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        drop(observer);
    }

    /// D76 pin: the discovery-failure warn must format the error with
    /// anyhow's alternate Display (`{e:#}`) so the source chain (connect
    /// vs DNS vs TLS vs timeout) is logged. The plain `{e}` left transport
    /// failures undiagnosable — "error sending request" with no cause
    /// (observed 2026-09-04: the DeepInfra discovery failure).
    #[test]
    fn discovery_failure_warn_includes_error_source_chain() {
        let source = include_str!("open_ai_compatible.rs");
        // Split the needle so the test's own source cannot satisfy the search.
        let needle = concat!("model discovery from {api_url} failed: ", "{e:#}");
        assert!(
            source.contains(needle),
            "the discovery warn must use {{e:#}} (anyhow source chain), not plain {{e}}"
        );
    }

    #[gpui::test]
    async fn discovery_retries_transient_error_and_refresh_models_retriggers(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::UpdateGlobal as _;
        use http_client::{AsyncBody, FakeHttpClient, Response};
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct NoCredentialsProvider;
        impl CredentialsProvider for NoCredentialsProvider {
            fn read_credentials<'a>(
                &'a self,
                _url: &'a str,
                _cx: &'a AsyncApp,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<Option<(String, Vec<u8>)>>> + 'a>,
            > {
                Box::pin(async { Ok(None) })
            }
            fn write_credentials<'a>(
                &'a self,
                _url: &'a str,
                _username: &'a str,
                _password: &'a [u8],
                _cx: &'a AsyncApp,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>> {
                Box::pin(async { Ok(()) })
            }
            fn delete_credentials<'a>(
                &'a self,
                _url: &'a str,
                _cx: &'a AsyncApp,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + 'a>> {
                Box::pin(async { Ok(()) })
            }
        }

        let requests = Arc::new(AtomicUsize::new(0));
        let requests_in_client = requests.clone();
        let http_client = FakeHttpClient::create(move |_req| {
            let requests = requests_in_client.clone();
            async move {
                let call = requests.fetch_add(1, Ordering::SeqCst);
                if call == 0 {
                    Err(anyhow::anyhow!("connect timed out"))
                } else {
                    Ok(Response::builder()
                        .status(200)
                        .body(AsyncBody::from(r#"{"data":[{"id":"recovered-model"}]}"#))?)
                }
            }
        });

        cx.update(|cx| {
            let settings_store = settings::SettingsStore::test(cx);
            cx.set_global(settings_store);
            crate::AllLanguageModelSettings::register(cx);
            settings::SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    let lm = settings.language_models.get_or_insert_default();
                    lm.openai_compatible = Some(
                        [(
                            Arc::from("TestRetryDiscovery"),
                            settings::OpenAiCompatibleSettingsContent {
                                api_url: "https://example.test/v1".to_string(),
                                available_models: Vec::new(),
                                custom_headers: None,
                                auto_discover: true,
                            },
                        )]
                        .into_iter()
                        .collect(),
                    );
                });
            });
        });

        let provider = cx.update(|cx| {
            OpenAiCompatibleLanguageModelProvider::new(
                Arc::from("TestRetryDiscovery"),
                http_client,
                Arc::new(NoCredentialsProvider),
                cx,
            )
        });

        cx.update(|cx| provider.set_api_key(Some("test-key".to_string()), cx))
            .await
            .unwrap();
        cx.run_until_parked();

        assert_eq!(requests.load(Ordering::SeqCst), 1);
        assert!(cx.read(|cx| provider.provided_models(cx).is_empty()));

        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();

        assert_eq!(requests.load(Ordering::SeqCst), 2);
        assert!(cx.read(|cx| {
            provider
                .provided_models(cx)
                .iter()
                .any(|m| m.id().0.as_ref() == "recovered-model")
        }));

        // Explicit refresh_models re-triggers discovery.
        cx.update(|cx| provider.refresh_models(cx));
        cx.run_until_parked();
        assert_eq!(requests.load(Ordering::SeqCst), 3);
    }
}
