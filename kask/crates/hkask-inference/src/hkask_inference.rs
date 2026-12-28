#![cfg_attr(not(test), forbid(unsafe_code))]
#![warn(clippy::let_underscore_future)]
//! hKask Inference — IPC bridge client, shared inference configuration, and child-local media routing.
//!
//! In zed-kask, MCP server child processes do not hold API keys. Inference
//! (chat, vision, embed, tool dispatch, worktree spawn, model listing) routes
//! through a Unix-socket IPC bridge back to the zed process, which resolves it
//! via zed's `LanguageModelRegistry` (with zed's configured credentials). This
//! crate provides the MCP-server side of that bridge. **Reference model:**
//! the Model Context Protocol specification (held in `zk-ref-open` as
//! `mcp-spec.html`) for the tool/inference IPC surface; the Unix-socket
//! transport and provider-prefixed naming are hKask-specific.
//!
//! - [`InferenceIpcClient`] — `InferencePort` /
//!   `WorktreeSpawnPort` implementation over the Unix socket. Construct it via
//!   [`resolve_inference_port`] /
//!   [`resolve_worktree_spawn_port`], which return an unavailable stub (with a
//!   clear, socket-named error) when `HKASK_INFERENCE_SOCKET` is not set.
//! - [`InferenceConfig`] — shared configuration (base URLs, default model).
//! - [`ProviderId`] — provider-prefix routing enum.
//! - [`model_constants`] — env-overridable default model ids and the
//!   embedding provider-route table.
//! - [`openai_compat::sanitize_error_body`] — response-body redaction shared
//!   across inference/MCP provider error paths.
//!
//! # Model Naming
//!
//! Model ids are provider-prefixed (e.g. `OpenRouter/z-ai/glm-5.2`,
//! `OpenRouter/qwen/qwen3-embedding-8b`, `RunPod/kask-ocr`). The prefix selects
//! the provider in zed's `LanguageModelRegistry`; an unprefixed name uses the
//! default model (configurable, default: `OpenRouter/z-ai/glm-5.2`). The
//! embedding default is carried by the settings chain
//! (`KaskSettings::effective_embedding_model` → `HkaskSettings::default`),
//! not a code constant in this crate.

pub(crate) mod config;
pub mod inference_ipc_client;
pub(crate) mod media_providers;
pub mod media_router;
pub mod model_constants;
pub mod openai_compat;

pub mod decisions;
pub mod passage_tagging;
pub(crate) mod provider;
pub mod rerank;

#[cfg(test)]
mod media_routing_tests;

// Re-exports — public API
pub use config::{InferenceConfig, ProviderId};
pub use inference_ipc_client::InferenceIpcClient;

/// Per-request deadline for direct provider HTTP calls (rerank, decisions,
/// media, direct embeddings). A wedged provider — one that accepts the
/// connection but never answers — must fail the call within a bound rather
/// than hang it: the keystore `KEYCHAIN_READ_TIMEOUT_SECS` discipline
/// applied to provider HTTP, at the direct-embedding port's existing 120s
/// (the slowest legitimate call class).
pub(crate) const PROVIDER_REQUEST_TIMEOUT_SECS: u64 = 120;

/// TCP/TLS connect deadline for direct provider HTTP calls so a blackholed
/// or SYN-dropped endpoint fails fast instead of burning the full 120s budget.
pub(crate) const PROVIDER_CONNECT_TIMEOUT_SECS: u64 = 10;

/// Maximum JSON control response body retained before parsing (decisions,
/// rerank, direct chat, media metadata).
pub(crate) const MAX_PROVIDER_JSON_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// Maximum embedding response body retained before parsing (large float
/// vector batches can legitimately exceed 8 MiB).
pub(crate) const MAX_EMBEDDING_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

pub(crate) use media_providers::{BoundedBodyError, read_response_text_bounded};

/// Build the shared provider-call client carrying the per-request deadline.
/// Panics on TLS-backend init failure — the same failure class
/// `reqwest::Client::new()` already panics on, surfaced at first use.
///
/// Name twin: `hkask_mcp_research::research::providers::provider_http_client`
/// shares the name and the builder shape but is a DIFFERENT contract — it
/// returns `Result` (per-request construction, 30s web-call deadline), while
/// this one feeds `OnceLock::get_or_init` statics (rerank, decisions) and the
/// media router, where a `Result` would push an unrecoverable init failure to
/// a `Result`-in-static unwrap at every call site. The two timeout constants
/// are per-call-class (this 120s direct-embedding port vs the research 30s
/// web-call bound) — do not unify them without that context. Change either
/// helper with the sibling in view (2026-11-16 kask audit, finding 5).
pub fn provider_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(
            PROVIDER_CONNECT_TIMEOUT_SECS,
        ))
        .timeout(std::time::Duration::from_secs(
            PROVIDER_REQUEST_TIMEOUT_SECS,
        ))
        .build()
        .expect("reqwest provider client: TLS backend initialization")
}

/// Apply the retry jitter policy to a scaled backoff: up to 25% positive
/// jitter so concurrent callers do not retry in lockstep. Shared across
/// embedding retries and media provider circuit breakers.
pub fn jittered_backoff(scaled: std::time::Duration) -> std::time::Duration {
    if scaled.is_zero() {
        return scaled;
    }
    let jitter_ceiling_ms = (scaled.as_millis() as u64 / 4).max(1);
    let jitter_ms = u64::from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0),
    ) % jitter_ceiling_ms;
    scaled + std::time::Duration::from_millis(jitter_ms)
}

/// Bridge-outage warn latch: a configured-but-broken bridge silently
/// degrades every per-call path to direct HTTP, and the eventual
/// direct-path error misattributes (it names the env var while the break
/// is the bridge) — warn once per outage instead of per call, re-arming
/// when the bridge answers again (dual-axis review I2; the unwired-latch
/// precedent).
static BRIDGE_OUTAGE_WARNED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

/// Try the IPC bridge per call, warning once per outage on a configured
/// socket that does not answer. `None` for an unconfigured socket stays
/// silent — unconfigured is a config state, not an outage, and the
/// callers' unconfigured errors are already honest.
async fn bridge_client_or_warn() -> Option<InferenceIpcClient> {
    match InferenceIpcClient::from_env().await {
        Some(Ok(client)) => {
            // Re-arm so a later outage warns again.
            BRIDGE_OUTAGE_WARNED.store(true, std::sync::atomic::Ordering::Release);
            Some(client)
        }
        Some(Err(error)) => {
            if BRIDGE_OUTAGE_WARNED.swap(false, std::sync::atomic::Ordering::AcqRel) {
                tracing::warn!(
                    target: "hkask.inference",
                    %error,
                    "the configured IPC bridge is not answering — calls degrade to direct \
                     HTTP; a direct-path error here names the env var, but the break is \
                     the bridge (warns once per outage, re-arms on recovery)"
                );
            }
            None
        }
        None => None,
    }
}

/// The shared "no IPC bridge" reason. Every stub method names the socket so the
/// operator can distinguish "not configured" from "configured but broken" — a
/// missing socket is never reported as an empty success (the `.rules`
/// broken-feedback-loop trap: `unwrap_or(0)`-class, where a broken bridge would
/// read as "no models" / "no results").
const IPC_BRIDGE_UNAVAILABLE: &str =
    "HKASK_INFERENCE_SOCKET not set or IPC bridge unreachable — the zed process is required";

/// The two legs of a per-call inference route.
enum Route<C> {
    Bridge(C),
    Direct,
}

/// Pure routing decision: a connected bridge wins; its absence selects the
/// direct leg. Kept pure so the policy is testable without a socket.
fn route_from<C>(client: Option<C>) -> Route<C> {
    match client {
        Some(client) => Route::Bridge(client),
        None => Route::Direct,
    }
}

