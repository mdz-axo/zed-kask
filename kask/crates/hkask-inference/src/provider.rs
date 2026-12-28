//! Strict media routing: resolve the operation's model once, then dispatch to
//! exactly the named provider. Provider errors retain their type; no fallback.

use hkask_types::{InferenceError, MediaGenerateParams};
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Retry/breaker policy for the child-local media provider path.
///
/// The media server calls providers directly (no zed bridge), so it needs the
/// same stability discipline the bridge applies to chat: bounded retries for
/// transient failures and a per-provider circuit breaker. Permanent failures
/// (auth, configuration, model/request errors) are never retried.
#[derive(Debug, Clone)]
pub struct MediaResilienceConfig {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    pub failure_threshold: u32,
    pub open_duration: Duration,
}

impl Default for MediaResilienceConfig {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(8),
            failure_threshold: 3,
            open_duration: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct BreakerState {
    consecutive_failures: u32,
    open_until: Option<Instant>,
    half_open_in_flight: bool,
}

/// Per-provider circuit breakers for media dispatch.
#[derive(Debug)]
pub struct MediaResilience {
    config: MediaResilienceConfig,
    breakers: Mutex<HashMap<&'static str, BreakerState>>,
}

impl Default for MediaResilience {
    fn default() -> Self {
        Self::new(MediaResilienceConfig::default())
    }
}

impl MediaResilience {
    #[must_use]
    pub fn new(config: MediaResilienceConfig) -> Self {
        Self {
            config,
            breakers: Mutex::new(HashMap::new()),
        }
    }

    fn is_transient(error: &InferenceError) -> bool {
        matches!(
            error,
            InferenceError::Timeout(_)
                | InferenceError::Connection(_)
                | InferenceError::Overloaded(_)
        )
    }

    fn check(&self, provider: &'static str) -> Result<HalfOpenGuard<'_>, InferenceError> {
        let mut breakers = self.breakers.lock().unwrap_or_else(|e| e.into_inner());
        let state = breakers.entry(provider).or_default();
        let now = Instant::now();
        let mut acquired_half_open = false;
        if let Some(open_until) = state.open_until {
            if open_until > now {
                return Err(InferenceError::CircuitOpen(format!(
                    "media provider {provider} circuit is open"
                )));
            }
            // Cooldown elapsed: allow exactly one half-open probe.
            if state.half_open_in_flight {
                return Err(InferenceError::CircuitOpen(format!(
                    "media provider {provider} circuit is half-open"
                )));
            }
            state.half_open_in_flight = true;
            acquired_half_open = true;
        }
        Ok(HalfOpenGuard {
            breakers: &self.breakers,
            provider,
            active: acquired_half_open,
        })
    }

    fn record_success(&self, provider: &'static str) {
        let mut breakers = self.breakers.lock().unwrap_or_else(|e| e.into_inner());
        breakers.insert(provider, BreakerState::default());
    }

    fn record_failure(&self, provider: &'static str) {
        let mut breakers = self.breakers.lock().unwrap_or_else(|e| e.into_inner());
        let state = breakers.entry(provider).or_default();
        state.consecutive_failures = state.consecutive_failures.saturating_add(1);
        state.half_open_in_flight = false;
        if state.consecutive_failures >= self.config.failure_threshold {
            state.open_until = Some(Instant::now() + self.config.open_duration);
        }
    }

    fn backoff_delay(&self, attempt: u32) -> Duration {
        let exponent = attempt.saturating_sub(1).min(16);
        let scaled = self
            .config
            .base_delay
            .checked_mul(1u32 << exponent)
            .unwrap_or(self.config.max_delay)
            .min(self.config.max_delay);
        crate::jittered_backoff(scaled)
    }

    async fn execute(
        &self,
        provider: &dyn MediaProvider,
        op: MediaOp,
        params: &MediaGenerateParams,
    ) -> Result<Value, InferenceError> {
        let provider_id = provider.id();
        let mut attempt = 0u32;
        loop {
            let mut half_open_guard = self.check(provider_id)?;
            attempt += 1;
            match provider.execute(op, params).await {
                Ok(value) => {
                    half_open_guard.disarm();
                    self.record_success(provider_id);
                    return Ok(value);
                }
                Err(error) if Self::is_transient(&error) => {
                    half_open_guard.disarm();
                    self.record_failure(provider_id);
                    if attempt >= self.config.max_attempts {
                        return Err(error);
                    }
                    // Fail fast without sleeping if this failure just opened the breaker.
                    drop(self.check(provider_id)?);
                    tokio::time::sleep(self.backoff_delay(attempt)).await;
                }
                Err(error) => {
                    // The provider answered; the request was rejected. That is
                    // not an availability failure, so it must not open the
                    // breaker — but it is also not retried.
                    half_open_guard.disarm();
                    self.record_success(provider_id);
                    return Err(error);
                }
            }
        }
    }
}

/// Releases `half_open_in_flight` if a half-open probe future is cancelled or
/// dropped before `record_success`/`record_failure` runs (GI-185).
struct HalfOpenGuard<'a> {
    breakers: &'a std::sync::Mutex<std::collections::HashMap<&'static str, BreakerState>>,
    provider: &'static str,
    active: bool,
}

impl HalfOpenGuard<'_> {
    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for HalfOpenGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let mut breakers = self.breakers.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(state) = breakers.get_mut(self.provider) {
                state.half_open_in_flight = false;
            }
        }
    }
}

