//! Research-media provider implementations for OpenRouter and DeepInfra.
//!
//! Both providers implement [`MediaProvider`] and are registered in
//! [`crate::media_router::MediaRouter::new`]. Providers are constructed
//! lazily — only when their API key is present.
//!
//! ## DeepInfra
//!
//! DeepInfra serves speech-to-text via its OpenAI-compatible transcriptions
//! endpoint (`/v1/openai/audio/transcriptions`) with multipart form upload.
//!
//! ## OpenRouter
//!
//! OpenRouter serves research-media operations via:
//! - **STT**: `/v1/audio/transcriptions` (base64 JSON input, returns JSON)
//! - **Audio-input & structured chat**: `/v1/chat/completions` (`chat_audio`, `chat_json`)

use crate::config::InferenceConfig;
use crate::openai_compat::{
    extract_provider_error_from_value, format_error_chain, sanitize_error_body,
};
use crate::provider::{MediaOp, MediaProvider, validate_provider_local_model};
use hkask_types::{InferenceError, MediaGenerateParams};
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Maximum provider JSON response body retained before parsing (kept as a
/// literal product for `check-security-boundaries.sh` P2.9 witness).
const MAX_MEDIA_PROVIDER_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// Structured failure from [`read_response_text_bounded`].
#[derive(Debug, thiserror::Error)]
pub(crate) enum BoundedBodyError {
    #[error("{label} response Content-Length {content_length} exceeds {max_bytes}-byte limit")]
    ContentLengthExceeded {
        label: String,
        content_length: u64,
        max_bytes: usize,
    },
    #[error("{label} response body exceeded {max_bytes}-byte limit")]
    BodyExceeded { label: String, max_bytes: usize },
    #[error("{label} response body read failed: {}", format_error_chain(source))]
    ReadFailed {
        label: String,
        #[source]
        source: reqwest::Error,
    },
}

impl BoundedBodyError {
    pub(crate) fn is_timeout(&self) -> bool {
        matches!(self, Self::ReadFailed { source, .. } if source.is_timeout())
    }
}

/// Read an HTTP response body into a `String` up to `max_bytes`, failing before
/// unbounded allocation when `Content-Length` or streamed chunks exceed the cap.
pub(crate) async fn read_response_text_bounded(
    mut response: reqwest::Response,
    label: &str,
    max_bytes: usize,
) -> Result<String, BoundedBodyError> {
    if let Some(content_length) = response.content_length()
        && content_length > max_bytes as u64
    {
        return Err(BoundedBodyError::ContentLengthExceeded {
            label: label.to_string(),
            content_length,
            max_bytes,
        });
    }
    let mut bytes = Vec::new();
    loop {
        let next = response.chunk().await;
        let Some(chunk) = next.map_err(|source| BoundedBodyError::ReadFailed {
            label: label.to_string(),
            source,
        })?
        else {
            break;
        };
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(BoundedBodyError::BodyExceeded {
                label: label.to_string(),
                max_bytes,
            });
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Classify a non-success HTTP response from a media provider. A 401/403
/// means the credential is present but rejected (invalid, expired, or
/// unauthorized for the resource) — an authorization failure (`Auth`),
/// which downstream MCP servers surface as `permission_denied` so the
/// operator sees "fix your key" instead of "retry later". Every other
/// status stays a connection error. `prefix` names the provider +
/// endpoint in the message (e.g. "DeepInfra STT").
fn provider_http_error(prefix: &str, status: reqwest::StatusCode, body: &str) -> InferenceError {
    let message = format!("{prefix} {status}: {}", sanitize_error_body(body));
    match status.as_u16() {
        401 | 403 => InferenceError::Auth(message),
        429 => InferenceError::Overloaded(message),
        _ => InferenceError::Connection(message),
    }
}

// ── DeepInfra ─────────────────────────────────────────────────────────────

/// DeepInfra research-media backend (STT via OpenAI-compatible transcriptions
/// endpoint). Requires `DEEPINFRA_API_KEY`.
pub struct DeepInfraMediaProvider {
    base_url: String,
    api_key: String,
    client: Arc<reqwest::Client>,
}

impl DeepInfraMediaProvider {
    /// Construct from inference config. Returns `Err` if the API key is empty.
    pub fn new(
        config: &InferenceConfig,
        client: Arc<reqwest::Client>,
    ) -> Result<Self, InferenceError> {
        if config.deepinfra_api_key.is_empty() {
            return Err(InferenceError::NotConfigured(
                "DeepInfra API key not configured (set DEEPINFRA_API_KEY)".into(),
            ));
        }
        Ok(Self {
            base_url: config.deepinfra_base_url.clone(),
            api_key: config.deepinfra_api_key.clone(),
            client,
        })
    }

    /// The OpenAI-compatible speech-to-transcript endpoint (the
    /// documented serving path for Nemotron 3.5 Transcribe; the native
    /// `/v1/inference/{model}` arm's word-timestamps response proved
    /// unstable — word-keyed once, then segment-only across 7 same-day
    /// requests 2026-10-29, then a monolithic-segment response
    /// 2026-11-02).
    fn openai_transcriptions_url(&self) -> Result<reqwest::Url, InferenceError> {
        let invalid_base = || {
            InferenceError::NotConfigured(
                "DEEPINFRA_BASE_URL must be an absolute hierarchical URL".into(),
            )
        };
        let mut url = reqwest::Url::parse(&self.base_url).map_err(|_| invalid_base())?;
        url.path_segments_mut()
            .map_err(|_| invalid_base())?
            .pop_if_empty()
            .extend(["v1", "openai", "audio", "transcriptions"]);
        Ok(url)
    }

    /// Transcribe audio via DeepInfra's OpenAI-compatible speech-to-text
    /// endpoint (`/v1/openai/audio/transcriptions`, multipart upload).
    ///
    /// Nemotron 3.5 Transcribe is served here with `response_format:
    /// verbose_json` and word+segment timestamp granularities
    /// (DeepInfra's release documentation, 2026-10-28) — the OpenAI
    /// verbose_json shape the media-server bundle parse consumes
    /// (`word`-keyed entries with start/end seconds). The previous
    /// native `/v1/inference/{model}` arm sent `chunk_level: "word"`
    /// but its response proved unstable (2026-10-29: word-keyed once,
    /// then segment-only across 7 same-day requests; 2026-11-02: a
    /// monolithic single-segment response).
    async fn transcribe(
        &self,
        audio_url: &str,
        language: Option<&str>,
        model: &str,
    ) -> Result<Value, InferenceError> {
        // Shared helper: HTTP(S) download OR direct local-file read —
        // recordings and fetched media reach the STT path as local paths
        // (the OpenRouter STT path already serves them via the same helper;
        // a raw client.get here silently broke local-path transcription on
        // this provider).
        let audio_bytes = download_audio_bytes(&self.client, audio_url).await?;

        let format = detect_audio_format(audio_url);
        let filename = format!("audio.{format}");
        let mime = match format.as_str() {
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            _ => "application/octet-stream",
        };

        let url = self.openai_transcriptions_url()?;

        // Build the multipart form: audio file + the verbose_json
        // word/segment granularities the word-indexed transcript layer
        // requires, plus the optional language.
        let mut form = reqwest::multipart::Form::new().part(
            "file",
            reqwest::multipart::Part::bytes(audio_bytes.to_vec())
                .file_name(filename)
                .mime_str(mime)
                .map_err(|e| {
                    InferenceError::Connection(format!("multipart mime set failed: {e}"))
                })?,
        );
        form = form
            .text("model", model.to_string())
            .text("response_format", "verbose_json".to_string())
            .text("timestamp_granularities[]", "word".to_string())
            .text("timestamp_granularities[]", "segment".to_string())
            .text("chunk_length_s", "30".to_string());
        if let Some(lang) = language {
            form = form.text("language", lang.to_string());
        }

        let resp = self
            .client
            .post(url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .multipart(form)
            .send()
            .await
            .map_err(|e| InferenceError::Connection(format!("DeepInfra STT failed: {e}")))?;

        let status = resp.status();
        let text =
            read_response_text_bounded(resp, "DeepInfra STT", MAX_MEDIA_PROVIDER_RESPONSE_BYTES)
                .await
                .map_err(|error| InferenceError::Connection(error.to_string()))?;
        if !status.is_success() {
            return Err(provider_http_error("DeepInfra STT", status, &text));
        }
        serde_json::from_str(&text)
            .map_err(|e| InferenceError::Json(format!("DeepInfra STT parse: {e}")))
    }
}

impl MediaProvider for DeepInfraMediaProvider {
    fn id(&self) -> &'static str {
        "deepinfra"
    }

    fn supports(&self, op: MediaOp) -> bool {
        matches!(op, MediaOp::Transcribe)
    }

    fn execute<'a>(
        &'a self,
        op: MediaOp,
        params: &'a MediaGenerateParams,
    ) -> Pin<Box<dyn Future<Output = Result<Value, InferenceError>> + Send + 'a>> {
        Box::pin(async move {
            match op {
                MediaOp::Transcribe => {
                    let audio_url = params.audio_url.clone().unwrap_or_default();
                    let model = resolved_model(params)?;
                    self.transcribe(&audio_url, params.language.as_deref(), model)
                        .await
                }
                // Not claimed by `supports` — the registry never routes
                // chat_audio here. The named error is defense-in-depth for
                // direct calls: audio-input chat is served by OpenRouter's
                // `input_audio` content-part format. The role model is the
                // settings-layer default (card 9fc54490) — the name lives in
                // `model_constants`, not in this message.
                MediaOp::ChatAudio => Err(InferenceError::Connection(format!(
                    "deepinfra does not support chat_audio — route via the configured \
                     sound-annotation model (env HKASK_MEDIA_SOUND_ANNOTATION_MODEL, \
                     default {}) or another OpenRouter audio-chat model",
                    crate::model_constants::DEFAULT_MEDIA_SOUND_ANNOTATION_MODEL
                ))),
                // Same discipline for structured outputs: served by
                // OpenRouter's response_format passthrough.
                MediaOp::ChatJson => Err(InferenceError::Connection(
                    "deepinfra does not support chat_json — route via an \
                     OpenRouter structured-outputs model (e.g. OpenRouter/openai/gpt-4o-mini)"
                        .into(),
                )),
            }
        })
    }
}

// ── OpenRouter ────────────────────────────────────────────────────────────

/// OpenRouter research-media backend.
///
/// Serves:
/// - **STT**: `/v1/audio/transcriptions` (base64 JSON input, returns JSON)
/// - **Audio-input chat (`chat_audio`) & strict structured chat (`chat_json`)**: `/v1/chat/completions`
///
/// Auth: `Authorization: Bearer {OPENROUTER_API_KEY}`.
pub struct OpenRouterMediaProvider {
    base_url: String,
    api_key: String,
    client: Arc<reqwest::Client>,
}

impl OpenRouterMediaProvider {
    /// Construct from inference config. Returns `Err` if the API key is empty.
    pub fn new(
        config: &InferenceConfig,
        client: Arc<reqwest::Client>,
    ) -> Result<Self, InferenceError> {
        if config.openrouter_api_key.is_empty() {
            return Err(InferenceError::NotConfigured(
                "OpenRouter API key not configured (set OPENROUTER_API_KEY)".into(),
            ));
        }
        Ok(Self {
            base_url: config.openrouter_base_url.clone(),
            api_key: config.openrouter_api_key.clone(),
            client,
        })
    }

    /// POST the given JSON body to the given URL with the provider
    /// authorization header, returning the HTTP status and the raw
    /// response text. Shared by the transcribe path's verbose_json and
    /// json fallback legs, and by [`Self::post_json`].
    async fn post_raw_json(
        &self,
        label: &str,
        url: &str,
        body: &serde_json::Value,
    ) -> Result<(reqwest::StatusCode, String), InferenceError> {
        let resp = self
            .client
            .post(url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .json(body)
            .send()
            .await
            .map_err(|e| {
                InferenceError::Connection(format!("{label} failed: {}", format_error_chain(&e)))
            })?;
        let status = resp.status();
        let text = read_response_text_bounded(resp, label, MAX_MEDIA_PROVIDER_RESPONSE_BYTES)
            .await
            .map_err(|error| InferenceError::Connection(error.to_string()))?;
        Ok((status, text))
    }

    /// POST JSON to an OpenRouter endpoint, validate status and post-header
    /// HTTP 200 `{"error": ...}` envelopes, and return the parsed JSON value.
    async fn post_json(
        &self,
        label: &str,
        url: &str,
        body: &serde_json::Value,
    ) -> Result<Value, InferenceError> {
        let (status, text) = self.post_raw_json(label, url, body).await?;
        if !status.is_success() {
            return Err(provider_http_error(label, status, &text));
        }
        Self::parse_checked_openrouter_json(label, &text)
    }

    fn parse_checked_openrouter_json(label: &str, text: &str) -> Result<Value, InferenceError> {
        let json: Value = serde_json::from_str(text)
            .map_err(|e| InferenceError::Json(format!("{label} parse: {e}")))?;
        if let Some((err_code, err_msg)) = extract_provider_error_from_value(&json, 502) {
            let status =
                reqwest::StatusCode::from_u16(err_code).unwrap_or(reqwest::StatusCode::BAD_GATEWAY);
            return Err(provider_http_error(label, status, &err_msg));
        }
        Ok(json)
    }

    /// Transcribe audio via OpenRouter's dedicated STT endpoint.
    ///
    /// Uses `/v1/audio/transcriptions`. OpenRouter requires base64-encoded
    /// audio (not URLs), so we download the audio from the URL first, then
    /// base64-encode it. Supports `verbose_json` with word-level timestamps.
    async fn transcribe(
        &self,
        audio_url: &str,
        language: Option<&str>,
        model: &str,
    ) -> Result<Value, InferenceError> {
        // OpenRouter STT requires base64-encoded audio data (no URL support).
        // Download the audio file and encode it.
        let audio_bytes = download_audio_bytes(&self.client, audio_url).await?;

        let format = detect_audio_format(audio_url);
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&audio_bytes);

        let url = format!("{}/v1/audio/transcriptions", self.base_url);
        let mut body = serde_json::json!({
            "model": model,
            "input_audio": {
                "data": b64,
                "format": format,
            },
            "response_format": "verbose_json",
            "timestamp_granularities": ["word", "segment"],
        });
        if let Some(lang) = language {
            body["language"] = Value::String(lang.to_string());
        }

        let (status, text) = self.post_raw_json("OpenRouter STT", &url, &body).await?;
        if status.is_success() {
            return Self::parse_checked_openrouter_json("OpenRouter STT", &text);
        }
        // Text-only ASR models on OpenRouter reject verbose_json with a
        // 400 naming it (observed live 2026-11-02, Qwen3-ASR-Flash:
        // "The selected model does not support response_format
        // 'verbose_json'. Use 'json' instead") — retry once with plain
        // json. The response then carries text and segments but no word
        // timings: a surfaced degradation (the bundle's words stay
        // empty and `has_word_timings` reads false), never a silent
        // failure.
        if status.as_u16() == 400 && text.contains("verbose_json") {
            tracing::warn!(
                target: "reg.inference",
                model,
                "OpenRouter STT model rejected verbose_json — retrying with response_format json (text-only, no word timings)"
            );
            body["response_format"] = Value::String("json".to_string());
            if let Some(object) = body.as_object_mut() {
                object.remove("timestamp_granularities");
            }
            let (status, text) = self.post_raw_json("OpenRouter STT", &url, &body).await?;
            if !status.is_success() {
                return Err(provider_http_error(
                    "OpenRouter STT (json fallback)",
                    status,
                    &text,
                ));
            }
            return Self::parse_checked_openrouter_json("OpenRouter STT", &text);
        }
        Err(provider_http_error("OpenRouter STT", status, &text))
    }

    /// Chat with an LLM over audio input — the OpenAI audio-chat format
    /// (`input_audio` content parts on `/v1/chat/completions`). The model
    /// hears the audio and answers the prompt; the Educt speaker pass's
    /// primary source (scaffold decisions 3/7). Returns `{"text", "model"}`
    /// so callers parse the model's answer through the same JSON-extraction
    /// path as text inference.
    async fn chat_audio(
        &self,
        prompt: &str,
        audio_url: &str,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let audio_bytes = download_audio_bytes(&self.client, audio_url).await?;
        let format = detect_audio_format(audio_url);
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&audio_bytes);
        let body = chat_audio_request_body(model, prompt, &b64, &format);

        let url = format!("{}/v1/chat/completions", self.base_url);
        let json = self.post_json("OpenRouter audio chat", &url, &body).await?;
        let content = extract_chat_content(&json).ok_or_else(|| {
            InferenceError::Connection(
                "OpenRouter: no message content in audio chat response".into(),
            )
        })?;
        Ok(serde_json::json!({ "text": content, "model": model }))
    }

    /// Chat under a strict JSON Schema — OpenRouter structured outputs
    /// (`response_format: json_schema`, the OpenAI-compatible format).
    /// The provider enforces the schema; the caller's validation gate
    /// stays regardless (enforcement reduces failures, it does not replace
    /// validation — the design doc's non-negotiable).
    async fn chat_json(
        &self,
        prompt: &str,
        schema: &str,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let body = chat_json_request_body(model, prompt, schema)?;

        let url = format!("{}/v1/chat/completions", self.base_url);
        let json = self
            .post_json("OpenRouter structured chat", &url, &body)
            .await?;
        let content = extract_chat_content(&json).ok_or_else(|| {
            InferenceError::Connection(
                "OpenRouter: no message content in structured chat response".into(),
            )
        })?;
        Ok(serde_json::json!({ "text": content, "model": model }))
    }
}