/// The shared bridge-only failure: name the operation and the socket so the
/// caller can distinguish "not configured" from "configured but broken".
fn bridge_unavailable(operation: &str) -> hkask_types::InferenceError {
    hkask_types::InferenceError::Connection(format!(
        "{operation} unavailable: {IPC_BRIDGE_UNAVAILABLE}"
    ))
}

/// One IPC-bridge connection attempt, with the result logged once. The match
/// and logging live here so the three `resolve_*_port` entry points do not
/// triplicate them.
///
/// Returns `Some(client)` when the bridge connected, `None` when the socket is
/// unset or unreachable. The `None` carries no payload — every caller returns its
/// own socket-named stub — so `Option` is the exact type; a bespoke enum would be
/// speculative generality (`Unavailable` had no fields).
async fn connect_bridge(label: &str) -> Option<InferenceIpcClient> {
    match InferenceIpcClient::from_env().await {
        Some(Ok(client)) => {
            tracing::info!(
                target: "hkask.inference",
                "{label} routed through zed IPC bridge (HKASK_INFERENCE_SOCKET)"
            );
            Some(client)
        }
        Some(Err(e)) => {
            tracing::warn!(
                target: "hkask.inference",
                error = %e,
                "IPC bridge connection failed — {label} unavailable ({IPC_BRIDGE_UNAVAILABLE})"
            );
            None
        }
        None => {
            tracing::info!(
                target: "hkask.inference",
                "{label} unavailable ({IPC_BRIDGE_UNAVAILABLE})"
            );
            None
        }
    }
}

/// Resolve the inference port for an MCP server.
///
/// Returns a [`LazyInferencePort`] that tries the IPC bridge on each call
/// and falls back to [`DirectEmbeddingPort`] when the socket is unavailable.
/// This eliminates the resolve-once-at-startup problem where the corpus
/// MCP server starts before the IPC socket exists and never gets
/// restarted with it.
#[must_use]
/// Resolve the shared inference port for an MCP server's `run()` entry.
///
/// The one canonical explanation of the startup sequencing (the
/// near-verbatim copies at server call sites collapsed here,
/// 2026-11-07): the call is async and MUST be awaited before entering
/// the sync server-construction closure `run_server` takes — the closure
/// is sync, so the await cannot happen inside it. The returned
/// `LazyInferencePort` defers the bridge connection itself to each
/// inference call (it re-tries `InferenceIpcClient::from_env()` per
/// call), so resolution here is cheap and an absent bridge surfaces at
/// call time, not at startup.
pub fn resolve_inference_port() -> std::sync::Arc<dyn hkask_types::InferencePort> {
    std::sync::Arc::new(LazyInferencePort::new()) as std::sync::Arc<dyn hkask_types::InferencePort>
}

/// A lazy inference port that tries the IPC bridge on each call and
/// falls back to `DirectEmbeddingPort` when the socket is unavailable.
/// Carries NO stored model — every direct-path construction resolves the
/// provider from the model actually being called (the operator's
/// no-hidden-models spec: no stored/default model may decide the endpoint).
struct LazyInferencePort {}

/// Process-local media router backing `LazyInferencePort::media_generate`.
///
/// Media generation is child-local: the media APIs (image, video, TTS, STT)
/// are not LanguageModel calls, so they gain nothing from the IPC bridge.
/// The router reads its keys from this process's env (`DEEPINFRA_API_KEY` /
/// `OPENROUTER_API_KEY`, injected by `build_mcp_server_env` from the
/// keychain). Constructed once per process so the "no media providers
/// configured" warning fires once, not on every call.
static LOCAL_MEDIA_ROUTER: std::sync::OnceLock<crate::media_router::MediaRouter> =
    std::sync::OnceLock::new();

impl LazyInferencePort {
    fn new() -> Self {
        Self {}
    }

    /// Resolve this call's route: the IPC bridge when it answers, else the
    /// direct leg. The bridge is re-attempted per call (no resolve-once
    /// startup latch), which is the policy every method shares.
    async fn route() -> Route<InferenceIpcClient> {
        route_from(bridge_client_or_warn().await)
    }

    fn resolve_direct_embedding(
        model: &str,
    ) -> Result<DirectEmbeddingPort, hkask_types::EmbeddingGenerationError> {
        DirectEmbeddingPort::try_new(model).map_err(|error| direct_embed_error(model, error))
    }

    fn resolve_direct_generation(
        model_override: Option<&str>,
    ) -> Result<(DirectEmbeddingPort, String), hkask_types::InferenceError> {
        // Resolve the visible model before choosing its provider endpoint.
        // Both chat entry points must use the same chain after IPC is unavailable.
        let model = match model_override {
            Some(model) => model.to_string(),
            None => {
                let configured = crate::config::InferenceConfig::from_env().default_model;
                if configured.trim().is_empty() {
                    return Err(hkask_types::InferenceError::NotConfigured(
                        "no default model configured — set \
                         kask.models.default_model (injected as \
                         HKASK_DEFAULT_MODEL) or pass an explicit model; \
                         kask never falls back to a hidden code constant"
                            .to_string(),
                    ));
                }
                configured
            }
        };
        let port = DirectEmbeddingPort::try_new(&model)
            .map_err(|error| direct_inference_error(&model, error))?;
        Ok((port, model))
    }
}

impl hkask_types::InferencePort for LazyInferencePort {
    fn generate(
        &self,
        prompt: &str,
        parameters: &hkask_types::template::LLMParameters,
        tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        self.generate_with_model(prompt, parameters, None, tools)
    }

