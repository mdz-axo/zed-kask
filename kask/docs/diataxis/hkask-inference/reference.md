---
title: "hkask-inference — Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-29
version: "3.9.0"
status: "Active"
domain: "Inference"
mds_categories: [domain, composition]
---

# hkask-inference — Reference

Lookup reference for `hkask-inference` — the MCP-side IPC bridge client,
direct OpenAI-compatible fallback, shared model environment accessors, and
child-local media router.

| Section | Jump to |
| --- | --- |
| Crate root & modules | [Crate root and modules](#crate-root-and-modules) |
| Type relationships | [Type relationships](#type-relationships) |
| Provider & config types | [`ProviderId`](#providerid), [`InferenceConfig`](#inferenceconfig) |
| Port routing & failures | [Inference port resolution](#inference-port-resolution), [Typed model failures](#typed-model-failures) |
| IPC client, media & env accessors | [`InferenceIpcClient`](#inferenceipcclient), [Media API](#media-api), [Model environment accessors](#model-environment-accessors) |
| Integration procedures | [Procedures](#procedures) |

## Crate root and modules

The crate root declares ten modules: seven public (`inference_ipc_client`, `media_router`, `model_constants`, `openai_compat`, `decisions`, `passage_tagging`, `rerank`) and three crate-private (`config`, `media_providers`, `provider`). It re-exports `InferenceConfig`, `ProviderId`, and `InferenceIpcClient` (`kask/crates/hkask-inference/src/hkask_inference.rs:36-53`).

| Module | Purpose | Evidence |
|---|---|---|
| `config` | `InferenceConfig`, `ProviderId`, environment resolution | `kask/crates/hkask-inference/src/config.rs:1-32` |
| `decisions` | System One Decisions API client (`OpenRouter /api/alpha/decisions`) for typed calibrated criteria/alternative scoring | `kask/crates/hkask-inference/src/decisions.rs:1-30` |
| `inference_ipc_client` | Unix-socket adapter for inference, worktrees, decisions, and Nostr/wallet IPC | `kask/crates/hkask-inference/src/inference_ipc_client.rs:1-48` |
| `media_providers` | DeepInfra and OpenRouter media adapters | `kask/crates/hkask-inference/src/media_providers.rs:60-76`, `kask/crates/hkask-inference/src/media_providers.rs:482-498` |
| `media_router` | Child-local media dispatcher | `kask/crates/hkask-inference/src/media_router.rs:1-12` |
| `model_constants` | Environment bindings, QA/decision model validation, and D100 local private-leg accessors | `kask/crates/hkask-inference/src/model_constants.rs:1-31` |
| `openai_compat` | Provider descriptors (`INFERENCE_PROVIDERS`), error redaction, and OpenAI-compatible embedding codecs | `kask/crates/hkask-inference/src/openai_compat.rs:1-24,137-248` |
| `passage_tagging` | strict model-facing passage-tagging protocol — deployed-template rendering and response correlation | `kask/crates/hkask-inference/src/passage_tagging.rs:1-8,29-63` |
| `provider` | Typed media operations, retry/circuit-breaker resilience, and strict provider registry | `kask/crates/hkask-inference/src/provider.rs:19-172,523-615` |
| `rerank` | Rerank HTTP support | `kask/crates/hkask-inference/src/rerank.rs:1-20` |

| Root export | Definition |
|---|---|
| `InferenceConfig`, `ProviderId` | `kask/crates/hkask-inference/src/config.rs:38-96` |
| `InferenceIpcClient` | `kask/crates/hkask-inference/src/inference_ipc_client.rs:386-391` |
| `provider_http_client()` | `kask/crates/hkask-inference/src/hkask_inference.rs:76-83` |
| `resolve_inference_port()` | `kask/crates/hkask-inference/src/hkask_inference.rs:220-222` |
| `resolve_worktree_spawn_port()` | `kask/crates/hkask-inference/src/hkask_inference.rs:1063-1070` |

## Type relationships

```mermaid
classDiagram
    class ProviderId {
        <<enumeration>>
        Runpod
        OpenRouter
        Ollama
        +as_str() str
    }
    class InferenceConfig {
        +default_provider: ProviderId
        +openrouter_base_url: String
        +openrouter_api_key: String
        +deepinfra_base_url: String
        +deepinfra_api_key: String
        +ollama_base_url: String
        +ollama_api_key: String
        +default_model: String
        +from_env() Self
        +chat_completions_destination(model) String
    }
    class InferenceIpcClient {
        -socket_path: Arc~PathBuf~
        -next_id: Arc~AtomicU64~
        +connect(path) Result
        +from_env() Option~Result~
        +embed(model, texts) Result
        +rerank_documents(model, query, documents) Result
        +decide_questions(model, state, questions) Result
        +create_worktree_thread(prompt, title, worktree_name, base_ref, allowed_tools) Result
    }
    class LazyInferencePort {
        +generate_with_model()
        +generate_with_messages()
        +generate_vision()
        +embed()
        +embed_with_identity()
        +embed_with_dimensions()
        +list_models()
        +rerank()
        +decide()
        +media_generate()
    }
    class DirectEmbeddingPort {
        -api_url: String
        -api_key: String
        -client: reqwest::Client
        +try_new(model) Result
    }
    class MediaRouter {
        -registry: ProviderRegistry
        +new(config) Self
        +media_generate(op, params) Result
    }

    InferenceConfig --> ProviderId
    LazyInferencePort ..> InferenceIpcClient : retries per call
    LazyInferencePort ..> DirectEmbeddingPort : chat and embedding fallback
    LazyInferencePort ..> MediaRouter : child-local media
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-INF-REF
verified_date: 2026-12-28
verified_against: kask/crates/hkask-inference/src/config.rs:38-166; kask/crates/hkask-inference/src/inference_ipc_client.rs:386-736,1113-1269; kask/crates/hkask-inference/src/hkask_inference.rs:220-534,556-686; kask/crates/hkask-inference/src/media_router.rs:10-73
status: VERIFIED
-->

## `ProviderId`

Defined at `kask/crates/hkask-inference/src/config.rs:38-49`.

| Variant | Serde value | `as_str()` |
|---|---|---|
| `Runpod` | `RP` | `RunPod` |
| `OpenRouter` | `OR` | `OpenRouter` |
| `Ollama` | `OM` | `ollama` |

`as_str(&self) -> &'static str` is the enum's only inherent public method (`kask/crates/hkask-inference/src/config.rs:58-64`). Direct provider selection is performed by the canonical `INFERENCE_PROVIDERS` table in `kask/crates/hkask-inference/src/openai_compat.rs:163-200`, not by `ProviderId`. `embedding_provider_descriptor` filters that table on `serves_embeddings` (`openai_compat.rs:240-248`).

## `InferenceConfig`

Defined at `kask/crates/hkask-inference/src/config.rs:73-92`.

| Field group | Default/effective source | Evidence |
|---|---|---|
| `default_provider` | `OpenRouter`; `HKASK_DEFAULT_PROVIDER` accepts `RunPod`, `OpenRouter`, `ollama` | `kask/crates/hkask-inference/src/config.rs:94-110`, `kask/crates/hkask-inference/src/config.rs:178-181,188-204` |
| OpenRouter URL/key | `https://openrouter.ai/api`; `OPENROUTER_BASE_URL`, `OPENROUTER_API_KEY` | `kask/crates/hkask-inference/src/config.rs:78-79`, `kask/crates/hkask-inference/src/config.rs:94-110`, `kask/crates/hkask-inference/src/config.rs:122-137`, `kask/crates/hkask-inference/src/config.rs:214-221,235-246` |
| DeepInfra URL/key | `https://api.deepinfra.com`; `DEEPINFRA_BASE_URL`, `DEEPINFRA_API_KEY` | `kask/crates/hkask-inference/src/config.rs:82-83`, `kask/crates/hkask-inference/src/config.rs:94-110`, `kask/crates/hkask-inference/src/config.rs:122-137` |
| Ollama URL/key | `http://localhost:11434`; `OLLAMA_BASE_URL`, `OLLAMA_API_KEY` | `kask/crates/hkask-inference/src/config.rs:87-88`, `kask/crates/hkask-inference/src/config.rs:94-110`, `kask/crates/hkask-inference/src/config.rs:122-137` |
| `default_model` | Empty in `Default`; `HKASK_DEFAULT_MODEL` in `from_env` | `kask/crates/hkask-inference/src/config.rs:103-107`, `kask/crates/hkask-inference/src/config.rs:126-135` |

Provider keys are read from the process environment only (`kask/crates/hkask-inference/src/config.rs:185-194,258-269`). `InferenceConfig::chat_completions_destination(&self, model)` resolves the provider chat-completions destination URI (ASCII case-insensitive `OpenRouter/`, `ollama/`, `RunPod/` prefixes, falling back to `default_provider`; `kask/crates/hkask-inference/src/config.rs:148-165`).

## Inference port resolution

`resolve_inference_port()` returns a private `LazyInferencePort` as `Arc<dyn InferencePort>` synchronously (`kask/crates/hkask-inference/src/hkask_inference.rs:220-222`).

| Method | IPC available | IPC unavailable | Evidence |
|---|---|---|---|
| `generate`, `generate_with_model`, `generate_with_messages` | IPC generation | Direct OpenAI-compatible chat | `kask/crates/hkask-inference/src/hkask_inference.rs:287-295,324-401` |
| `generate_vision` | IPC vision | `InferenceError::Connection` naming socket | `kask/crates/hkask-inference/src/hkask_inference.rs:297-322` |
| `embed` | IPC embedding | Direct OpenAI-compatible embedding | `kask/crates/hkask-inference/src/hkask_inference.rs:403-407` |
| `embed_with_identity` | IPC embedding with provider identity | Direct OpenAI-compatible embedding with identity | `kask/crates/hkask-inference/src/hkask_inference.rs:409-432` |
| `embed_with_dimensions` | IPC embedding with an explicit output width — the OpenAI-compatible `dimensions` field, MRL truncation (e.g. Qwen3-Embedding-8B at 1024) | Direct embedding with the width requested; the insert-side dimension check fails visibly when a provider ignores it | `kask/crates/hkask-inference/src/hkask_inference.rs:434-458` |
| `list_models` | IPC model list | `InferenceError::Connection` naming socket | `kask/crates/hkask-inference/src/hkask_inference.rs:460-467` |
| `rerank` | IPC rerank | `InferenceError::Connection` naming socket | `kask/crates/hkask-inference/src/hkask_inference.rs:469-490` |
| `decide` | IPC Decisions API | `InferenceError::Connection` naming socket | `kask/crates/hkask-inference/src/hkask_inference.rs:492-513` |
| `media_generate` | Child-local `MediaRouter` | Same child-local path | `kask/crates/hkask-inference/src/hkask_inference.rs:515-533` |

The canonical `INFERENCE_PROVIDERS` descriptors are OpenRouter, RunPod, Ollama, and DeepInfra (`kask/crates/hkask-inference/src/openai_compat.rs:163-200`). `embedding_provider_descriptor` admits only descriptors with `serves_embeddings = true` (`openai_compat.rs:243-248`); `DirectEmbeddingPort::try_new` returns `Result<Self, DirectEmbeddingPortError>` requiring that recognized prefix and any required provider key (`kask/crates/hkask-inference/src/hkask_inference.rs:643-686`).

### Direct chat response evidence

The direct chat path retains the response's `model` rather than substituting
the requested name. Missing model metadata remains an empty port value;
evaluation reports expose it as unreported. D20 removed provider-reported cost
from `TokenUsage`; there is no `market_cost` / `cost` / `estimated_cost`
selection. `ChatUsage` now carries only prompt, completion, and total token
counts (`kask/crates/hkask-inference/src/hkask_inference.rs:710-715`), and
`usage_from_wire` sets `reported` only when a total is supplied or derivable
from both components (`hkask_inference.rs:726-736`).

`direct_chat_preserves_model_and_provider_cost` retains its historical name but
asserts model preservation and `usage.reported`, not cost
(`kask/crates/hkask-inference/src/hkask_inference.rs`). These are response
metadata, not authenticated model identity or a spend cap.

## Typed model failures

| Condition | Error | Evidence |
|---|---|---|
| No explicit chat model and empty `HKASK_DEFAULT_MODEL` | `InferenceError::NotConfigured` | `kask/crates/hkask-inference/src/hkask_inference.rs:258-285` |
| Explicit zed model override cannot be resolved | `InferenceError::Model`; no default substitution | `kask/crates/kask_bridge/src/inference_chat.rs:709-743,964-967` |
| QA model absent from explicit input and `HKASK_QA_GENERATION_MODEL` | `InferenceError::NotConfigured` | `kask/crates/hkask-inference/src/model_constants.rs:38-82` |
| QA model malformed or not provider-qualified | `InferenceError::Model` | `kask/crates/hkask-inference/src/model_constants.rs:67-82` |
| Decision model absent from `HKASK_DECISION_MODEL` | `InferenceError::NotConfigured` | `kask/crates/hkask-inference/src/model_constants.rs:111-121` |
| Direct embedding model has no recognized prefix or missing credential | `EmbeddingGenerationError::NotConfigured` (`Connection` only on HTTP client build failure) | `kask/crates/hkask-inference/src/hkask_inference.rs:588-612` |
| Selectable media operation has no configured model | `InferenceError::NotConfigured` | `kask/crates/hkask-inference/src/provider.rs:563-571` |
| Media model/provider identifier is invalid | `InferenceError::Model` | `kask/crates/hkask-inference/src/provider.rs:572-585` |

## `InferenceIpcClient`

The client is cloneable and stores an `Arc<PathBuf>` socket path plus an `Arc<AtomicU64>` request counter (`kask/crates/hkask-inference/src/inference_ipc_client.rs:386-391`).

| API | Behavior | Evidence |
|---|---|---|
| `connect(path)` | Tests reachability with a 10 s connect deadline, then stores the path | `kask/crates/hkask-inference/src/inference_ipc_client.rs:393-414` |
| `from_env()` | Uses `HKASK_INFERENCE_SOCKET`, then runtime-file fallback | `kask/crates/hkask-inference/src/inference_ipc_client.rs:423-443` |
| `embed(model, texts)` | Rejects empty input, performs `Embed` roundtrip | `kask/crates/hkask-inference/src/inference_ipc_client.rs:588-637` |
| `rerank_documents(model, query, documents)` | Rejects empty documents, performs `Rerank` roundtrip | `kask/crates/hkask-inference/src/inference_ipc_client.rs:640-684` |
| `decide_questions(model, state, questions)` | Performs the typed Decisions API roundtrip | `kask/crates/hkask-inference/src/inference_ipc_client.rs:687-708` |
| `create_worktree_thread(...)` | Requests a zed-side worktree thread | `kask/crates/hkask-inference/src/inference_ipc_client.rs:711-736` |

The client also exposes typed editor-side signing and wallet methods (Nostr notes, zaps, nutzaps, reactions, deletions, reposts, follows, articles, Blossom upload authorization, wallet approval, NWC queries, and wallet tool calls) at `kask/crates/hkask-inference/src/inference_ipc_client.rs:739-1050`. The former `invoke_tool` method is not part of the current surface.

`ipc_roundtrip` serializes one request line, opens a fresh connection through a 10 s connect deadline, writes and flushes it through a 30 s write deadline, reads one capped response line, deserializes it, and verifies the correlation ID (`kask/crates/hkask-inference/src/inference_ipc_client.rs:445-530`). The shared line cap is 16 MiB (`kask/crates/hkask-ipc-wire/src/inference_ipc.rs:66-73`); the read deadline is the larger of the configured inference timeout plus 30 seconds and the per-request `timeout_hint_secs` plus 30 seconds, or a 600-second fallback (`kask/crates/hkask-inference/src/inference_ipc_client.rs:182-295`).[^cwe400]

## Media API

`MediaOp` contains exactly three operations: `Transcribe`, `ChatAudio`, and `ChatJson` (`kask/crates/hkask-inference/src/provider.rs:162-172`). String parsing and canonical names are defined at `kask/crates/hkask-inference/src/provider.rs:179-210`.

`ProviderRegistry::execute` resolves the model from parameters or the operation environment variable, accepts only OpenRouter or DeepInfra provider prefixes for selectable operations, validates provider-local model safety, selects exactly one registered provider, checks support, and executes it under `MediaResilience` retry/circuit-breaker control (`kask/crates/hkask-inference/src/provider.rs:19-160,556-615`). `MediaRouter` builds the available providers from `InferenceConfig` and delegates to that registry (`kask/crates/hkask-inference/src/media_router.rs:14-73`).

## Model environment accessors

| API | Environment variable | Evidence |
|---|---|---|
| `resolve_qa_generation_model` | explicit input, then `HKASK_QA_GENERATION_MODEL` | `kask/crates/hkask-inference/src/model_constants.rs:38-82` |
| `classifier_model` | `HKASK_CLASSIFIER_MODEL` | `kask/crates/hkask-inference/src/model_constants.rs:87-91` |
| `decision_model` / `resolve_decision_model` | `HKASK_DECISION_MODEL` | `kask/crates/hkask-inference/src/model_constants.rs:94-121` |
| `embedding_model` | `HKASK_EMBEDDING_MODEL` | `kask/crates/hkask-inference/src/model_constants.rs:126-130` |
| `private_embedding_model` | `HKASK_PRIVATE_EMBEDDING_MODEL` (local `ollama/` or `llama.cpp/` only) | `kask/crates/hkask-inference/src/model_constants.rs:169-176` |
| `private_rerank_model` | `HKASK_PRIVATE_RERANK_MODEL` (local only) | `kask/crates/hkask-inference/src/model_constants.rs:188-195` |
| `private_classifier_model` | `HKASK_PRIVATE_CLASSIFIER_MODEL` (local only) | `kask/crates/hkask-inference/src/model_constants.rs:202-206` |
| `ocr_model` | `HKASK_OCR_MODEL` | `kask/crates/hkask-inference/src/model_constants.rs:211-215` |
| `rerank_model` | `HKASK_RERANK_MODEL` | `kask/crates/hkask-inference/src/model_constants.rs:222-226` |

## Procedures

Use these recipes to wire an MCP server to the inference bridge, choose a model without hidden substitution, and configure strict media routing. The crate exposes port resolvers rather than provider-specific chat clients (`kask/crates/hkask-inference/src/hkask_inference.rs:51-53,220-222,1063-1070`).[^hexagonal]

### Route an MCP server through the lazy inference port

Resolve the inference port once when constructing the server:

```rust
use hkask_inference::resolve_inference_port;

let inference = resolve_inference_port();
```

The result is `Arc<dyn hkask_types::InferencePort>`. It does not connect immediately. Calls retry `InferenceIpcClient::from_env()` (warning once per outage via `BRIDGE_OUTAGE_WARNED`) and use method-specific fallback behavior (`kask/crates/hkask-inference/src/hkask_inference.rs:105-135,220-534`).

```mermaid
flowchart TD
    A[resolve_inference_port] --> B[LazyInferencePort]
    B --> C{Method}
    C -->|generate or embed| D{IPC reachable?}
    D -->|yes| E[InferenceIpcClient]
    D -->|no| F[DirectEmbeddingPort]
    C -->|vision, list models, rerank, decide| G{IPC reachable?}
    G -->|yes| E
    G -->|no| H[Connection error naming HKASK_INFERENCE_SOCKET]
    C -->|media_generate| I[Child-local MediaRouter]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-INF-WIRE
verified_date: 2026-12-28
verified_against: kask/crates/hkask-inference/src/hkask_inference.rs:220-534,556-686
status: VERIFIED
-->

Call the trait method that matches the task. The IPC adapter implements generation, message-preserving generation, vision, embedding (with and without provider identity and dimensions), reranking, decisions, and model listing (`kask/crates/hkask-inference/src/inference_ipc_client.rs:1113-1251`). Every request uses a fresh socket connection and a correlated response ID (`kask/crates/hkask-inference/src/inference_ipc_client.rs:445-530`).

### Surface a missing default model

For chat generation without an explicit override, configure the visible default:

```sh
export HKASK_DEFAULT_MODEL='OpenRouter/vendor/model'
```

In zed-kask this value normally comes from `kask.models.default_model`. It is injected only into children whose catalog allowlist names `HKASK_DEFAULT_MODEL`; in the built-in fleet that is the corpus server (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:58-61`). `InferenceConfig::from_env()` leaves `default_model` empty when the variable is absent (`kask/crates/hkask-inference/src/config.rs:116-145`). The direct generation path then returns `InferenceError::NotConfigured` with instructions to set the setting or pass an explicit model; it does not select a code constant (`kask/crates/hkask-inference/src/hkask_inference.rs:258-285`).

When you do pass an explicit model, pass the complete registry name:

```rust
let result = inference
    .generate_with_model(&prompt, &parameters, Some("OpenRouter/vendor/model"), None)
    .await?;
```

If zed's `LanguageModelRegistry` cannot resolve that override, the bridge returns `InferenceError::Model("model_override '…' not found; no default substitution")` (`kask/crates/kask_bridge/src/inference_chat.rs:709-743,964-967`). Fix the provider/model configuration; do not retry without the override unless using the default model is the intended user-visible behavior.

### Configure the dedicated QA generation model

Choose either an explicit tool model or the dedicated setting/environment binding:

```sh
export HKASK_QA_GENERATION_MODEL='OpenRouter/vendor/qa-model'
```

Resolve it with:

```rust
let model = hkask_inference::model_constants::resolve_qa_generation_model(requested_model)?;
```

An explicit model wins. With neither source, the resolver returns `InferenceError::NotConfigured`; malformed or unqualified names return `InferenceError::Model`. The resolver never uses the chat default or a training base model (`kask/crates/hkask-inference/src/model_constants.rs`).

### Verify generated QA

There is no dedicated QA verification model: an LLM reviewing another
LLM is circular self-authorization, and the rejected `HKASK_QA_VERIFICATION_MODEL`
binding is deleted (`kask/crates/hkask-inference/src/model_constants.rs`).
Generation emits unverified candidates only, and acceptance is decided by the
corpus server's identity-bound external grounding gate at ingestion
(`kask/mcp-servers/hkask-mcp-corpus/src/services/qa_grounding.rs`) —
evidence citations checked against canonical source chunk bytes — never by a
second model call. Reviewed passage/level decisions are supplied to generation
as a required `prepared-qa-adjudication-v2` manifest.

### Add a direct chat or embedding provider

Bridge-routed model support belongs in zed's model registry. To add standalone direct fallback for another OpenAI-compatible provider:

1. Add an `InferenceProviderDescriptor` to `INFERENCE_PROVIDERS` in `kask/crates/hkask-inference/src/openai_compat.rs:163-200`, setting `serves_embeddings` only when the provider has a real OpenAI-compatible embeddings endpoint at a static base URL.
2. Keep the descriptor aligned with zed's registry integration and `InferenceConfig` origins. RunPod has `serves_embeddings = false` because endpoint discovery has no static embeddings URL (`openai_compat.rs:173-181`).
3. If configuration fields are required by other crate features, add them to `InferenceConfig::default` and `InferenceConfig::from_env` together (`kask/crates/hkask-inference/src/config.rs:73-137`).
4. Test an explicit provider-qualified model, a missing credential, and an unknown prefix. `embedding_provider_descriptor` accepts only a recognized prefix with `serves_embeddings = true`, and `DirectEmbeddingPort::try_new` requires the credential (`kask/crates/hkask-inference/src/hkask_inference.rs:643-686`).

`ProviderId` needs a new variant only if the shared configuration must represent that provider. Its public behavior is the `as_str()` match (`kask/crates/hkask-inference/src/config.rs:38-65`); dispatch parsing remains in the direct-provider table or media registry.

```mermaid
flowchart TD
    A[Add zed registry support] --> B[Add direct provider descriptor]
    B --> C[Add config fields only if consumed]
    C --> D[Add ProviderId variant only if represented in config]
    D --> E[Test explicit model, missing key, unknown prefix]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-INF-PROVIDER
verified_date: 2026-12-28
verified_against: kask/crates/hkask-inference/src/config.rs:38-166; kask/crates/hkask-inference/src/openai_compat.rs:137-248; kask/crates/hkask-inference/src/hkask_inference.rs:588-686; kask/crates/kask_bridge/src/inference_chat.rs:709-743,964-967
status: VERIFIED
-->

### Configure strict media routing

This section describes the **shared inference library**, not the media MCP tool
inventory. Both the shared library and the research-curation media MCP server
have retired creative image/video/TTS generation; the media server retains
`HKASK_MEDIA_STT_MODEL` for transcription/passes and `HKASK_MEDIA_VISION_MODEL`
for source analysis. See the [media server reference](../../reference/mcp-servers/media.md)
for that boundary.

For a direct shared-library consumer's selectable media operations, provide a
full model name either in `MediaGenerateParams.model` or that consumer's
operation environment. The shared library routes exactly three media operations —
`MediaOp::from_str` refuses any other op string with `unknown media op` before a
provider is contacted (`kask/crates/hkask-inference/src/provider.rs:179-189`):

| Operations | Environment setting |
|---|---|
| `transcribe`, `chat_audio`, `chat_json` | `HKASK_MEDIA_STT_MODEL` |

The mapping is implemented by `MediaOp::model_env` (`kask/crates/hkask-inference/src/provider.rs:191-199`). Use `OpenRouter/<provider-local-model>` or `DeepInfra/<provider-local-model>`. `ProviderRegistry::execute` validates the identifier, selects exactly one registered provider, strips only the provider prefix, verifies operation support, and returns that provider's error unchanged (`kask/crates/hkask-inference/src/provider.rs:556-615`). A missing provider credential returns `InferenceError::NotConfigured` naming the required key (`kask/crates/hkask-inference/src/provider.rs:591-596`).

### Resolve zed-side worktree capability

Use the dedicated resolver only when the server needs worktree thread spawning:

```rust
let worktrees = hkask_inference::resolve_worktree_spawn_port().await;
```

This resolver connects during resolution. If the bridge is absent, its stub returns `InferenceError::Connection` naming the missing socket; there is no direct HTTP fallback (`kask/crates/hkask-inference/src/hkask_inference.rs:1063-1070`).

## Design rationale

`hkask-inference` gives MCP server processes one inference-facing boundary while keeping zed's `LanguageModelRegistry` as the primary model authority. Callers depend on `hkask_types` traits while the active adapter can be the bridge, direct HTTP, or an explicit unavailable stub.[^hexagonal]

### Why the bridge is primary

MCP children receive `HKASK_INFERENCE_SOCKET` and send newline-delimited JSON requests to the zed process. `InferenceIpcClient` opens a fresh Unix-socket connection for every request, correlates request and response IDs, and separates transport errors from typed inference outcomes (`kask/crates/hkask-inference/src/inference_ipc_client.rs:10-48,386-391,445-530`). The fresh-connection design permits concurrent requests instead of serializing them behind one stream lock.

An explicit model override is resolved through `LanguageModelRegistry`; if it cannot be resolved, the bridge warns and returns no model rather than substituting the default (`kask/crates/kask_bridge/src/inference_chat.rs:709-743,964-967`).

```mermaid
sequenceDiagram
    participant Child as MCP child
    participant Lazy as LazyInferencePort
    participant IPC as InferenceIpcClient
    participant Zed as LanguageModelRegistry

    Child->>Lazy: generate_with_model(request, override)
    Lazy->>IPC: from_env()
    alt socket reachable
        IPC->>Zed: newline-delimited InferenceRequest
        alt explicit override resolves
            Zed-->>IPC: InferenceOutcome::Result
            IPC-->>Child: InferenceResult
        else explicit override missing
            Zed-->>IPC: InferenceOutcome::Error(Model)
            IPC-->>Child: InferenceError::Model
        end
    else socket unavailable
        Lazy->>Lazy: resolve direct provider from visible model
        Lazy-->>Child: direct result or typed configuration/connection error
    end
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-INF-004
verified_date: 2026-12-28
verified_against: kask/crates/hkask-inference/src/hkask_inference.rs:324-401; kask/crates/hkask-inference/src/inference_ipc_client.rs:423-530; kask/crates/kask_bridge/src/inference_chat.rs:709-743,964-967
status: VERIFIED
-->

### Why inference resolution is lazy

`resolve_inference_port()` returns a `LazyInferencePort` synchronously without connecting at construction time (`kask/crates/hkask-inference/src/hkask_inference.rs:220-222`). Each chat, vision, embedding, model-list, rerank, or decision call retries `InferenceIpcClient::from_env()` via `bridge_client_or_warn()` (`kask/crates/hkask-inference/src/hkask_inference.rs:112-135,247-513`). Fallbacks are capability-specific: chat and embeddings can use `DirectEmbeddingPort` (`:252-285,324-458,643-686`); vision, model listing, reranking, and Decisions API calls require the bridge (`:297-322,460-513`); `media_generate` uses a child-local `MediaRouter` (`:233-240,515-533`); worktree creation connects once and returns a socket-named stub when unreachable (`:1063-1070`).

```mermaid
flowchart TD
    A[InferencePort call] --> B{Capability}
    B -->|chat or embedding| C{IPC reachable?}
    C -->|yes| D[zed bridge]
    C -->|no| E[DirectEmbeddingPort]
    B -->|vision, list models, rerank, decide| F{IPC reachable?}
    F -->|yes| D
    F -->|no| G[Socket-named Connection error]
    B -->|media_generate| H[Child-local MediaRouter]
    H --> I[Exactly one selected media provider]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-INF-005
verified_date: 2026-12-28
verified_against: kask/crates/hkask-inference/src/hkask_inference.rs:220-534,643-686; kask/crates/hkask-inference/src/media_router.rs:10-73; kask/crates/hkask-inference/src/provider.rs:556-615
status: VERIFIED
-->

### Why missing models remain typed, `ProviderId` is small, and response reads are bounded

1. Missing models stay typed (`NotConfigured` vs `Model` vs `Connection`) across direct chat (`hkask_inference.rs:258-285,588-641`), bridge overrides (`inference_chat.rs:709-743,964-967`), and dedicated QA/decision resolvers (`model_constants.rs:38-82,111-121`).
2. `ProviderId` stays a 3-variant serialized identifier (`config.rs:38-65`); chat/embedding routing lives in `INFERENCE_PROVIDERS` (`openai_compat.rs:163-200,243-248`), and media routing in `ProviderRegistry::execute` (`provider.rs:162-199,556-615`) with 3-attempt transient retry and a 60 s per-provider circuit breaker (`provider.rs:19-160`).
3. IPC responses are single newline-terminated lines capped at 16 MiB (`kask/crates/hkask-ipc-wire/src/inference_ipc.rs:66-73`; `inference_ipc_client.rs:182-235,272-298`), bounding memory growth from a broken peer.[^cwe400]

## See also

- [hkask-types reference](../hkask-types/reference.md)

---

[^hexagonal]: Cockburn, A. (2005). *Hexagonal Architecture.* <https://alistair.cockburn.us/hexagonal-architecture/>.
[^cwe400]: MITRE. (n.d.). *CWE-400: Uncontrolled Resource Consumption.* <https://cwe.mitre.org/data/definitions/400.html>.