/// A research-media operation. Each provider declares which subset it
/// [`MediaProvider::supports`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaOp {
    Transcribe,
    /// LLM reasoning over audio input — chat completions with `input_audio`
    /// content parts (the OpenAI audio-chat format). Audio in + prompt,
    /// text out; the Educt speaker pass's primary source.
    ChatAudio,
    /// Chat under a strict JSON Schema — OpenRouter structured outputs
    /// (`response_format: json_schema`). The provider enforces the schema;
    /// the Educt v2 pass mode's opt-in measurement instrument.
    ChatJson,
}

/// Parse the string op name used by `InferencePort::media_generate`.
///
/// expect: "The system maps string media ops to typed registry ops"
/// pre:  op is a known media op string
/// post: returns Ok(MediaOp), or Err(Model) for an unknown op
impl std::str::FromStr for MediaOp {
    type Err = InferenceError;
    fn from_str(op: &str) -> Result<Self, Self::Err> {
        match op {
            "transcribe" => Ok(Self::Transcribe),
            "chat_audio" => Ok(Self::ChatAudio),
            "chat_json" => Ok(Self::ChatJson),
            other => Err(InferenceError::Model(format!("unknown media op: {other}"))),
        }
    }
}

impl MediaOp {
    pub(crate) fn model_env(self) -> &'static str {
        match self {
            // The transcript-pipeline ops resolve the STT model (the
            // operator's 2026-09-09 ruling): transcribe, chat_audio, and
            // chat_json all resolve HKASK_MEDIA_STT_MODEL when no override is supplied.
            Self::Transcribe | Self::ChatAudio | Self::ChatJson => "HKASK_MEDIA_STT_MODEL",
        }
    }

    /// The canonical string name (matches `InferencePort::media_generate` op).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Transcribe => "transcribe",
            Self::ChatAudio => "chat_audio",
            Self::ChatJson => "chat_json",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EchoProvider(&'static str);

    impl MediaProvider for EchoProvider {
        fn id(&self) -> &'static str {
            self.0
        }
        fn supports(&self, _: MediaOp) -> bool {
            true
        }
        fn execute<'a>(
            &'a self,
            _: MediaOp,
            params: &'a MediaGenerateParams,
        ) -> Pin<Box<dyn Future<Output = Result<Value, InferenceError>> + Send + 'a>> {
            Box::pin(
                async move { Ok(serde_json::json!({"provider": self.0, "model": params.model})) },
            )
        }
    }

    struct FlakyProvider {
        id: &'static str,
        remaining_failures: std::sync::atomic::AtomicU32,
        calls: std::sync::atomic::AtomicU32,
    }

    impl MediaProvider for FlakyProvider {
        fn id(&self) -> &'static str {
            self.id
        }
        fn supports(&self, _: MediaOp) -> bool {
            true
        }
        fn execute<'a>(
            &'a self,
            _: MediaOp,
            _: &'a MediaGenerateParams,
        ) -> Pin<Box<dyn Future<Output = Result<Value, InferenceError>> + Send + 'a>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let fails = self
                .remaining_failures
                .try_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |remaining| remaining.checked_sub(1),
                )
                .is_ok();
            Box::pin(async move {
                if fails {
                    Err(InferenceError::Connection("transient".into()))
                } else {
                    Ok(serde_json::json!({"ok": true}))
                }
            })
        }
    }

    struct AlwaysFailProvider {
        id: &'static str,
        calls: std::sync::atomic::AtomicU32,
        error: fn() -> InferenceError,
    }

    impl MediaProvider for AlwaysFailProvider {
        fn id(&self) -> &'static str {
            self.id
        }
        fn supports(&self, _: MediaOp) -> bool {
            true
        }
        fn execute<'a>(
            &'a self,
            _: MediaOp,
            _: &'a MediaGenerateParams,
        ) -> Pin<Box<dyn Future<Output = Result<Value, InferenceError>> + Send + 'a>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let error = (self.error)();
            Box::pin(async move { Err(error) })
        }
    }

    fn test_resilience(max_attempts: u32, failure_threshold: u32) -> MediaResilience {
        MediaResilience::new(MediaResilienceConfig {
            max_attempts,
            base_delay: Duration::from_millis(1),
            max_delay: Duration::from_millis(2),
            failure_threshold,
            open_duration: Duration::from_secs(60),
        })
    }

    #[tokio::test]
    async fn transient_media_failures_retry_then_succeed() {
        let provider = Arc::new(FlakyProvider {
            id: "deepinfra",
            remaining_failures: std::sync::atomic::AtomicU32::new(2),
            calls: std::sync::atomic::AtomicU32::new(0),
        });
        let registry =
            ProviderRegistry::with_resilience(vec![provider.clone()], test_resilience(3, 10));
        let result = registry
            .execute(
                MediaOp::Transcribe,
                &MediaGenerateParams {
                    model: Some("DeepInfra/flaky-model".into()),
                    ..Default::default()
                },
            )
            .await;
        assert!(result.is_ok(), "third attempt must succeed: {result:?}");
        assert_eq!(
            provider.calls.load(std::sync::atomic::Ordering::SeqCst),
            3,
            "two transient failures must be retried"
        );
    }

    #[tokio::test]
    async fn permanent_media_failures_are_not_retried() {
        let provider = Arc::new(AlwaysFailProvider {
            id: "deepinfra",
            calls: std::sync::atomic::AtomicU32::new(0),
            error: || InferenceError::Auth("bad key".into()),
        });
        let registry =
            ProviderRegistry::with_resilience(vec![provider.clone()], test_resilience(3, 10));
        let result = registry
            .execute(
                MediaOp::Transcribe,
                &MediaGenerateParams {
                    model: Some("DeepInfra/auth-model".into()),
                    ..Default::default()
                },
            )
            .await;
        assert!(matches!(result, Err(InferenceError::Auth(_))));
        assert_eq!(
            provider.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "an authorization failure must not be retried"
        );
    }

    #[tokio::test]
    async fn media_breaker_opens_and_short_circuits() {
        let provider = Arc::new(AlwaysFailProvider {
            id: "deepinfra",
            calls: std::sync::atomic::AtomicU32::new(0),
            error: || InferenceError::Connection("down".into()),
        });
        let registry =
            ProviderRegistry::with_resilience(vec![provider.clone()], test_resilience(1, 2));
        let params = MediaGenerateParams {
            model: Some("DeepInfra/down-model".into()),
            ..Default::default()
        };
        for _ in 0..2 {
            assert!(matches!(
                registry.execute(MediaOp::Transcribe, &params).await,
                Err(InferenceError::Connection(_))
            ));
        }
        assert!(matches!(
            registry.execute(MediaOp::Transcribe, &params).await,
            Err(InferenceError::CircuitOpen(_))
        ));
        assert_eq!(
            provider.calls.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "an open breaker must not invoke the provider"
        );
    }

    #[tokio::test]
    async fn media_breaker_half_open_probe_closes_on_success() {
        let provider = Arc::new(FlakyProvider {
            id: "deepinfra",
            remaining_failures: std::sync::atomic::AtomicU32::new(1),
            calls: std::sync::atomic::AtomicU32::new(0),
        });
        let registry = ProviderRegistry::with_resilience(
            vec![provider.clone()],
            MediaResilience::new(MediaResilienceConfig {
                max_attempts: 1,
                base_delay: Duration::from_millis(1),
                max_delay: Duration::from_millis(2),
                failure_threshold: 1,
                open_duration: Duration::from_millis(50),
            }),
        );
        let params = MediaGenerateParams {
            model: Some("DeepInfra/recovering-model".into()),
            ..Default::default()
        };
        assert!(matches!(
            registry.execute(MediaOp::Transcribe, &params).await,
            Err(InferenceError::Connection(_))
        ));
        assert!(matches!(
            registry.execute(MediaOp::Transcribe, &params).await,
            Err(InferenceError::CircuitOpen(_))
        ));
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(
            registry.execute(MediaOp::Transcribe, &params).await.is_ok(),
            "the half-open probe must reach the recovered provider"
        );
        assert!(
            registry.execute(MediaOp::Transcribe, &params).await.is_ok(),
            "a successful probe must close the breaker"
        );
    }

    /// expect: "My OpenRouter model never sends my media to DeepInfra."
    /// [P1] Motivating: honor the user's selected provider.
    /// dcterms:identifier: ProviderRegistry::execute
    #[tokio::test]
    async fn qualified_model_selects_provider_not_registration_order() {
        let registry = ProviderRegistry::new(vec![
            Arc::new(EchoProvider("deepinfra")),
            Arc::new(EchoProvider("openrouter")),
        ]);
        let result = registry
            .execute(
                MediaOp::Transcribe,
                &MediaGenerateParams {
                    model: Some("OpenRouter/openai/whisper-1".into()),
                    ..Default::default()
                },
            )
            .await
            .expect("selected provider succeeds");
        assert_eq!(result["provider"], "openrouter");
        assert_eq!(result["model"], "openai/whisper-1");
    }

    #[test]
    fn chat_audio_op_round_trips() {
        let op: MediaOp = "chat_audio".parse().expect("chat_audio parses");
        assert_eq!(op, MediaOp::ChatAudio);
        assert_eq!(op.as_str(), "chat_audio");
    }

    #[test]
    fn chat_json_op_round_trips() {
        let op: MediaOp = "chat_json".parse().expect("chat_json parses");
        assert_eq!(op, MediaOp::ChatJson);
        assert_eq!(op.as_str(), "chat_json");
    }
}