    fn generate_vision(
        &self,
        prompt: &str,
        images: &[String],
        parameters: &hkask_types::template::LLMParameters,
        model_override: Option<&str>,
    ) -> hkask_types::InferenceFuture<'_> {
        let prompt = prompt.to_string();
        let images = images.to_vec();
        let params = parameters.clone();
        let model_override = model_override.map(|s| s.to_string());
        Box::pin(async move {
            // Vision inference (face detection, object detection, scene
            // captioning, etc.) routes through zed's LanguageModelRegistry via
            // the bridge, same as every other inference method on this port.
            match Self::route().await {
                Route::Bridge(client) => {
                    client
                        .generate_vision(&prompt, &images, &params, model_override.as_deref())
                        .await
                }
                // No direct fallback — vision requires a multimodal model that
                // `DirectEmbeddingPort` cannot provide. The error names the
                // missing socket so callers can distinguish "not configured"
                // from "configured but broken."
                Route::Direct => Err(bridge_unavailable("vision inference")),
            }
        })
    }

    fn generate_with_model(
        &self,
        prompt: &str,
        parameters: &hkask_types::template::LLMParameters,
        model_override: Option<&str>,
        tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        let prompt = prompt.to_string();
        let params = parameters.clone();
        let model_override = model_override.map(|s| s.to_string());
        let tools = tools.map(|t| t.to_vec());
        Box::pin(async move {
            match Self::route().await {
                Route::Bridge(client) => {
                    client
                        .generate_with_model(
                            &prompt,
                            &params,
                            model_override.as_deref(),
                            tools.as_deref(),
                        )
                        .await
                }
                Route::Direct => {
                    let (port, model_str) =
                        Self::resolve_direct_generation(model_override.as_deref())?;
                    port.generate_with_model(
                        &prompt,
                        &params,
                        Some(model_str.as_str()),
                        tools.as_deref(),
                    )
                    .await
                }
            }
        })
    }

    fn generate_with_messages(
        &self,
        messages: &[hkask_types::ChatMessage],
        parameters: &hkask_types::template::LLMParameters,
        model_override: Option<&str>,
        tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        let messages = messages.to_vec();
        let params = parameters.clone();
        let model_override = model_override.map(|s| s.to_string());
        let tools = tools.map(|t| t.to_vec());
        Box::pin(async move {
            // The IPC client passes the message array directly to the provider
            // (role-tagged), preserving multi-turn conversation structure.
            // Without this override, the trait default flattens messages to
            // a single string and calls generate_with_model — the provider
            // sees "system: ...\n\nuser: ..." instead of proper role-tagged
            // messages, causing the "you responding to yourself" defect.
            match Self::route().await {
                Route::Bridge(client) => {
                    client
                        .generate_with_messages(
                            &messages,
                            &params,
                            model_override.as_deref(),
                            tools.as_deref(),
                        )
                        .await
                }
                Route::Direct => {
                    let (port, model) = Self::resolve_direct_generation(model_override.as_deref())?;
                    port.generate_with_messages(&messages, &params, Some(&model), tools.as_deref())
                        .await
                }
            }
        })
    }

    fn embed<'a>(&'a self, model: &str, texts: &[String]) -> hkask_types::EmbedFuture<'a> {
        let model = model.to_string();
        let texts = texts.to_vec();
        Box::pin(async move { self.embed_with_identity(&model, &texts).await })
    }

    fn embed_with_identity<'a>(
        &'a self,
        model: &str,
        texts: &[String],
    ) -> hkask_types::EmbedWithIdentityFuture<'a> {
        let model = model.to_string();
        let texts = texts.to_vec();
        Box::pin(async move {
            match Self::route().await {
                Route::Bridge(client) => {
                    hkask_types::InferencePort::embed_with_identity(&client, &model, &texts).await
                }
                // Fall back to direct HTTP: construct the port FROM the per-call
                // model so the provider endpoint always matches the model
                // actually embedded (the prior code built it from a separate
                // stored embedding model — a hidden default that could also
                // mismatch the endpoint).
                Route::Direct => {
                    let port = Self::resolve_direct_embedding(&model)?;
                    port.embed_with_identity(&model, &texts).await
                }
            }
        })
    }

    fn embed_with_dimensions<'a>(
        &'a self,
        model: &str,
        texts: &[String],
        dimensions: Option<u32>,
    ) -> hkask_types::EmbedWithIdentityFuture<'a> {
        let model = model.to_string();
        let texts = texts.to_vec();
        Box::pin(async move {
            // Same routing as `embed_with_identity`, with the requested width
            // threaded to both legs so MRL models emit the store's width either way.
            match Self::route().await {
                Route::Bridge(client) => {
                    hkask_types::InferencePort::embed_with_dimensions(
                        &client, &model, &texts, dimensions,
                    )
                    .await
                }
                Route::Direct => {
                    let port = Self::resolve_direct_embedding(&model)?;
                    port.embed_with_dimensions(&model, &texts, dimensions).await
                }
            }
        })
    }

    fn list_models<'a>(&'a self) -> hkask_types::PortFuture<'a, Vec<hkask_types::ModelEntry>> {
        Box::pin(async {
            match Self::route().await {
                Route::Bridge(client) => client.list_models().await,
                Route::Direct => Err(bridge_unavailable("list_models")),
            }
        })
    }

    fn rerank<'a>(
        &'a self,
        model: &str,
        query: &str,
        documents: &[String],
    ) -> hkask_types::RerankFuture<'a> {
        let model = model.to_string();
        let query = query.to_string();
        let documents = documents.to_vec();
        Box::pin(async move {
            // Rerank requires the IPC bridge — no direct fallback. The
            // OpenRouter key lives on the zed side by design (the MCP
            // server never sees it), so a direct HTTP rerank is impossible
            // from here. Without this override the trait default returns
            // NotConfigured("rerank not supported") and the research
            // server's deep-strategy rerank can never reach the bridge.
            match Self::route().await {
                Route::Bridge(client) => client.rerank_documents(&model, &query, &documents).await,
                Route::Direct => Err(bridge_unavailable("rerank")),
            }
        })
    }

    fn decide<'a>(
        &'a self,
        model: &str,
        state: &str,
        questions: &[hkask_ipc_wire::inference_ipc::DecisionQuestion],
    ) -> hkask_types::DecisionFuture<'a> {
        let model = model.to_string();
        let state = state.to_string();
        let questions = questions.to_vec();
        Box::pin(async move {
            // Decision requires the IPC bridge — no direct fallback. The
            // provider key lives on the zed side by design (the MCP server
            // never sees it), so a direct HTTP decision call is impossible
            // from here. Without this override the trait default returns
            // NotConfigured("decision not supported") and the
            // scenarios EQM/MCDA decision-model scoring can never reach the bridge.
            match Self::route().await {
                Route::Bridge(client) => client.decide_questions(&model, &state, &questions).await,
                Route::Direct => Err(bridge_unavailable("decision")),
            }
        })
    }

    fn media_generate<'a>(
        &'a self,
        op: &str,
        params: &hkask_types::MediaGenerateParams,
    ) -> hkask_types::MediaFuture<'a> {
        // Child-local dispatch — no IPC round-trip. The former zed-side
        // MediaRouter was built from the zed process env, which never
        // contains the keys (they are injected only into child processes),
        // so every IPC-routed media call failed with "no provider
        // configured" even with keys installed.
        let op = op.to_string();
        let params = params.clone();
        Box::pin(async move {
            let router = LOCAL_MEDIA_ROUTER.get_or_init(|| {
                crate::media_router::MediaRouter::new(crate::config::InferenceConfig::from_env())
            });
            router.media_generate(&op, &params).await
        })
    }
}
// `LazyInferencePort` overrides the trait defaults for `generate_vision`,
// `embed`, and `list_models` so every method tries the
// IPC bridge first and names the missing socket in its fallback error.
// `media_generate` is the exception: it is child-local (see
// `LOCAL_MEDIA_ROUTER`) because media APIs are not LanguageModel calls.
// The trait defaults are not socket-named: `list_models`
// defaults to `Ok(Vec::new())` (a broken bridge read as an empty registry),
// `generate_vision` to a generic `VisionUnsupported`, and `embed` to a
// generic `Connection`. Overriding them keeps the "every method names the
// missing socket" contract honest.

/// A direct HTTP inference port for any OpenAI-compatible provider.
///
/// Used as a fallback when the zed IPC bridge is unavailable. Resolves the
/// provider prefix from the model string (e.g. `DeepInfra/`, `ollama/`,
/// `OpenRouter/`) against a static table to get the API URL and env var name,
/// then calls the OpenAI-compatible `/v1/embeddings` and `/chat/completions`
/// endpoints directly.
///
/// For Ollama (local, no API key), the key is empty. For cloud providers,
/// the key is read from the env var named in the provider descriptor.
struct DirectEmbeddingPort {
    /// The base URL for the provider's OpenAI-compatible API, e.g.
    /// `https://api.deepinfra.com/v1/openai` or `http://localhost:11434/v1`.
    api_url: String,
    /// The API key for the provider (empty for local providers like Ollama).
    api_key: String,
    /// Reusable reqwest client.
    client: reqwest::Client,
}

