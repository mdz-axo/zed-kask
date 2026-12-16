---
title: "hkask-inference — Explanation: Bridge-First Inference and Visible Failure"
audience: [architects, developers]
last_updated: 2026-12-16
version: "3.1.0"
status: "Active"
domain: "Inference"
mds_categories: [trust, curation]
---

# hkask-inference — Explanation: Bridge-First Inference and Visible Failure

`hkask-inference` gives MCP server processes one inference-facing boundary while keeping zed's `LanguageModelRegistry` as the primary model authority. The crate supplies the lazy inference port, the Unix-socket client, direct chat/embedding fallback, child-local media routing, and bridge-only tool/worktree ports (`kask/crates/hkask-inference/src/hkask_inference.rs:3-20`, `kask/crates/hkask-inference/src/hkask_inference.rs:101-110`, `kask/crates/hkask-inference/src/hkask_inference.rs:1001-1064`). This is a ports-and-adapters boundary: callers depend on `hkask_types` traits while the active adapter can be the bridge, direct HTTP, or an explicit unavailable stub.[^hexagonal]

## Why the bridge is primary

MCP children receive `HKASK_INFERENCE_SOCKET` and send newline-delimited JSON requests to the zed process. `InferenceIpcClient` opens a fresh Unix-socket connection for every request, correlates request and response IDs, and separates transport errors from typed inference outcomes (`kask/crates/hkask-inference/src/inference_ipc_client.rs:10-48`, `kask/crates/hkask-inference/src/inference_ipc_client.rs:299-313`, `kask/crates/hkask-inference/src/inference_ipc_client.rs:351-422`). The fresh-connection design permits concurrent requests instead of serializing them behind one stream lock (`kask/crates/hkask-inference/src/inference_ipc_client.rs:16-28`, `kask/crates/hkask-inference/src/inference_ipc_client.rs:351-382`).

The bridge keeps model lookup in zed. An explicit model override is resolved through `LanguageModelRegistry`; if it cannot be resolved, the bridge warns and returns no model rather than substituting the default (`kask/crates/kask_bridge/src/inference_chat.rs:708-742`). The completion path converts that miss into `InferenceError::Model("model_override '…' not found; no default substitution")` (`kask/crates/kask_bridge/src/inference_chat.rs:926-944`). This typed failure matters most for vision: substituting a text default can discard image input and make a configuration mistake look like a provider outage.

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
verified_date: 2026-12-09
verified_against: kask/crates/hkask-inference/src/hkask_inference.rs:219-291; kask/crates/hkask-inference/src/inference_ipc_client.rs:351-450; kask/crates/kask_bridge/src/inference_chat.rs:708-742,926-944
status: VERIFIED
-->

## Why inference resolution is lazy

`resolve_inference_port()` returns a `LazyInferencePort` without connecting at construction time (`kask/crates/hkask-inference/src/hkask_inference.rs:101-110`). Each chat, vision, embedding, model-list, or rerank call retries `InferenceIpcClient::from_env()` (`kask/crates/hkask-inference/src/hkask_inference.rs:219-259`, `kask/crates/hkask-inference/src/hkask_inference.rs:261-291`, `kask/crates/hkask-inference/src/hkask_inference.rs:291-396`). A child that starts before the socket therefore begins using the bridge as soon as it becomes reachable; it does not preserve a startup-time failure forever.

Fallbacks are deliberately capability-specific:

- Chat and embeddings can use `DirectEmbeddingPort`, whose provider is selected from the per-call or configured model prefix (`kask/crates/hkask-inference/src/hkask_inference.rs:151-175`, `kask/crates/hkask-inference/src/hkask_inference.rs:305-356`, `kask/crates/hkask-inference/src/hkask_inference.rs:442-497,568-614`).
- Vision, model listing, and reranking require the bridge and return socket-named `Connection` errors when it is absent (`kask/crates/hkask-inference/src/hkask_inference.rs:188-217`, `kask/crates/hkask-inference/src/hkask_inference.rs:358-396`).
- Media generation is always child-local because its API keys are injected into the child process. `LazyInferencePort::media_generate` uses a process-local `MediaRouter`, not the IPC client (`kask/crates/hkask-inference/src/hkask_inference.rs:110-123`, `kask/crates/hkask-inference/src/hkask_inference.rs:398-417`).
- Tool dispatch and worktree creation are zed-side capabilities. Their resolvers connect once and return socket-named unavailable stubs when the bridge cannot be reached (`kask/crates/hkask-inference/src/hkask_inference.rs:1001-1064`).