impl MediaProvider for OpenRouterMediaProvider {
    fn id(&self) -> &'static str {
        "openrouter"
    }

    fn supports(&self, op: MediaOp) -> bool {
        matches!(
            op,
            MediaOp::Transcribe | MediaOp::ChatAudio | MediaOp::ChatJson
        )
    }

    fn execute<'a>(
        &'a self,
        op: MediaOp,
        params: &'a MediaGenerateParams,
    ) -> Pin<Box<dyn Future<Output = Result<Value, InferenceError>> + Send + 'a>> {
        Box::pin(async move {
            match op {
                MediaOp::Transcribe => {
                    let audio_url = params.audio_url.clone().unwrap_or_default();
                    let model = resolved_model(params)?;
                    self.transcribe(&audio_url, params.language.as_deref(), model)
                        .await
                }
                MediaOp::ChatAudio => {
                    let prompt = params.prompt.clone().unwrap_or_default();
                    let audio_url = params.audio_url.clone().unwrap_or_default();
                    let model = resolved_model(params)?;
                    self.chat_audio(&prompt, &audio_url, model).await
                }
                MediaOp::ChatJson => {
                    let prompt = params.prompt.clone().unwrap_or_default();
                    let schema = params.schema.clone().unwrap_or_default();
                    let model = resolved_model(params)?;
                    self.chat_json(&prompt, &schema, model).await
                }
            }
        })
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────