/// One provider behind the media membrane.
///
/// Implementations map the unified [`MediaGenerateParams`] to their
/// provider-specific call. The trait is `Send + Sync` so providers can live in
/// an `Arc<dyn MediaProvider>` behind the registry.
pub trait MediaProvider: Send + Sync {
    /// Stable provider id (e.g. `"openrouter"`) for logging / audit.
    fn id(&self) -> &'static str;

    /// Whether this provider can serve `op`; never authorizes another provider.
    fn supports(&self, op: MediaOp) -> bool;

    /// Execute `op` with resolved params, not user-facing configuration.
    ///
    /// Direct callers must supply a nonempty provider-local `params.model`
    /// (no provider prefix). Use `ProviderRegistry::execute` for user-facing models:
    /// adapters never resolve environment defaults or strip provider prefixes.
    /// Both selection and adapter execution validate provider-local URL safety;
    /// model components are identifiers, never query/fragment or traversal syntax.
    ///
    /// Implementations extract the fields they need from `params` (cloning
    /// owned `String`s into the future scope) and call their provider-specific
    /// method. The returned future borrows `self` and `params` for `'a`.
    fn execute<'a>(
        &'a self,
        op: MediaOp,
        params: &'a MediaGenerateParams,
    ) -> Pin<Box<dyn Future<Output = Result<Value, InferenceError>> + Send + 'a>>;
}