```mermaid
flowchart TD
    A[InferencePort call] --> B{Capability}
    B -->|chat or embedding| C{IPC reachable?}
    C -->|yes| D[zed bridge]
    C -->|no| E[DirectEmbeddingPort]
    B -->|vision, list models, rerank| F{IPC reachable?}
    F -->|yes| D
    F -->|no| G[Socket-named Connection error]
    B -->|media_generate| H[Child-local MediaRouter]
    H --> I[Exactly one selected media provider]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-INF-005
verified_date: 2026-12-09
verified_against: kask/crates/hkask-inference/src/hkask_inference.rs:179-417,442-497; kask/crates/hkask-inference/src/media_router.rs:9-72; kask/crates/hkask-inference/src/provider.rs:218-252
status: VERIFIED
-->

## Why missing models remain typed

The implementation does not collapse every model problem into one fallback:

1. If a direct chat call has neither an explicit model nor a non-empty `HKASK_DEFAULT_MODEL`, it returns `InferenceError::NotConfigured` naming `kask.models.default_model` and the environment binding (`kask/crates/hkask-inference/src/hkask_inference.rs:151-175`, `kask/crates/hkask-inference/src/hkask_inference.rs:682-694`).
2. If an explicit bridge override is not present in zed's registry, the zed-side adapter returns `InferenceError::Model`; it does not run the default model (`kask/crates/kask_bridge/src/inference_chat.rs:708-742`, `kask/crates/kask_bridge/src/inference_chat.rs:926-944`).
3. The dedicated QA model resolver similarly distinguishes absent configuration (`NotConfigured`) from malformed provider-qualified identifiers (`Model`) and never consults the chat or training model (`kask/crates/hkask-inference/src/model_constants.rs:25-75`).
4. A missing or unrecognized direct provider path becomes a typed connection/configuration error naming the model or credential requirement (`kask/crates/hkask-inference/src/hkask_inference.rs:151-175`, `kask/crates/hkask-inference/src/hkask_inference.rs:305-321`).

This preserves the operator's ability to tell “no model selected,” “selected model does not exist,” and “selected provider cannot be reached” apart.

## Why `ProviderId` is small

`ProviderId` is a serialized identifier with three variants and one public method, `as_str()` (`kask/crates/hkask-inference/src/config.rs:38-71`). It is not the model parser. Chat/embedding fallback routing resolves prefixes against the canonical `INFERENCE_PROVIDERS` table (`kask/crates/hkask-inference/src/openai_compat.rs:163-200`), and embedding admission filters it through `embedding_provider_descriptor` (`openai_compat.rs:240-248`). Media routing parses a `MediaOp` and resolves a provider-qualified model inside `ProviderRegistry::execute` (`kask/crates/hkask-inference/src/provider.rs:25-50`, `:198-243`). Keeping those decisions at their dispatch boundaries avoids turning a display/serialization enum into a second routing registry.

Media selection is strict: selectable operations require `OpenRouter/<model>` or `DeepInfra/<model>`, provider-local identifiers are URL-safety checked, exactly one matching provider may execute, and provider errors return unchanged (`kask/crates/hkask-inference/src/provider.rs:182-204`, `kask/crates/hkask-inference/src/provider.rs:218-252`). No cross-provider retry occurs. Transient `Timeout`/`Connection`/`Overloaded` failures are retried up to 3 attempts with bounded jittered backoff, and a per-provider circuit breaker opens after 3 consecutive failures for 60 s with one half-open probe (`kask/crates/hkask-inference/src/provider.rs:19-200`); permanent `Auth`/`NotConfigured`/`Model`/`VisionUnsupported` failures are neither retried nor counted toward the breaker.

## Why response reads are bounded

A response is one newline-terminated line capped at 16 MiB; a missing newline is treated as truncation or overflow (`kask/crates/hkask-inference/src/inference_ipc_client.rs:68-74`, `kask/crates/hkask-inference/src/inference_ipc_client.rs:201-237`). This bounds memory growth from an untrusted or broken peer, addressing uncontrolled resource consumption.[^cwe400] The read deadline is the larger of the published server timeout plus 30 seconds and the per-request `timeout_hint_secs` plus 30 seconds; unset, zero, or malformed timeout configuration uses a 600-second fallback, and malformed values are warned with their value (`kask/crates/hkask-inference/src/inference_ipc_client.rs:182-249`).

## See also

- [Reference: current API surface and procedures](./reference.md)
- [hkask-types reference](../hkask-types/reference.md)

---

[^hexagonal]: Cockburn, A. (2005). *Hexagonal Architecture.* <https://alistair.cockburn.us/hexagonal-architecture/>.
[^cwe400]: MITRE. (n.d.). *CWE-400: Uncontrolled Resource Consumption.* <https://cwe.mitre.org/data/definitions/400.html>.