/// Maximum audio download size (200 MiB) to bound memory consumption (SEC-03).
const MAX_AUDIO_DOWNLOAD_BYTES: usize = 200 * 1024 * 1024;

struct AudioValidatingDnsResolver;

impl reqwest::dns::Resolve for AudioValidatingDnsResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let resolved: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?
                .collect();
            if resolved.is_empty() {
                return Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("DNS returned no addresses for {host}"),
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            for addr in &resolved {
                if !hkask_types::net_guard::is_public_ip(addr.ip()) {
                    return Err(Box::new(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!(
                            "DNS for {host} resolved to non-public address {}",
                            addr.ip()
                        ),
                    ))
                        as Box<dyn std::error::Error + Send + Sync>);
                }
            }
            let addrs: reqwest::dns::Addrs = Box::new(resolved.into_iter());
            Ok(addrs)
        })
    }
}

/// Download audio bytes from an HTTP(S) URL using an SSRF-hardened,
/// no-redirect, connect-time-DNS-validated, byte-capped client (SEC-03), or
/// read a local file path directly — recordings from
/// `audio_capture`/`record_and_transcribe` are local paths, not URLs.
async fn download_audio_bytes(
    _client: &reqwest::Client,
    url: &str,
) -> Result<Vec<u8>, InferenceError> {
    let trimmed = url.trim();
    let is_http = trimmed
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || trimmed
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"));
    if is_http {
        let parsed = reqwest::Url::parse(trimmed)
            .map_err(|_| InferenceError::Connection("invalid audio download URL".to_string()))?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(InferenceError::Connection(
                "audio download URL must not contain embedded credentials".to_string(),
            ));
        }
        // The connect-time DNS resolver only sees hostnames. Literal IPs
        // (and local/internal names) must be rejected here, before reqwest
        // connects to them directly; production callers pre-validate, but
        // this helper must be safe on its own.
        if let Some(host) = parsed.host()
            && !hkask_types::net_guard::is_public_host(host.clone())
        {
            return Err(InferenceError::Connection(format!(
                "audio download URL host is not public: {host}"
            )));
        }
        let safe_client = reqwest::Client::builder()
            .no_proxy()
            .redirect_policy(reqwest::redirect::Policy::none())
            .dns_resolver(std::sync::Arc::new(AudioValidatingDnsResolver))
            .connect_timeout(std::time::Duration::from_secs(
                crate::PROVIDER_CONNECT_TIMEOUT_SECS,
            ))
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .map_err(|e| InferenceError::Connection(format!("audio client build failed: {e}")))?;
        let mut resp = safe_client
            .get(parsed)
            .send()
            .await
            .map_err(|e| InferenceError::Connection(format!("audio download failed: {e}")))?;
        let status = resp.status();
        if status.is_redirection() {
            return Err(InferenceError::Connection(format!(
                "audio download refused HTTP {status} redirect"
            )));
        }
        if !status.is_success() {
            return Err(InferenceError::Connection(format!(
                "audio download returned HTTP {status}"
            )));
        }
        if let Some(len) = resp.content_length()
            && len > MAX_AUDIO_DOWNLOAD_BYTES as u64
        {
            return Err(InferenceError::Connection(format!(
                "audio download Content-Length {len} exceeds {MAX_AUDIO_DOWNLOAD_BYTES}-byte limit"
            )));
        }
        let mut out = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| InferenceError::Connection(format!("audio read failed: {e}")))?
        {
            if out.len().saturating_add(chunk.len()) > MAX_AUDIO_DOWNLOAD_BYTES {
                return Err(InferenceError::Connection(format!(
                    "audio download exceeded {MAX_AUDIO_DOWNLOAD_BYTES}-byte limit"
                )));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    } else {
        let path = trimmed
            .strip_prefix("file://")
            .unwrap_or(trimmed)
            .to_string();
        tokio::task::spawn_blocking(move || -> Result<Vec<u8>, InferenceError> {
            use std::io::Read as _;
            let file = std::fs::File::open(&path).map_err(|e| {
                InferenceError::Connection(format!("audio file read failed ({path}): {e}"))
            })?;
            let meta = file.metadata().map_err(|e| {
                InferenceError::Connection(format!("audio file metadata failed ({path}): {e}"))
            })?;
            if !meta.is_file() {
                return Err(InferenceError::Connection(format!(
                    "audio path is not a regular file ({path})"
                )));
            }
            if meta.len() > MAX_AUDIO_DOWNLOAD_BYTES as u64 {
                return Err(InferenceError::Connection(format!(
                    "audio file size {} exceeds {MAX_AUDIO_DOWNLOAD_BYTES}-byte limit ({path})",
                    meta.len()
                )));
            }
            let mut out = Vec::with_capacity(meta.len() as usize);
            file.take((MAX_AUDIO_DOWNLOAD_BYTES as u64).saturating_add(1))
                .read_to_end(&mut out)
                .map_err(|e| {
                    InferenceError::Connection(format!("audio file read failed ({path}): {e}"))
                })?;
            if out.len() > MAX_AUDIO_DOWNLOAD_BYTES {
                return Err(InferenceError::Connection(format!(
                    "audio file exceeded {MAX_AUDIO_DOWNLOAD_BYTES}-byte limit ({path})"
                )));
            }
            Ok(out)
        })
        .await
        .map_err(|e| InferenceError::Connection(format!("audio file reader task failed: {e}")))?
    }
}

