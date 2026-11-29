//! Media provider implementations for OpenRouter and DeepInfra.
//!
//! Both providers implement [`MediaProvider`] and are registered in
//! [`crate::media_router::MediaRouter::new`]. Providers are constructed
//! lazily — only when their API key is present.
//!
//! ## DeepInfra
//!
//! DeepInfra serves media generation via two API surfaces:
//! - **OpenAI-compatible** (`/v1/openai/...`): image generation, image edits
//! - **Native** (`/v1/inference/{model}`): TTS (Kokoro), STT (Whisper),
//!   text-to-video (Wan), background removal (Bria RMBG), upscale
//!
//! The native API returns raw bytes for TTS (audio), inline `data:` URIs for
//! video, and JSON for STT. Multipart form upload is used for STT audio input.
//!
//! ## OpenRouter
//!
//! OpenRouter provides dedicated endpoints for media generation:
//! - **Image generation**: `/v1/images` (base64 image responses)
//! - **Audio/structured chat**: `/v1/chat/completions`
//! - **TTS and image-to-image**: not supported by this adapter
//! - **STT**: `/v1/audio/transcriptions` (base64 JSON input, returns JSON)
//! - **Video generation**: `/v1/videos` (async submit+poll, returns video URL)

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
use std::time::Duration;

/// Classify a non-success HTTP response from a media provider. A 401/403
/// means the credential is present but rejected (invalid, expired, or
/// unauthorized for the resource) — an authorization failure (`Auth`),
/// which downstream MCP servers surface as `permission_denied` so the
/// operator sees "fix your key" instead of "retry later". Every other
/// status stays a connection error. `prefix` names the provider +
/// endpoint in the message (e.g. "DeepInfra STT").
fn provider_http_error(prefix: &str, status: reqwest::StatusCode, body: &str) -> InferenceError {
    let message = format!("{prefix} {status}: {}", sanitize_error_body(body));
    if status.as_u16() == 401 || status.as_u16() == 403 {
        InferenceError::Auth(message)
    } else {
        InferenceError::Connection(message)
    }
}

/// The `execute` arm body for a media op whose provider method signature is
/// shared across providers — the bodies are identical because the
/// signatures are the contract. Each provider's match keeps its own op
/// patterns, arm order, and unsupported-op fallback (the dispatch table
/// stays explicit per provider); this macro single-sources only the body.
/// `$provider` is the expanding provider (`self` — macro hygiene requires
/// passing it); `$params` is the `execute` binding.
macro_rules! shared_media_dispatch {
    (GenerateImage, $provider:expr, $params:ident) => {{
        let prompt = $params.prompt.clone().unwrap_or_default();
        let model = resolved_model($params)?;
        ($provider)
            .generate_image(&prompt, $params.size.as_deref(), $params.count, model)
            .await
    }};
    (Transcribe, $provider:expr, $params:ident) => {{
        let audio_url = $params.audio_url.clone().unwrap_or_default();
        let model = resolved_model($params)?;
        ($provider)
            .transcribe(&audio_url, $params.language.as_deref(), model)
            .await
    }};
    (GenerateVideo, $provider:expr, $params:ident) => {{
        let prompt = $params.prompt.clone().unwrap_or_default();
        let model = resolved_model($params)?;
        ($provider)
            .generate_video(&prompt, $params.duration, model)
            .await
    }};
    (ImageToVideo, $provider:expr, $params:ident) => {{
        let image_url = $params.image_url.clone().unwrap_or_default();
        let model = resolved_model($params)?;
        ($provider)
            .image_to_video(
                &image_url,
                $params.prompt.as_deref(),
                $params.duration,
                model,
            )
            .await
    }};
}

// ── DeepInfra ─────────────────────────────────────────────────────────────