/// Why the direct embedding fallback could not be constructed. Typed so
/// each failure mode classifies honestly at the caller: the two
/// configuration failures map to `NotConfigured` (permission_denied at the
/// MCP boundary), the client-build failure stays `Connection`
/// (unavailable) — the former `Option` collapse misclassified all three as
/// `Connection` (live 2026-10-06: a missing credential surfaced as
/// `unavailable`, the exact broken-feedback-loop class the canonical
/// error contract closes).
#[derive(Debug)]
enum DirectEmbeddingPortError {
    /// The model string has no recognized provider prefix.
    NoProviderPrefix,
    /// The provider requires an API key and its env var is not set.
    MissingApiKey { env_var: &'static str },
    /// The reqwest client could not be constructed (TLS backend failure).
    ClientBuild(String),
}

/// Map a direct-fallback construction failure to the embedding error type,
/// preserving the failure mode: configuration failures become the typed
/// `NotConfigured` (credential case names the env var per the canonical
/// contract), the client-build failure stays `Connection`.
fn direct_embed_error(
    model: &str,
    error: DirectEmbeddingPortError,
) -> hkask_types::EmbeddingGenerationError {
    match error {
        DirectEmbeddingPortError::NoProviderPrefix => {
            hkask_types::EmbeddingGenerationError::NotConfigured(format!(
                "embed model '{model}': no provider prefix matched — use a \
                 provider-prefixed model or run under the zed bridge"
            ))
        }
        DirectEmbeddingPortError::MissingApiKey { env_var } => {
            hkask_types::EmbeddingGenerationError::NotConfigured(format!(
                "embed model '{model}': {env_var} not set — set it or run \
                 under the zed bridge"
            ))
        }
        DirectEmbeddingPortError::ClientBuild(e) => {
            hkask_types::EmbeddingGenerationError::Connection(format!(
                "failed to construct reqwest client for direct embedding \
                 fallback: {e}"
            ))
        }
    }
}

/// Map a direct-fallback construction failure to the inference error type
/// — the generate-path twin of [`direct_embed_error`] (same classification
/// split, `InferenceError::NotConfigured` for the configuration failures).
fn direct_inference_error(
    model: &str,
    error: DirectEmbeddingPortError,
) -> hkask_types::InferenceError {
    match error {
        DirectEmbeddingPortError::NoProviderPrefix => {
            hkask_types::InferenceError::NotConfigured(format!(
                "model '{model}': no provider prefix matched — use a \
                 provider-prefixed model or configure the provider"
            ))
        }
        DirectEmbeddingPortError::MissingApiKey { env_var } => {
            hkask_types::InferenceError::NotConfigured(format!(
                "model '{model}': {env_var} not set — set it or run under \
                 the zed bridge"
            ))
        }
        DirectEmbeddingPortError::ClientBuild(e) => {
            hkask_types::InferenceError::Connection(format!(
                "failed to construct reqwest client for direct embedding \
                 fallback: {e}"
            ))
        }
    }
}

impl DirectEmbeddingPort {
    /// Attempt to construct the port for a provider-prefixed embedding model.
    ///
    /// Fails with a typed [`DirectEmbeddingPortError`] when:
    /// - The model string has no recognized provider prefix.
    /// - The provider requires an API key but the env var is not set.
    /// - The reqwest client cannot be constructed (TLS backend failure).
    ///
    /// For Ollama (empty `env_var`), no key is needed — the key is empty.
    #[must_use]
    fn try_new(embedding_model: &str) -> Result<Self, DirectEmbeddingPortError> {
        let (provider, _model_id) =
            crate::openai_compat::embedding_provider_descriptor(embedding_model)
                .ok_or(DirectEmbeddingPortError::NoProviderPrefix)?;

        // Resolve the API key. Local providers (empty env_var) need no key.
        let api_key = if provider.env_var.is_empty() {
            String::new()
        } else {
            std::env::var(provider.env_var).map_err(|_| {
                tracing::warn!(
                    target: "hkask.inference",
                    provider = provider.id,
                    env_var = provider.env_var,
                    "Direct embedding fallback: env var not set — \
                     embedding will not work without the IPC bridge"
                );
                DirectEmbeddingPortError::MissingApiKey {
                    env_var: provider.env_var,
                }
            })?
        };

        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(
                PROVIDER_CONNECT_TIMEOUT_SECS,
            ))
            .timeout(std::time::Duration::from_secs(
                PROVIDER_REQUEST_TIMEOUT_SECS,
            ))
            .build()
            .map_err(|e| {
                tracing::warn!(
                    target: "hkask.inference",
                    error = %e,
                    "Failed to construct reqwest client for direct embedding fallback"
                );
                DirectEmbeddingPortError::ClientBuild(e.to_string())
            })?;

        Ok(Self {
            api_url: provider.api_url.to_string(),
            api_key,
            client,
        })
    }
}

/// Wire shape of an OpenAI-compatible chat response (used by
/// `DirectEmbeddingPort::generate_with_model`).
#[derive(serde::Deserialize)]
struct ChatChoice {
    message: ChatMessageContent,
    finish_reason: Option<String>,
}
#[derive(serde::Deserialize)]
struct ChatToolCallFunction {
    name: String,
    #[serde(default)]
    arguments: String,
}

#[derive(serde::Deserialize)]
struct ChatToolCallWire {
    #[serde(default)]
    id: Option<String>,
    function: ChatToolCallFunction,
}

#[derive(serde::Deserialize)]
struct ChatMessageContent {
    content: Option<String>,
    reasoning: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<ChatToolCallWire>>,
}
#[derive(serde::Deserialize)]
struct ChatUsage {
    prompt_tokens: Option<u32>,
    completion_tokens: Option<u32>,
    total_tokens: Option<u32>,
}
#[derive(serde::Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
    usage: Option<ChatUsage>,
    model: Option<String>,
}

/// Build [`hkask_types::InferenceUsage`] from the optional wire `usage`
/// object. A total is reported only when supplied explicitly or derived from
/// both components without overflow. Empty/partial reports are not measured zero.
fn usage_from_wire(usage: Option<&ChatUsage>) -> hkask_types::InferenceUsage {
    let total = usage.and_then(|u| {
        u.total_tokens
            .or_else(|| u.prompt_tokens?.checked_add(u.completion_tokens?))
    });
    hkask_types::InferenceUsage {
        prompt_tokens: usage.and_then(|u| u.prompt_tokens).unwrap_or(0),
        completion_tokens: usage.and_then(|u| u.completion_tokens).unwrap_or(0),
        total_tokens: total.unwrap_or(0),
        reported: total.is_some(),
    }
}

/// Build the authorized JSON POST request — the shared request shape of the
/// direct port's chat and embeddings calls. The Bearer header is attached
/// only when a key is set (local providers like Ollama need none), so the
/// auth policy lives once for both call kinds.
/// Classify a direct-chat provider failure by HTTP status.
///
/// The corpus batch retry policy treats `Connection`, `Overloaded`, and
/// `Timeout` as transient and everything else as permanent. Mapping every
/// non-2xx status to `Connection` (the former behavior) made a revoked key or
/// a malformed request retryable and surfaced it as `unavailable` instead of
/// the actionable `permission_denied`/`invalid_argument`. 401/403 are
/// authorization failures, 429 is transient overload, 5xx is a transient
/// connection-class failure, and other statuses are permanent model/request
/// errors.
fn direct_chat_status_error(
    status: reqwest::StatusCode,
    body: &str,
) -> hkask_types::InferenceError {
    let message = format!(
        "chat API error: status {status}: {}",
        crate::openai_compat::sanitize_error_body(body)
    );
    match status.as_u16() {
        401 | 403 => hkask_types::InferenceError::Auth(message),
        429 => hkask_types::InferenceError::Overloaded(message),
        500..=599 => hkask_types::InferenceError::Connection(message),
        _ => hkask_types::InferenceError::Model(message),
    }
}