/// Build the OpenAI audio-chat request body: one user message with a text
/// part (the prompt) and an `input_audio` part (the audio, base64) — the
/// same content-part format the STT endpoint uses, on `/v1/chat/completions`.
fn chat_audio_request_body(model: &str, prompt: &str, audio_b64: &str, format: &str) -> Value {
    serde_json::json!({
        "model": model,
        "messages": [
            {"role": "user", "content": [
                {"type": "text", "text": prompt},
                {"type": "input_audio", "input_audio": {"data": audio_b64, "format": format}},
            ]},
        ],
    })
}

/// Build the structured-outputs request body: `response_format: json_schema`
/// with `strict: true` (the OpenAI-compatible format OpenRouter proxies).
/// The schema arrives as a JSON string (our own serialization) — a parse
/// failure is a named error, never a silently-null schema.
fn chat_json_request_body(
    model: &str,
    prompt: &str,
    schema: &str,
) -> Result<Value, InferenceError> {
    let schema_value: Value = serde_json::from_str(schema).map_err(|e| {
        InferenceError::Connection(format!("chat_json schema is not valid JSON: {e}"))
    })?;
    Ok(serde_json::json!({
        "model": model,
        "messages": [
            {"role": "user", "content": prompt},
        ],
        "response_format": {
            "type": "json_schema",
            "json_schema": {
                "name": "educt_pass_output",
                "strict": true,
                "schema": schema_value,
            },
        },
    }))
}