/// Validate model identity before either JSON dispatch or native URL construction.
/// Shared with direct adapters so bypassing the registry cannot bypass URL safety.
///
/// expect: "My model ID cannot change the authenticated request's endpoint."
/// [P4] Motivating; [P1] Constraining: preserve valid model names, not URL syntax.
/// pre: provider-local model, without a routing prefix.
/// post: no empty/dot path components, URL delimiters/escapes, whitespace, or controls.
pub(crate) fn validate_provider_local_model(model: &str) -> Result<(), InferenceError> {
    if model
        .split('/')
        .any(|component| matches!(component, "" | "." | ".."))
        || model.chars().any(|character| {
            character.is_whitespace()
                || character.is_control()
                || matches!(character, '?' | '#' | '\\' | '%')
        })
    {
        return Err(InferenceError::Model(
            "media models require OpenRouter/<model> or DeepInfra/<model>; the provider-local model must have nonempty slash-separated components, no . or .. components, and no whitespace, control characters, ?, #, backslash, or % escapes".into(),
        ));
    }
    Ok(())
}

/// Registered media backends, looked up by the selected provider's name.
/// Registration order never grants permission to dispatch elsewhere.
pub struct ProviderRegistry {
    providers: Vec<Arc<dyn MediaProvider>>,
    resilience: MediaResilience,
}