/// Classify an HTTP-200 provider error envelope by its embedded code.
fn direct_chat_envelope_error(err_status: u16, err_msg: &str) -> hkask_types::InferenceError {
    let message = format!("chat API error (HTTP 200 error envelope, code {err_status}): {err_msg}");
    match err_status {
        401 | 403 => hkask_types::InferenceError::Auth(message),
        429 => hkask_types::InferenceError::Overloaded(message),
        500..=599 => hkask_types::InferenceError::Connection(message),
        _ => hkask_types::InferenceError::Model(message),
    }
}

fn authorized_json_post(
    client: &reqwest::Client,
    uri: &str,
    body: &serde_json::Value,
    api_key: &str,
) -> reqwest::RequestBuilder {
    let mut request = client
        .post(uri)
        .header("Content-Type", "application/json")
        .json(body);
    let trimmed = api_key.trim();
    if !trimmed.is_empty() {
        request = request.header("Authorization", format!("Bearer {trimmed}"));
    }
    request
}

fn serialize_tools(
    tools: &[hkask_types::ChatToolDefinition],
) -> Result<serde_json::Value, hkask_types::InferenceError> {
    serde_json::to_value(tools).map_err(|error| {
        hkask_types::InferenceError::Generation(format!(
            "failed to serialize tool definitions: {error}"
        ))
    })
}

impl hkask_types::InferencePort for DirectEmbeddingPort {
    fn generate(
        &self,
        prompt: &str,
        parameters: &hkask_types::template::LLMParameters,
        _tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        // No hidden default: route through the same visible chain as
        // `generate_with_model(None)` — the configured default
        // (`kask.models.default_model` / `HKASK_DEFAULT_MODEL`), else a
        // typed error. Never a code constant. (Also passes `tools`
        // through — the prior impl dropped them.)
        self.generate_with_model(prompt, parameters, None, _tools)
    }

    fn generate_vision(
        &self,
        _prompt: &str,
        _images: &[String],
        _parameters: &hkask_types::template::LLMParameters,
        _model_override: Option<&str>,
    ) -> hkask_types::InferenceFuture<'_> {
        Box::pin(async {
            Err(hkask_types::InferenceError::Connection(
                "vision inference unavailable on direct inference fallback".to_string(),
            ))
        })
    }

    fn generate_with_model(
        &self,
        prompt: &str,
        parameters: &hkask_types::template::LLMParameters,
        model_override: Option<&str>,
        _tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        self.generate_with_messages(
            &[hkask_types::ChatMessage::user(prompt)],
            parameters,
            model_override,
            _tools,
        )
    }

    fn generate_with_messages(
        &self,
        messages: &[hkask_types::ChatMessage],
        parameters: &hkask_types::template::LLMParameters,
        model_override: Option<&str>,
        tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        // Resolve the model — the visible chain only (the operator's
        // spec: no hidden code constant may be the effective inference
        // model):
        // 1. the explicit per-call override,
        // 2. the configured default (`kask.models.default_model`, injected
        //    as `HKASK_DEFAULT_MODEL`),
        // 3. unset → a typed error naming the setting (fail-visible — the
        //    operator is told what to set, never silently run on a hidden
        //    model).
        let model_str = match model_override {
            Some(model) => model.to_string(),
            None => {
                let configured = crate::config::InferenceConfig::from_env().default_model;
                if configured.trim().is_empty() {
                    return Box::pin(futures::future::ready(Err(
                        hkask_types::InferenceError::NotConfigured(
                            "no default model configured — set kask.models.default_model \
                             (injected as HKASK_DEFAULT_MODEL) or pass an explicit model; \
                             kask never falls back to a hidden code constant"
                                .to_string(),
                        ),
                    )));
                }
                configured
            }
        };
        let model_id = model_str
            .split_once('/')
            .map(|(_, rest)| rest)
            .unwrap_or(&model_str)
            .to_string();

        // Resolve the API URL + key for this model's provider from the
        // canonical `INFERENCE_PROVIDERS` table (OpenAI-compatible roots).
        let (api_url, api_key) = match crate::openai_compat::embedding_provider_descriptor(
            &model_str,
        ) {
            Some((provider, _)) => {
                let key = if provider.env_var.is_empty() {
                    String::new()
                } else {
                    match std::env::var(provider.env_var) {
                        Ok(key) => key,
                        Err(_) => {
                            return Box::pin(futures::future::ready(Err(
                                hkask_types::InferenceError::NotConfigured(format!(
                                    "{} is not set — the direct-embedding provider {} cannot \n                                     authenticate; the settings chain injects it via \n                                     build_mcp_server_env",
                                    provider.env_var, provider.id
                                )),
                            )));
                        }
                    }
                };
                (provider.api_url.to_string(), key)
            }
            None => (self.api_url.clone(), self.api_key.clone()),
        };

        let client = self.client.clone();
        let temperature = parameters.temperature;
        let top_p = parameters.top_p;
        let thinking_allowed = parameters.thinking_allowed;
        let messages = messages.to_vec();
        let tools = match tools {
            Some(tools) => match serialize_tools(tools) {
                Ok(value) => Some(value),
                Err(error) => return Box::pin(futures::future::ready(Err(error))),
            },
            None => None,
        };

        Box::pin(async move {
            let uri = format!("{api_url}/chat/completions");
            let mut body = serde_json::json!({
                "model": model_id,
                "messages": messages,
                "temperature": temperature,
                "top_p": top_p,
            });
            if let Some(tools) = tools {
                body["tools"] = tools;
            }
            if !thinking_allowed {
                body["reasoning"] = serde_json::json!({"effort": "none"});
            }

            let response = authorized_json_post(&client, &uri, &body, &api_key)
                .send()
                .await
                .map_err(|e| {
                    let message = format!(
                        "direct inference request failed: {}",
                        crate::openai_compat::format_error_chain(&e)
                    );
                    if e.is_timeout() {
                        hkask_types::InferenceError::Timeout(message)
                    } else {
                        hkask_types::InferenceError::Connection(message)
                    }
                })?;

            let status = response.status();
            let body_text = read_response_text_bounded(
                response,
                "direct chat",
                MAX_PROVIDER_JSON_RESPONSE_BYTES,
            )
            .await
            .map_err(|e| {
                let message = e.to_string();
                if e.is_timeout() {
                    hkask_types::InferenceError::Timeout(message)
                } else {
                    hkask_types::InferenceError::Connection(message)
                }
            })?;
            if !status.is_success() {
                return Err(direct_chat_status_error(status, &body_text));
            }
            if let Some((err_status, err_msg)) =
                crate::openai_compat::extract_provider_error_envelope(&body_text, 502)
            {
                return Err(direct_chat_envelope_error(err_status, &err_msg));
            }

            let parsed: ChatResponse = serde_json::from_str(&body_text).map_err(|e| {
                hkask_types::InferenceError::Connection(format!(
                    "failed to parse chat response: {e} (body: {})",
                    crate::openai_compat::sanitize_error_body(&body_text)
                ))
            })?;

            let choice = parsed.choices.into_iter().next().ok_or_else(|| {
                hkask_types::InferenceError::Connection("chat response has no choices".to_string())
            })?;

            let text = choice.message.content.unwrap_or_default();
            let model = parsed.model.unwrap_or_default();
            // Absence modeled per P8 (F10): a provider that omits the
            // `usage` wire field yields reported=false — never a fabricated
            // zero measurement.
            let usage = usage_from_wire(parsed.usage.as_ref());

            let tool_calls = choice
                .message
                .tool_calls
                .unwrap_or_default()
                .into_iter()
                .map(|call| {
                    let (server, tool) = call
                        .function
                        .name
                        .split_once("__")
                        .map(|(s, t)| (s.to_string(), t.to_string()))
                        .unwrap_or_else(|| (String::new(), call.function.name));
                    let args = serde_json::from_str(&call.function.arguments)
                        .unwrap_or_else(|_| serde_json::Value::String(call.function.arguments));
                    hkask_types::StructuredToolCall {
                        server,
                        tool,
                        args,
                        call_id: call.id,
                    }
                })
                .collect();

            Ok(hkask_types::InferenceResult {
                text,
                model,
                usage,
                finish_reason: choice.finish_reason.unwrap_or_default(),
                tool_calls,
                reasoning: choice.message.reasoning,
            })
        })
    }

    fn embed<'a>(&'a self, model: &str, texts: &[String]) -> hkask_types::EmbedFuture<'a> {
        self.embed_with_dimensions(model, texts, None)
    }

    fn embed_with_identity<'a>(
        &'a self,
        model: &str,
        texts: &[String],
    ) -> hkask_types::EmbedWithIdentityFuture<'a> {
        self.embed_with_dimensions(model, texts, None)
    }

    fn embed_with_dimensions<'a>(
        &'a self,
        model: &str,
        texts: &[String],
        dimensions: Option<u32>,
    ) -> hkask_types::EmbedWithIdentityFuture<'a> {
        let requested_model = model.to_string();
        let model_id = model
            .split_once('/')
            .map(|(_, rest)| rest)
            .unwrap_or(model)
            .to_string();
        let api_url = self.api_url.clone();
        let api_key = self.api_key.clone();
        let client = self.client.clone();
        let texts = texts.to_vec();
        Box::pin(async move {
            crate::openai_compat::embed_via_reqwest(
                &client,
                &api_url,
                &api_key,
                &requested_model,
                &model_id,
                &texts,
                dimensions,
            )
            .await
        })
    }

    fn list_models<'a>(&'a self) -> hkask_types::PortFuture<'a, Vec<hkask_types::ModelEntry>> {
        Box::pin(async {
            Err(hkask_types::InferenceError::Connection(
                "list_models unavailable on direct inference fallback".to_string(),
            ))
        })
    }
}