/// DeepInfra media generation backend.
///
/// Handles image generation (FLUX via OpenAI-compatible API), TTS (Kokoro via
/// native inference API), STT (Whisper via native inference API with multipart
/// upload), text-to-video (Wan via native inference API), background removal
/// (Bria RMBG), and image upscaling. Requires `DEEPINFRA_API_KEY`.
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

    /// Append identifiers as path segments, never parse model text as a URL.
    /// Keep the configured host/base path; validation also protects direct calls.
    fn inference_url(&self, model: &str) -> Result<reqwest::Url, InferenceError> {
        validate_provider_local_model(model)?;
        let invalid_base = || {
            InferenceError::NotConfigured(
                "DEEPINFRA_BASE_URL must be an absolute hierarchical URL".into(),
            )
        };
        let mut url = reqwest::Url::parse(&self.base_url).map_err(|_| invalid_base())?;
        url.path_segments_mut()
            .map_err(|_| invalid_base())?
            .pop_if_empty()
            .extend(["v1", "inference"])
            .extend(model.split('/'));
        Ok(url)
    }

    /// POST JSON to a DeepInfra endpoint and return the JSON response.
    async fn post_json(&self, url: &str, body: Value) -> Result<Value, InferenceError> {
        let resp = self
            .client
            .post(url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .json(&body)
            .send()
            .await
            .map_err(|e| InferenceError::Connection(format!("DeepInfra request failed: {e}")))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| InferenceError::Connection(format!("response body read failed: {e}")))?;
        if !status.is_success() {
            return Err(provider_http_error("DeepInfra", status, &text));
        }
        serde_json::from_str(&text)
            .map_err(|e| InferenceError::Json(format!("DeepInfra JSON parse: {e}")))
    }

    /// POST JSON to a DeepInfra native inference endpoint (`/v1/inference/{model}`)
    /// and return the raw response bytes (for TTS which returns audio, not JSON).
    async fn post_inference_raw(
        &self,
        model: &str,
        body: Value,
    ) -> Result<bytes::Bytes, InferenceError> {
        let url = self.inference_url(model)?;
        let resp = self
            .client
            .post(url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .json(&body)
            .send()
            .await
            .map_err(|e| InferenceError::Connection(format!("DeepInfra inference failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(provider_http_error("DeepInfra inference", status, &text));
        }
        resp.bytes().await.map_err(|e| {
            InferenceError::Connection(format!("DeepInfra inference read failed: {e}"))
        })
    }

    /// Generate an image via DeepInfra's OpenAI-compatible images endpoint.
    /// Uses the selected model. Returns `b64_json` image data.
    async fn generate_image(
        &self,
        prompt: &str,
        size: Option<&str>,
        count: Option<u32>,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let url = format!("{}/v1/openai/images/generations", self.base_url);
        let mut body = serde_json::json!({
            "model": model,
            "prompt": prompt,
            "n": count.unwrap_or(1),
            "response_format": "b64_json",
        });
        if let Some(sz) = size {
            body["size"] = Value::String(sz.to_string());
        }
        self.post_json(&url, body).await
    }

    /// Transform an image via DeepInfra's native inference API.
    /// Passes the image URL and prompt to the model's edit endpoint.
    /// When `mask` is provided, it's included in the request body for
    /// region-selective editing (inpainting).
    async fn image_to_image(
        &self,
        image_url: &str,
        prompt: &str,
        strength: Option<f32>,
        model: &str,
        mask: Option<&str>,
    ) -> Result<Value, InferenceError> {
        let mut body = serde_json::json!({
            "prompt": prompt,
            "image_url": image_url,
        });
        if let Some(s) = strength {
            body["strength"] = serde_json::json!(s);
        }
        if let Some(m) = mask {
            body["mask_url"] = serde_json::json!(m);
        }
        let url = self.inference_url(model)?;
        self.post_json(url.as_str(), body).await
    }

    /// Remove background via DeepInfra native inference endpoint (Bria RMBG 2.0).
    async fn remove_background(&self, image_url: &str) -> Result<Value, InferenceError> {
        let body = serde_json::json!({"image_url": image_url});
        let url = self.inference_url("Bria/remove_background")?;
        self.post_json(url.as_str(), body).await
    }

    /// Upscale an image via DeepInfra native inference endpoint.
    async fn upscale(&self, image_url: &str, scale: Option<u32>) -> Result<Value, InferenceError> {
        let mut body = serde_json::json!({"image_url": image_url});
        if let Some(s) = scale {
            body["outscale"] = serde_json::json!(s);
        }
        let url = self.inference_url("latentconsistency/upscale")?;
        self.post_json(url.as_str(), body).await
    }

    /// Generate speech via DeepInfra native inference API (Kokoro).
    ///
    /// The native `/v1/inference/{model}` endpoint returns raw audio bytes
    /// (WAV format). We base64-encode them into a data URI for portability.
    async fn generate_speech(
        &self,
        text: &str,
        voice: &str,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let body = serde_json::json!({
            "text": text,
            "voice": voice,
        });
        let audio_bytes = self.post_inference_raw(model, body).await?;

        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&audio_bytes);
        Ok(serde_json::json!({
            "audio": format!("data:audio/wav;base64,{b64}"),
            "format": "wav",
            "model": model,
            "voice_id": voice,
        }))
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
        let text = resp
            .text()
            .await
            .map_err(|e| InferenceError::Connection(format!("response body read failed: {e}")))?;
        if !status.is_success() {
            return Err(provider_http_error("DeepInfra STT", status, &text));
        }
        serde_json::from_str(&text)
            .map_err(|e| InferenceError::Json(format!("DeepInfra STT parse: {e}")))
    }

    /// Generate a video via DeepInfra native inference API (Wan).
    ///
    /// The native `/v1/inference/{model}` endpoint returns a JSON response
    /// with `video_url` as an inline `data:video/mp4;base64,...` URI.
    async fn generate_video(
        &self,
        prompt: &str,
        duration: Option<f32>,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let mut body = serde_json::json!({
            "prompt": prompt,
        });
        if let Some(dur) = duration {
            body["duration"] = serde_json::json!(dur);
        }
        let url = self.inference_url(model)?;
        self.post_json(url.as_str(), body).await
    }

    /// Animate a still image into a video via DeepInfra native inference API.
    async fn image_to_video(
        &self,
        image_url: &str,
        prompt: Option<&str>,
        duration: Option<f32>,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let mut body = serde_json::json!({
            "image_url": image_url,
        });
        if let Some(p) = prompt {
            body["prompt"] = Value::String(p.to_string());
        }
        if let Some(dur) = duration {
            body["duration"] = serde_json::json!(dur);
        }
        let url = self.inference_url(model)?;
        self.post_json(url.as_str(), body).await
    }
}

impl MediaProvider for DeepInfraMediaProvider {
    fn id(&self) -> &'static str {
        "deepinfra"
    }

    fn supports(&self, op: MediaOp) -> bool {
        matches!(
            op,
            MediaOp::GenerateImage
                | MediaOp::ImageToImage
                | MediaOp::RemoveBackground
                | MediaOp::Upscale
                | MediaOp::GenerateSpeech
                | MediaOp::Transcribe
                | MediaOp::GenerateVideo
                | MediaOp::ImageToVideo
        )
    }

    fn execute<'a>(
        &'a self,
        op: MediaOp,
        params: &'a MediaGenerateParams,
    ) -> Pin<Box<dyn Future<Output = Result<Value, InferenceError>> + Send + 'a>> {
        Box::pin(async move {
            match op {
                MediaOp::GenerateImage => shared_media_dispatch!(GenerateImage, self, params),
                MediaOp::ImageToImage => {
                    let image_url = params.image_url.clone().unwrap_or_default();
                    let prompt = params.prompt.clone().unwrap_or_default();
                    let model = resolved_model(params)?;
                    self.image_to_image(
                        &image_url,
                        &prompt,
                        params.strength,
                        model,
                        params.mask.as_deref(),
                    )
                    .await
                }
                MediaOp::RemoveBackground => {
                    let image_url = params.image_url.clone().unwrap_or_default();
                    self.remove_background(&image_url).await
                }
                MediaOp::Upscale => {
                    let image_url = params.image_url.clone().unwrap_or_default();
                    self.upscale(&image_url, params.scale).await
                }
                MediaOp::GenerateSpeech => {
                    let text = params.text.clone().unwrap_or_default();
                    let voice = params.voice.clone().unwrap_or_else(|| "Rachel".to_string());
                    let model = resolved_model(params)?;
                    self.generate_speech(&text, &voice, model).await
                }
                MediaOp::Transcribe => shared_media_dispatch!(Transcribe, self, params),
                MediaOp::GenerateVideo => shared_media_dispatch!(GenerateVideo, self, params),
                MediaOp::ImageToVideo => shared_media_dispatch!(ImageToVideo, self, params),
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

/// Poll interval for OpenRouter async video generation tasks.
const OPENROUTER_VIDEO_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// Max poll iterations for OpenRouter video generation (5s × 600 = 50 min).
const OPENROUTER_VIDEO_MAX_POLLS: u32 = 600;

/// OpenRouter media generation backend.
///
/// OpenRouter provides dedicated endpoints for media generation:
/// - **Image generation**: `/v1/images` (dedicated Image API; returns
///   `data[].b64_json` — the same shape the DeepInfra path returns)
/// - **STT**: `/v1/audio/transcriptions` (base64 JSON input, returns JSON)
/// - **Video generation**: `/v1/videos` (async submit+poll, returns video URL)
///
/// TTS is deliberately NOT supported here: OpenRouter's audio-output
/// catalog contains no open-weight speech models (verified 2026-08-31 —
/// only closed Google Lyria and OpenAI gpt-audio models), so speech
/// synthesis stays on the DeepInfra primary (open-weight Kokoro).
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
        let text = resp.text().await.map_err(|e| {
            InferenceError::Connection(format!(
                "response body read failed: {}",
                format_error_chain(&e)
            ))
        })?;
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

    /// Generate an image via OpenRouter's dedicated Image API.
    ///
    /// `POST /v1/images` returns base64-encoded image bytes in
    /// `data[].b64_json` — the same response shape the DeepInfra path
    /// produces, so the tool layer's persistence (`data[0].b64_json`)
    /// handles both providers identically. The former chat-completions
    /// approach (prompting a chat model to emit a URL, then scraping it
    /// from the markdown content) depended on the model's goodwill and
    /// is retired with this method.
    async fn generate_image(
        &self,
        prompt: &str,
        size: Option<&str>,
        count: Option<u32>,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let url = format!("{}/v1/images", self.base_url);
        let mut body = serde_json::json!({
            "model": model,
            "prompt": prompt,
            "n": count.unwrap_or(1),
        });
        if let Some(sz) = size {
            body["size"] = Value::String(sz.to_string());
        }

        let json = self.post_json("OpenRouter image gen", &url, &body).await?;

        let has_image_data = json["data"].as_array().is_some_and(|d| !d.is_empty());
        if !has_image_data {
            return Err(InferenceError::Connection(
                "OpenRouter: no image data in response".into(),
            ));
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

    /// Submit a `/v1/videos` job and poll it to completion. Both video
    /// entry points (generate from prompt, animate an image) share the
    /// submit → job-id → poll chain; only the request body differs.
    async fn submit_and_poll_video(
        &self,
        body: Value,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let submit_url = format!("{}/v1/videos", self.base_url);
        let json = self
            .post_json("OpenRouter video submit", &submit_url, &body)
            .await?;

        let job_id = json["id"].as_str().ok_or_else(|| {
            InferenceError::Connection("OpenRouter: no video job id in response".into())
        })?;

        self.poll_video(job_id, model).await
    }

    /// Generate a video via OpenRouter's async video generation API.
    ///
    /// Uses `/v1/videos` (submit + poll). Submits the prompt, receives a job
    /// ID, then polls until the video is ready. Returns the video URL.
    async fn generate_video(
        &self,
        prompt: &str,
        duration: Option<f32>,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let mut body = serde_json::json!({
            "model": model,
            "prompt": prompt,
        });
        if let Some(dur) = duration {
            body["duration"] = serde_json::json!(dur);
        }
        self.submit_and_poll_video(body, model).await
    }

    /// Animate a still image into a video via OpenRouter's video API.
    async fn image_to_video(
        &self,
        image_url: &str,
        prompt: Option<&str>,
        duration: Option<f32>,
        model: &str,
    ) -> Result<Value, InferenceError> {
        let mut body = serde_json::json!({
            "model": model,
            "image_url": image_url,
        });
        if let Some(p) = prompt {
            body["prompt"] = Value::String(p.to_string());
        }
        if let Some(dur) = duration {
            body["duration"] = serde_json::json!(dur);
        }
        self.submit_and_poll_video(body, model).await
    }

    /// Poll a video generation job until completion.
    async fn poll_video(&self, job_id: &str, model: &str) -> Result<Value, InferenceError> {
        let poll_url = format!("{}/v1/videos/{}", self.base_url, job_id);
        for _ in 0..OPENROUTER_VIDEO_MAX_POLLS {
            let resp = self
                .client
                .get(&poll_url)
                .header("Authorization", format!("Bearer {}", self.api_key))
                .send()
                .await
                .map_err(|e| {
                    InferenceError::Connection(format!("OpenRouter video poll failed: {e}"))
                })?;

            let status = resp.status();
            if !status.is_success() {
                let text = resp.text().await.unwrap_or_default();
                return Err(provider_http_error("OpenRouter video poll", status, &text));
            }

            let json: Value = resp
                .json()
                .await
                .map_err(|e| InferenceError::Json(format!("OpenRouter video poll parse: {e}")))?;

            if let Some(state) = json["status"].as_str() {
                match state {
                    "completed" | "succeeded" => {
                        let video_url = json["url"].as_str().unwrap_or("");
                        return Ok(serde_json::json!({
                            "url": video_url,
                            "model": model,
                            "status": "completed",
                        }));
                    }
                    "failed" | "error" => {
                        let error = json["error"].as_str().unwrap_or("unknown error");
                        return Err(InferenceError::Connection(format!(
                            "OpenRouter video generation failed: {error}"
                        )));
                    }
                    _ => {} // pending, processing — keep polling
                }
            }

            tokio::time::sleep(OPENROUTER_VIDEO_POLL_INTERVAL).await;
        }

        Err(InferenceError::Connection(format!(
            "OpenRouter video generation timed out ({}s max)",
            OPENROUTER_VIDEO_MAX_POLLS as u64 * OPENROUTER_VIDEO_POLL_INTERVAL.as_secs()
        )))
    }
}

impl MediaProvider for OpenRouterMediaProvider {
    fn id(&self) -> &'static str {
        "openrouter"
    }

    fn supports(&self, op: MediaOp) -> bool {
        matches!(
            op,
            MediaOp::GenerateImage
                | MediaOp::Transcribe
                | MediaOp::GenerateVideo
                | MediaOp::ImageToVideo
                | MediaOp::ChatAudio
                | MediaOp::ChatJson
        )
    }

    fn execute<'a>(
        &'a self,
        op: MediaOp,
        params: &'a MediaGenerateParams,
    ) -> Pin<Box<dyn Future<Output = Result<Value, InferenceError>> + Send + 'a>> {
        Box::pin(async move {
            match op {
                MediaOp::GenerateImage => shared_media_dispatch!(GenerateImage, self, params),
                MediaOp::Transcribe => shared_media_dispatch!(Transcribe, self, params),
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
                MediaOp::GenerateVideo => shared_media_dispatch!(GenerateVideo, self, params),
                MediaOp::ImageToVideo => shared_media_dispatch!(ImageToVideo, self, params),
                other => Err(InferenceError::Connection(format!(
                    "openrouter does not support media op: {}",
                    other.as_str()
                ))),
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
        let safe_client = reqwest::Client::builder()
            .no_proxy()
            .redirect_policy(reqwest::redirect::Policy::none())
            .dns_resolver(std::sync::Arc::new(AudioValidatingDnsResolver))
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
        // Transient/server errors stay connection errors.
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
            InferenceError::Connection(_)
        ));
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
            err.to_string().contains("audio download failed"),
            "unexpected error: {err}"
        );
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
            upper_err.to_string().contains("audio download failed"),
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