impl ProviderRegistry {
    #[must_use]
    pub fn new(providers: Vec<Arc<dyn MediaProvider>>) -> Self {
        Self {
            providers,
            resilience: MediaResilience::default(),
        }
    }

    #[cfg(test)]
    #[must_use]
    pub fn with_resilience(
        providers: Vec<Arc<dyn MediaProvider>>,
        resilience: MediaResilience,
    ) -> Self {
        Self {
            providers,
            resilience,
        }
    }

    /// expect: "My media goes only to the provider I selected, including on failure."
    /// [P1] Motivating: preserve the user's model and provider choice.
    /// [P4] Constraining: no implicit cross-provider data transfer.
    /// pre: model override or per-operation configuration uses a full provider prefix;
    /// fixed-model operations carry no override.
    /// post: at most one provider executes, with only the provider-local model;
    /// invalid selection performs no request; provider errors return unchanged.
    pub async fn execute(
        &self,
        op: MediaOp,
        params: &MediaGenerateParams,
    ) -> Result<Value, InferenceError> {
        let mut params = params.clone();
        let variable = op.model_env();
        let model = match params.model.as_ref() {
            Some(model) => model.clone(),
            None => std::env::var(variable).map_err(|_| {
                InferenceError::NotConfigured(format!(
                    "set {variable} or pass a provider-qualified model for {}",
                    op.as_str()
                ))
            })?,
        };
        let invalid_model = || {
            InferenceError::Model(
                "media models require OpenRouter/<model> or DeepInfra/<model>; use full provider names, a nonempty model, and no whitespace".into()
            )
        };
        let (prefix, local_model) = model.split_once('/').ok_or_else(invalid_model)?;
        validate_provider_local_model(local_model)?;
        let (provider_name, credential) = if prefix.eq_ignore_ascii_case("OpenRouter") {
            ("openrouter", "OPENROUTER_API_KEY")
        } else if prefix.eq_ignore_ascii_case("DeepInfra") {
            ("deepinfra", "DEEPINFRA_API_KEY")
        } else {
            return Err(invalid_model());
        };
        params.model = Some(local_model.to_owned());
        let mut matching = self
            .providers
            .iter()
            .filter(|provider| provider.id().eq_ignore_ascii_case(provider_name));
        let provider = matching.next().ok_or_else(|| {
            InferenceError::NotConfigured(format!(
                "{provider_name} is not configured for {}; set {credential}",
                op.as_str()
            ))
        })?;
        if matching.next().is_some() {
            return Err(InferenceError::Model(format!(
                "ambiguous media provider registration: {provider_name}"
            )));
        }
        if !provider.supports(op) {
            return Err(InferenceError::Model(format!(
                "{provider_name} does not support {}; choose a supported provider-qualified model",
                op.as_str()
            )));
        }
        self.resilience
            .execute(provider.as_ref(), op, &params)
            .await
    }
}