/// Resolve the worktree-spawn port from the zed IPC bridge. Returns an
/// `UnavailableWorktreeSpawn` stub when the socket is absent or unreachable —
/// the caller surfaces the refusal without starting another executor.
pub async fn resolve_worktree_spawn_port() -> std::sync::Arc<dyn hkask_types::WorktreeSpawnPort> {
    match connect_bridge("MCP worktree spawn").await {
        Some(client) => {
            std::sync::Arc::new(client) as std::sync::Arc<dyn hkask_types::WorktreeSpawnPort>
        }
        None => std::sync::Arc::new(UnavailableWorktreeSpawn),
    }
}

/// Worktree-spawn stub for MCP servers without the IPC bridge. Returns an
/// error so `kanban_task_spawn` fails visibly without fallback effects.
pub(crate) struct UnavailableWorktreeSpawn;

impl hkask_types::WorktreeSpawnPort for UnavailableWorktreeSpawn {
    fn create_worktree_thread<'a>(
        &'a self,
        _prompt: &'a str,
        _title: &'a str,
        _worktree_name: Option<&'a str>,
        _base_ref: Option<&'a str>,
        _allowed_tools: &'a [String],
    ) -> hkask_types::PortFuture<'a, String> {
        Box::pin(async {
            Err(hkask_types::InferenceError::Connection(format!(
                "worktree spawn unavailable: {IPC_BRIDGE_UNAVAILABLE}"
            )))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_ipc_wire::inference_ipc::INFERENCE_SOCKET_ENV;

    /// The routing policy is a pure decision: a connected bridge wins, and
    /// its absence selects the direct leg. Pinning the decision (rather than
    /// the source text) keeps the policy testable without a socket.
    #[test]
    fn direct_chat_serializes_tool_definitions() {
        let tools = vec![hkask_types::ChatToolDefinition {
            tool_type: "function".to_string(),
            function: hkask_types::ChatToolFunction {
                name: "memory/recall".to_string(),
                description: "Recall memory".to_string(),
                parameters: serde_json::json!({"type": "object"}),
            },
        }];
        let value = serialize_tools(&tools).expect("tool definitions serialize");
        assert_eq!(value[0]["type"], "function");
        assert_eq!(value[0]["function"]["name"], "memory/recall");
    }

    #[test]
    fn route_prefers_bridge_and_falls_back_to_direct() {
        assert!(matches!(
            route_from(Some("bridge")),
            Route::Bridge("bridge")
        ));
        assert!(matches!(route_from(None::<&str>), Route::Direct));
    }

    /// Every bridge-only operation keeps its exact legacy error string, so
    /// the refactor cannot silently change what callers observe.
    #[test]
    fn bridge_only_errors_name_operation_and_socket() {
        for operation in ["vision inference", "list_models", "rerank", "decision"] {
            let legacy = hkask_types::InferenceError::Connection(format!(
                "{operation} unavailable: {IPC_BRIDGE_UNAVAILABLE}"
            ));
            assert_eq!(
                bridge_unavailable(operation).to_string(),
                legacy.to_string()
            );
        }
    }

    /// Source pin (the D31 register style): the provider HTTP deadline lives
    /// inside reqwest and is unobservable from a unit test — pin the
    /// construction instead. Every provider client routes through
    /// [`provider_http_client`] (which sets `PROVIDER_REQUEST_TIMEOUT_SECS`);
    /// a bare `reqwest::Client::new()` reintroduces the unbounded hang (the
    /// wedged-provider class the keystore deadline exists for).
    #[test]
    fn provider_http_clients_are_deadline_bounded() {
        for (label, source) in [
            ("rerank", include_str!("rerank.rs")),
            ("decisions", include_str!("decisions.rs")),
            ("media_router", include_str!("media_router.rs")),
        ] {
            assert!(
                source.contains("crate::provider_http_client"),
                "{label} must construct its HTTP client through crate::provider_http_client"
            );
            assert!(
                !source.contains("reqwest::Client::new()"),
                "{label} must not construct an unbounded client"
            );
        }
    }

    fn prepared_chat_messages() -> Vec<hkask_types::ChatMessage> {
        vec![
            hkask_types::ChatMessage::system("  prepared system\nDo not rewrite.  "),
            hkask_types::ChatMessage::user("Original user: α\n\nsource"),
            hkask_types::ChatMessage {
                role: "assistant".into(),
                content: "prior answer".into(),
            },
            hkask_types::ChatMessage {
                role: "tool".into(),
                content: "tool output".into(),
            },
            hkask_types::ChatMessage::user("follow-up"),
        ]
    }

    /// expect: "Direct chat preserves response model and observed cost independently of token reports" [P8]
    #[tokio::test]
    async fn direct_chat_preserves_model_and_provider_cost()
    -> Result<(), Box<dyn std::error::Error>> {
        use hkask_types::InferencePort;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let cases = [
            serde_json::json!({"cost":0.01}),
            serde_json::json!({}),
            serde_json::Value::Null,
        ];
        for usage in cases {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let url = format!("http://{}", listener.local_addr()?);
            let returned_model = if usage.is_null() {
                None
            } else {
                Some("returned-model-version")
            };
            let response = serde_json::json!({"model":returned_model,
                "choices":[{"message":{"content":"A"},"finish_reason":"stop"}],"usage":usage})
            .to_string();
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.expect("fixture connection");
                let mut stream = BufReader::new(stream);
                let mut first = String::new();
                stream.read_line(&mut first).await.expect("request line");
                assert!(first.starts_with("POST /chat/completions "));
                let mut length = None;
                loop {
                    let mut line = String::new();
                    assert_ne!(stream.read_line(&mut line).await.expect("header"), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((key, value)) = line.split_once(':') {
                        assert!(!key.eq_ignore_ascii_case("authorization"));
                        if key.eq_ignore_ascii_case("content-length") {
                            length = Some(value.trim().parse::<usize>().expect("length"));
                        }
                    }
                }
                let mut body = vec![0; length.expect("body length")];
                stream.read_exact(&mut body).await.expect("body");
                let body: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
                assert_eq!(body["model"], "requested-alias");
                stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).as_bytes()).await.expect("response");
            });
            let port = DirectEmbeddingPort {
                api_url: url,
                api_key: String::new(),
                client: reqwest::Client::builder()
                    .no_proxy()
                    .timeout(std::time::Duration::from_secs(5))
                    .build()?,
            };
            let result = port
                .generate_with_model(
                    "test",
                    &hkask_types::LLMParameters::default(),
                    Some("fixture/requested-alias"),
                    None,
                )
                .await?;
            server.await?;
            assert_eq!(
                result.model,
                returned_model.unwrap_or_default(),
                "missing model must not become the requested alias"
            );
            assert!(
                !result.usage.reported,
                "usage without token counts is not a token report"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn chat_fallback_preserves_roles_and_model() {
        use hkask_types::InferencePort;
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

        // Use the real ports in an env-cleared subprocess. Its HTTP proxy is
        // our loopback listener, not an Ollama instance or a paid provider.
        // No test thread mutates the parent environment or ambient socket.
        if let Ok(case) = std::env::var("HKASK_INFERENCE_CHAT_TEST_CASE") {
            let parameters = hkask_types::template::LLMParameters {
                thinking_allowed: false,
                ..Default::default()
            };
            let messages = prepared_chat_messages();
            let direct =
                DirectEmbeddingPort::try_new("ollama/offline-test-model").expect("local port");
            let lazy = resolve_inference_port();
            let model = (case == "explicit").then_some("ollama/explicit-test-model");
            for port in [&direct as &dyn InferencePort, lazy.as_ref()] {
                let result = port
                    .generate_with_messages(&messages, &parameters, model, None)
                    .await;
                if case == "missing" {
                    assert!(
                        matches!(result, Err(hkask_types::InferenceError::NotConfigured(message))
                        if message.contains("HKASK_DEFAULT_MODEL"))
                    );
                } else {
                    assert_eq!(result.expect("captured chat response").text, "captured");
                }
                let result = port
                    .generate_with_model("  plain prompt\n", &parameters, model, None)
                    .await;
                if case == "missing" {
                    assert!(
                        matches!(result, Err(hkask_types::InferenceError::NotConfigured(message))
                        if message.contains("HKASK_DEFAULT_MODEL"))
                    );
                } else {
                    assert_eq!(result.expect("captured plain response").text, "captured");
                }
            }
            return;
        }

        for case in ["explicit", "configured", "missing"] {
            let directory = tempfile::tempdir().expect("isolated socket directory");
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("capture listener");
            let proxy = format!(
                "http://{}",
                listener.local_addr().expect("listener address")
            );
            let capture = tokio::spawn(async move {
                let mut requests = Vec::new();
                for _ in 0..if case == "missing" { 0 } else { 4 } {
                    let (stream, _) = listener.accept().await.expect("captured connection");
                    let mut stream = BufReader::new(stream);
                    let mut request_line = String::new();
                    stream
                        .read_line(&mut request_line)
                        .await
                        .expect("request line");
                    assert!(
                        request_line
                            .starts_with("POST http://localhost:11434/v1/chat/completions "),
                        "{request_line}"
                    );
                    let mut content_length = None;
                    loop {
                        let mut header = String::new();
                        assert_ne!(stream.read_line(&mut header).await.expect("header"), 0);
                        if header == "\r\n" {
                            break;
                        }
                        if let Some((name, value)) = header.split_once(':') {
                            assert!(
                                !name.eq_ignore_ascii_case("authorization"),
                                "no real credentials"
                            );
                            if name.eq_ignore_ascii_case("content-length") {
                                content_length =
                                    Some(value.trim().parse::<usize>().expect("content length"));
                            }
                        }
                    }
                    let mut body = vec![0; content_length.expect("JSON content length")];
                    stream.read_exact(&mut body).await.expect("JSON body");
                    requests.push(
                        serde_json::from_slice::<serde_json::Value>(&body).expect("request JSON"),
                    );
                    let response = r#"{"choices":[{"message":{"content":"captured"},"finish_reason":"stop"}]}"#;
                    stream.write_all(format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()
                    ).as_bytes()).await.expect("capture response");
                }
                requests
            });
            let output = tokio::time::timeout(
                std::time::Duration::from_secs(15),
                tokio::process::Command::new(std::env::current_exe().expect("test executable"))
                    .args([
                        "--exact",
                        "tests::chat_fallback_preserves_roles_and_model",
                        "--nocapture",
                    ])
                    .env_clear()
                    .env("HKASK_INFERENCE_CHAT_TEST_CASE", case)
                    .env(INFERENCE_SOCKET_ENV, directory.path().join("missing.sock"))
                    .env(
                        "HKASK_DEFAULT_MODEL",
                        if case == "missing" {
                            ""
                        } else {
                            "ollama/configured-test-model"
                        },
                    )
                    .env("http_proxy", &proxy)
                    .env("HTTP_PROXY", &proxy)
                    .env("ALL_PROXY", &proxy)
                    .env("NO_PROXY", "")
                    .env("no_proxy", "")
                    .kill_on_drop(true)
                    .output(),
            )
            .await
            .expect("offline child deadline")
            .expect("run isolated child");
            assert!(
                output.status.success(),
                "{case}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let requests = tokio::time::timeout(std::time::Duration::from_secs(2), capture)
                .await
                .expect("capture deadline")
                .expect("capture task");
            assert_eq!(requests.len(), if case == "missing" { 0 } else { 4 });
            for (index, request) in requests.iter().enumerate() {
                assert_eq!(request["reasoning"], serde_json::json!({"effort": "none"}));
                let expected_messages = if index % 2 == 0 {
                    prepared_chat_messages()
                } else {
                    vec![hkask_types::ChatMessage::user("  plain prompt\n")]
                };
                assert_eq!(
                    request["messages"],
                    serde_json::to_value(expected_messages).expect("messages"),
                    "{case} request {index}"
                );
                assert_eq!(
                    request["model"],
                    if case == "explicit" {
                        "explicit-test-model"
                    } else {
                        "configured-test-model"
                    }
                );
                let parameters = hkask_types::template::LLMParameters::default();
                assert_eq!(
                    request["temperature"],
                    serde_json::json!(parameters.temperature)
                );
                assert_eq!(request["top_p"], serde_json::json!(parameters.top_p));
            }
        }
    }

    /// The research server resolves its inference port via
    /// `resolve_inference_port()` and routes the deep-strategy rerank through
    /// it. Two layers once silently dropped the capability, each inheriting
    /// the trait default (`NotConfigured("rerank not supported by this
    /// InferencePort")`): `LazyInferencePort` had no `rerank` override, and a
    /// now-deleted `Arc<dyn InferencePort>` forwarding impl (a hand-maintained
    /// mirror of the trait whose advertised consumer `InferenceLoop` never
    /// existed) had no `rerank` forwarder — so a `.rerank()` call on the Arc
    /// resolved to the mirror's default instead of the inner port. The mirror
    /// is deleted; this pin exercises the REAL consumer path —
    /// `resolve_inference_port()` + `.rerank()` on the Arc (auto-deref →
    /// vtable) — and fails on the trait-default error, guarding against both
    /// a missing override and any reintroduced wrapper that forgets to
    /// forward.
    ///
    /// Hermetic by construction: the socket env var is pointed at a
    /// guaranteed-nonexistent path for the duration, so the bridge-down
    /// branch runs deterministically regardless of whether a live zed
    /// process (possibly a stale build) is on the other end of the ambient
    /// socket. Other socket-env readers run in isolated subprocesses.
    #[tokio::test]
    async fn lazy_inference_port_overrides_rerank() {
        let temp_dir = tempfile::tempdir().expect("tempdir");
        let dead_socket = temp_dir.path().join("nonexistent.sock");
        let prior = std::env::var(INFERENCE_SOCKET_ENV).ok();
        // Edition 2024: env mutation is unsafe; safe here because no other
        // test in this process reads INFERENCE_SOCKET_ENV.
        unsafe {
            std::env::set_var(INFERENCE_SOCKET_ENV, &dead_socket);
        }
        let outcome = {
            let port = resolve_inference_port();
            let outcome = port
                .rerank(
                    "OpenRouter/qwen/qwen3-reranker-8b",
                    "test query",
                    &["test document".to_string()],
                )
                .await;
            // Restore before asserting so a panic cannot leak the dead path.
            match prior {
                Some(value) => unsafe { std::env::set_var(INFERENCE_SOCKET_ENV, value) },
                None => unsafe { std::env::remove_var(INFERENCE_SOCKET_ENV) },
            }
            outcome
        };
        match outcome {
            Ok(_) => panic!(
                "a nonexistent socket must not produce rerank scores — the override \
                 dispatched somewhere unexpected"
            ),
            Err(hkask_types::InferenceError::NotConfigured(message)) => {
                panic!(
                    "LazyInferencePort must override rerank — got the trait-default \
                     NotConfigured error: {message}"
                );
            }
            Err(hkask_types::InferenceError::Connection(message)) => {
                assert!(
                    message.contains("HKASK_INFERENCE_SOCKET"),
                    "a down bridge must name the missing socket, got: {message}"
                );
            }
            Err(other) => {
                panic!("unexpected rerank error variant from the lazy port: {other:?}");
            }
        }
    }

    /// F10 pin: a provider that omits the `usage` wire field must read as
    /// unreported (`reported: false`), never as a genuine zero-token call —
    /// absence is not zero (P8). A reported usage object carries its counts
    /// and `reported: true`.
    #[test]
    fn usage_absence_is_not_zero() {
        let without_usage: ChatResponse = serde_json::from_str(
            r#"{"choices":[{"message":{"content":"hi"},"finish_reason":null}]}"#,
        )
        .expect("wire response without usage parses");
        let usage = usage_from_wire(without_usage.usage.as_ref());
        assert!(
            !usage.reported,
            "an omitted usage field must read as unreported, not zero"
        );
        assert_eq!(usage.total_tokens, 0);

        let with_usage: ChatResponse = serde_json::from_str(
            r#"{"choices":[{"message":{"content":"hi"},"finish_reason":null}],"usage":{"prompt_tokens":3,"completion_tokens":5,"total_tokens":8}}"#,
        )
        .expect("wire response with usage parses");
        let usage = usage_from_wire(with_usage.usage.as_ref());
        assert!(
            usage.reported,
            "a reported usage object must read as reported"
        );
        assert_eq!(usage.total_tokens, 8);
        assert_eq!(usage.prompt_tokens, 3);
        assert_eq!(usage.completion_tokens, 5);
    }

    /// expect: "Partial wire usage is unknown unless a total or complete component sum exists" [P8]
    #[test]
    fn partial_usage_never_claims_measured_zero() {
        for (wire, reported, total) in [
            ("{}", false, 0),
            (r#"{"prompt_tokens":3}"#, false, 0),
            (r#"{"prompt_tokens":3,"completion_tokens":5}"#, true, 8),
            (r#"{"total_tokens":0}"#, true, 0),
            (
                r#"{"prompt_tokens":4294967295,"completion_tokens":1}"#,
                false,
                0,
            ),
        ] {
            let usage: ChatUsage = serde_json::from_str(wire).expect("usage fixture");
            let result = usage_from_wire(Some(&usage));
            assert_eq!(
                (result.reported, result.total_tokens),
                (reported, total),
                "{wire}"
            );
        }
    }

    /// MF-4 pins: the direct-fallback construction failures classify by
    /// failure mode, not as a blanket `Connection`. A missing credential
    /// is `NotConfigured` naming the env var (permission_denied at the MCP
    /// boundary per the canonical contract); a missing prefix is
    /// `NotConfigured` too (a configuration failure); only the client-build
    /// failure stays `Connection`. The former `Option` collapse mapped all
    /// three to `Connection`, so a missing credential surfaced as
    /// `unavailable` (live 2026-10-06).
    #[test]
    fn direct_fallback_errors_classify_by_failure_mode() {
        use hkask_types::{EmbeddingGenerationError, InferenceError};

        let embed = direct_embed_error(
            "DeepInfra/x",
            DirectEmbeddingPortError::MissingApiKey {
                env_var: "DEEPINFRA_API_KEY",
            },
        );
        assert!(
            matches!(embed, EmbeddingGenerationError::NotConfigured(ref msg)
                if msg.contains("DEEPINFRA_API_KEY")),
            "credential failure must be NotConfigured naming the env var: {embed:?}"
        );

        let inference = direct_inference_error(
            "DeepInfra/x",
            DirectEmbeddingPortError::MissingApiKey {
                env_var: "DEEPINFRA_API_KEY",
            },
        );
        assert!(
            matches!(inference, InferenceError::NotConfigured(ref msg)
                if msg.contains("DEEPINFRA_API_KEY")),
            "generate-path twin must classify the same: {inference:?}"
        );

        let no_prefix = direct_embed_error(
            "unprefixed-model",
            DirectEmbeddingPortError::NoProviderPrefix,
        );
        assert!(
            matches!(no_prefix, EmbeddingGenerationError::NotConfigured(_)),
            "prefix miss is a configuration failure: {no_prefix:?}"
        );

        let client_build = direct_embed_error(
            "DeepInfra/x",
            DirectEmbeddingPortError::ClientBuild("tls failure".into()),
        );
        assert!(
            matches!(client_build, EmbeddingGenerationError::Connection(_)),
            "client-build failure is a system error, not a config one: {client_build:?}"
        );
    }

    #[test]
    fn direct_chat_status_errors_classify_by_http_status() {
        use hkask_types::InferenceError;

        let auth = direct_chat_status_error(reqwest::StatusCode::UNAUTHORIZED, "nope");
        assert!(
            matches!(auth, InferenceError::Auth(_)),
            "401 must be an authorization failure, not retryable: {auth:?}"
        );
        let forbidden = direct_chat_status_error(reqwest::StatusCode::FORBIDDEN, "nope");
        assert!(matches!(forbidden, InferenceError::Auth(_)));

        let limited = direct_chat_status_error(reqwest::StatusCode::TOO_MANY_REQUESTS, "slow");
        assert!(
            matches!(limited, InferenceError::Overloaded(_)),
            "429 is transient overload: {limited:?}"
        );

        let server = direct_chat_status_error(reqwest::StatusCode::BAD_GATEWAY, "down");
        assert!(
            matches!(server, InferenceError::Connection(_)),
            "5xx stays transient connection-class: {server:?}"
        );

        let bad_request = direct_chat_status_error(reqwest::StatusCode::BAD_REQUEST, "malformed");
        assert!(
            matches!(bad_request, InferenceError::Model(_)),
            "a permanent 4xx must not be retried as a connection failure: {bad_request:?}"
        );

        let envelope = direct_chat_envelope_error(401, "HTTP 200 error envelope, code 401");
        assert!(
            matches!(envelope, InferenceError::Auth(_)),
            "an HTTP-200 auth envelope is still an authorization failure: {envelope:?}"
        );
    }
}