/// Extract the assistant's text from a chat-completions response.
fn extract_chat_content(response: &Value) -> Option<String> {
    response
        .get("choices")?
        .as_array()?
        .first()?
        .get("message")?
        .get("content")?
        .as_str()
        .map(str::to_string)
}

/// Adapters accept only the already resolved provider-local model. They must
/// never rediscover a default after the registry selected a provider.
fn resolved_model(params: &MediaGenerateParams) -> Result<&str, InferenceError> {
    let model = params.model.as_deref().ok_or_else(|| InferenceError::Model(
        "media adapter requires a resolved provider-local model; call MediaRouter for configuration resolution".into(),
    ))?;
    validate_provider_local_model(model)?;
    Ok(model)
}

/// Detect audio format from a URL's file extension.
///
/// Returns the format string expected by the STT APIs (`mp3`, `wav`, etc.).
/// Defaults to `mp3` when the extension is unrecognized.
fn detect_audio_format(url: &str) -> String {
    let lower = url.to_lowercase();
    if lower.ends_with(".wav") {
        "wav".to_string()
    } else if lower.ends_with(".mp3") {
        "mp3".to_string()
    } else if lower.ends_with(".flac") {
        "flac".to_string()
    } else if lower.ends_with(".m4a") {
        "m4a".to_string()
    } else if lower.ends_with(".ogg") {
        "ogg".to_string()
    } else if lower.ends_with(".webm") {
        "webm".to_string()
    } else if lower.ends_with(".aac") {
        "aac".to_string()
    } else {
        "mp3".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins the 401/403 → Auth classification: a rejected credential is an
    /// authorization failure (the key is present but the provider refused
    /// it — the 2026-08-31 DeepInfra split-brain 401), which downstream MCP
    /// servers surface as `permission_denied`. Other statuses stay
    /// connection errors.
    #[test]
    fn provider_http_error_classifies_auth_statuses() {
        assert!(matches!(
            provider_http_error(
                "DeepInfra",
                reqwest::StatusCode::UNAUTHORIZED,
                "{\"detail\":\"User is not authorized\"}"
            ),
            InferenceError::Auth(_)
        ));
        assert!(matches!(
            provider_http_error(
                "OpenRouter image gen",
                reqwest::StatusCode::FORBIDDEN,
                "forbidden"
            ),
            InferenceError::Auth(_)
        ));
        // Other 4xx stay connection errors; 429 is transient overload so the
        // media retry policy treats it as retryable backpressure.
        assert!(matches!(
            provider_http_error("DeepInfra", reqwest::StatusCode::BAD_REQUEST, "bad model"),
            InferenceError::Connection(_)
        ));
        assert!(matches!(
            provider_http_error(
                "OpenRouter video poll",
                reqwest::StatusCode::TOO_MANY_REQUESTS,
                "rate limited"
            ),
            InferenceError::Overloaded(_)
        ));
    }

    #[tokio::test]
    async fn provider_response_reader_rejects_an_oversized_body() {
        let response: reqwest::Response = http::Response::builder()
            .status(200)
            .body(vec![b'x'; 4_096])
            .expect("response fixture")
            .into();
        let error = read_response_text_bounded(response, "fixture", 2_048)
            .await
            .expect_err("body over the cap must fail");
        assert!(
            error.to_string().contains("2048-byte limit"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn detect_audio_format_from_extension() {
        assert_eq!(detect_audio_format("https://example.com/audio.wav"), "wav");
        assert_eq!(detect_audio_format("https://example.com/audio.mp3"), "mp3");
        assert_eq!(
            detect_audio_format("https://example.com/audio.flac"),
            "flac"
        );
        assert_eq!(detect_audio_format("https://example.com/audio.m4a"), "m4a");
        assert_eq!(detect_audio_format("https://example.com/audio.ogg"), "ogg");
        assert_eq!(
            detect_audio_format("https://example.com/audio.webm"),
            "webm"
        );
        assert_eq!(detect_audio_format("https://example.com/audio.aac"), "aac");
    }

    #[test]
    fn detect_audio_format_defaults_to_mp3() {
        assert_eq!(detect_audio_format("https://example.com/audio"), "mp3");
    }

    #[test]
    fn chat_audio_request_body_uses_input_audio_parts() {
        let body = chat_audio_request_body("test-model", "who spoke?", "QUJD", "wav");
        assert_eq!(body["model"], serde_json::json!("test-model"));
        let content = body["messages"][0]["content"]
            .as_array()
            .expect("content is an array of parts");
        assert_eq!(content[0]["type"], serde_json::json!("text"));
        assert_eq!(content[0]["text"], serde_json::json!("who spoke?"));
        assert_eq!(content[1]["type"], serde_json::json!("input_audio"));
        assert_eq!(content[1]["input_audio"]["data"], serde_json::json!("QUJD"));
        assert_eq!(
            content[1]["input_audio"]["format"],
            serde_json::json!("wav")
        );
    }

    #[test]
    fn chat_json_request_body_enforces_the_schema() {
        let body = chat_json_request_body(
            "test-model",
            "select the passages",
            r#"{"type": "object", "properties": {}}"#,
        )
        .expect("valid schema builds");
        assert_eq!(body["model"], serde_json::json!("test-model"));
        assert_eq!(
            body["messages"][0]["content"],
            serde_json::json!("select the passages")
        );
        assert_eq!(
            body["response_format"]["type"],
            serde_json::json!("json_schema")
        );
        assert_eq!(
            body["response_format"]["json_schema"]["strict"],
            serde_json::json!(true)
        );
        assert_eq!(
            body["response_format"]["json_schema"]["schema"]["type"],
            serde_json::json!("object")
        );
    }

    #[test]
    fn chat_json_request_body_rejects_non_json_schema() {
        let error = chat_json_request_body("m", "p", "not json").expect_err("named error");
        assert!(error.to_string().contains("not valid JSON"));
    }

    #[test]
    fn extract_chat_content_reads_the_assistant_message() {
        let response = serde_json::json!({
            "choices": [{"message": {"role": "assistant", "content": "hello"}}]
        });
        assert_eq!(extract_chat_content(&response), Some("hello".to_string()));
        assert_eq!(extract_chat_content(&serde_json::json!({})), None);
        assert_eq!(
            extract_chat_content(&serde_json::json!({"choices": []})),
            None
        );
    }

    #[tokio::test]
    async fn download_audio_bytes_reads_local_paths() {
        let path = std::env::temp_dir().join("hkask_audio_download_test.wav");
        std::fs::write(&path, b"RIFF").expect("write temp audio");
        let bytes = download_audio_bytes(
            &reqwest::Client::new(),
            path.to_str().expect("path is utf-8"),
        )
        .await
        .expect("local path read");
        assert_eq!(bytes, b"RIFF".to_vec());
    }

    #[tokio::test]
    async fn download_audio_bytes_rejects_loopback_ssrf() {
        let err = download_audio_bytes(&reqwest::Client::new(), "http://127.0.0.1:9/audio.wav")
            .await
            .expect_err("loopback HTTP URL must be refused by SSRF-hardened audio downloader");
        assert!(
            err.to_string().contains("not public"),
            "unexpected error: {err}"
        );

        // Literal non-public destinations must be refused by the host check
        // itself, not by a downstream connection failure.
        for url in [
            "http://10.0.0.1/audio.wav",
            "http://169.254.169.254/latest/meta-data",
            "http://[::1]/audio.wav",
            "http://[::ffff:127.0.0.1]/audio.wav",
            "http://metadata.internal/audio.wav",
        ] {
            let err = download_audio_bytes(&reqwest::Client::new(), url)
                .await
                .expect_err("non-public literal destination must be refused");
            assert!(
                err.to_string().contains("not public"),
                "{url}: unexpected error: {err}"
            );
        }
    }

    #[tokio::test]
    async fn download_audio_bytes_rejects_credentials_uppercase_scheme_and_directories() {
        let client = reqwest::Client::new();
        let cred_err = download_audio_bytes(&client, "https://user:pass@example.com/audio.wav")
            .await
            .expect_err("embedded credentials must be refused");
        assert!(
            cred_err.to_string().contains("credentials"),
            "expected credentials refusal, got: {cred_err}"
        );

        let upper_err = download_audio_bytes(&client, "HTTP://127.0.0.1:9/audio.wav")
            .await
            .expect_err("uppercase HTTP loopback must be refused by HTTP SSRF guard");
        assert!(
            upper_err.to_string().contains("not public"),
            "expected HTTP SSRF refusal (not local file read), got: {upper_err}"
        );

        let dir_err = download_audio_bytes(
            &client,
            std::env::temp_dir().to_str().expect("temp dir utf-8"),
        )
        .await
        .expect_err("directory path must be refused");
        assert!(
            dir_err.to_string().contains("not a regular file"),
            "expected regular-file refusal, got: {dir_err}"
        );

        let oversized_path = std::env::temp_dir().join("hkask_audio_oversized_sparse_test.wav");
        let file = std::fs::File::create(&oversized_path).expect("create sparse file");
        file.set_len((MAX_AUDIO_DOWNLOAD_BYTES as u64) + 1)
            .expect("set sparse length");
        drop(file);
        let size_err = download_audio_bytes(
            &client,
            oversized_path.to_str().expect("oversized path utf-8"),
        )
        .await
        .expect_err("oversized local audio file must be refused");
        let _ = std::fs::remove_file(&oversized_path);
        assert!(
            size_err.to_string().contains("exceeds"),
            "expected size-cap refusal, got: {size_err}"
        );
    }
}
