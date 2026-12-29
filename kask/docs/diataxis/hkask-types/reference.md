---
title: "hkask-types — Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-29
version: "2.8.0"
status: "Active"
domain: "Foundation"
mds_categories: [domain, trust]
---

# hkask-types — Reference

`hkask-types` defines shared value types, identifiers, ports, paths, and
cross-process contracts (the wire envelopes live in `hkask-ipc-wire`). The crate forbids unsafe
code at `kask/crates/hkask-types/src/hkask_types.rs:1` and follows the ports and
adapters pattern.[^hexagonal] Its generic identifiers use Rust's newtype discipline
to prevent cross-domain identifier confusion.[^newtype]

| Topic | Section |
| --- | --- |
| Crate module inventory | [Module inventory](#module-inventory) |
| Foundation value/utility modules | [Foundation modules](#foundation-modules) |
| Shared cross-process invariants | [Shared invariant modules](#shared-invariant-modules) |
| Hexagonal port traits (`InferencePort`, `MemoryPort`, `WorktreeSpawnPort`) | [Port surface](#port-surface) |
| Regulation records, spans, and sink | [Event and Regulation surface](#event-and-regulation-surface) |
| Newline-delimited JSON IPC protocol | [Inference IPC surface](#inference-ipc-surface) |
| Data/artifact roots and `Id<T>`/`WebID` | [Filesystem path model](#filesystem-path-model) · [Identifier model](#identifier-model) |
| Adding paths, ports, IPC/events, or invariants | [Procedures](#procedures) |

## Module inventory

The crate root is authoritative at
`kask/crates/hkask-types/src/hkask_types.rs:6-49`.

```mermaid
classDiagram
    class hkask_types
    class agent_paths
    class block_provenance
    class closed_vocab
    class corpus
    class curator
    class document
    class error
    class event
    class hashing
    class hmem_ontology
    class id
    class ifc
    class json_extract
    class net_guard
    class kanban_status
    class maybe_string
    class model_names
    class ocr_health
    class regulation
    class render_probe
    class secret
    class similarity
    class server_env
    class template
    class ports
    class process_global
    class time
    class tool_response
    class tool_schema
    class sql_impls
    class visibility
    hkask_types o-- agent_paths
    hkask_types o-- block_provenance
    hkask_types o-- closed_vocab
    hkask_types o-- corpus
    hkask_types o-- curator
    hkask_types o-- document
    hkask_types o-- error
    hkask_types o-- event
    hkask_types o-- hashing
    hkask_types o-- hmem_ontology
    hkask_types o-- id
    hkask_types o-- ifc
    hkask_types o-- json_extract
    hkask_types o-- net_guard
    hkask_types o-- kanban_status
    hkask_types o-- maybe_string
    hkask_types o-- model_names
    hkask_types o-- ocr_health
    hkask_types o-- regulation
    hkask_types o-- render_probe
    hkask_types o-- secret
    hkask_types o-- similarity
    hkask_types o-- server_env
    hkask_types o-- template
    hkask_types o-- ports
    hkask_types o-- process_global
    hkask_types o-- time
    hkask_types o-- tool_response
    hkask_types o-- tool_schema
    hkask_types o-- sql_impls
    hkask_types o-- visibility
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-TYPES-004
verified_date: 2026-12-28
verified_against: kask/crates/hkask-types/src/hkask_types.rs:6-49
status: VERIFIED
-->

`error`, `hmem_ontology`, and `kanban_status` are crate-private modules whose common
items are re-exported; `sql_impls` is feature-gated
(`kask/crates/hkask-types/src/hkask_types.rs:13,17,22,47-48,53-84`).

## Foundation modules

| Module | Principal surface | Evidence |
|---|---|---|
| `agent_paths` | internal-data and user-artifact roots, relative layout helpers, name sanitation | `kask/crates/hkask-types/src/agent_paths.rs:12-26,63-265` |
| `block_provenance` | `BlockProvenance` — server-authoritative widget-dispatch provenance wire contract | `kask/crates/hkask-types/src/block_provenance.rs:1-30,33` |
| `closed_vocab` | `normalize_closed_vocab` — canonical emission-noise normalizer for closed MCP vocabularies | `kask/crates/hkask-types/src/closed_vocab.rs:1-40` |
| `corpus` | `ExpertiseLevel`, `ChunkOntology`, `TaggedChunk` | `kask/crates/hkask-types/src/corpus.rs:60-326` |
| `curator` | escalation severity, directives, schema evolution, threshold config | `kask/crates/hkask-types/src/curator.rs:20-229` |
| `document` | `DocStructure`, `Page`, `Block` | `kask/crates/hkask-types/src/document.rs:21-98` |
| `error` | `DatabaseErrorKind`, `DbError`, `InfrastructureError`, `McpErrorKind`, `NotFound` | `kask/crates/hkask-types/src/error.rs:26-74,116-203,231-318` |
| `hashing` | `sha256_bytes`, `sha256_file` hex digest helpers | `kask/crates/hkask-types/src/hashing.rs:1-35` |
| `hmem_ontology` | `HMemOntology` | `kask/crates/hkask-types/src/hmem_ontology.rs:35-75` |
| `id` | sealed `Id<T>` aliases and `WebID` | `kask/crates/hkask-types/src/id/core.rs:8-178`; `kask/crates/hkask-types/src/id/webid.rs:9-107` |
| `ifc` | information-flow labels, marks, 2D sensitivity, per-sink rollout modes, cross-sink `DenialLedger`, and provenance-carrying values | `kask/crates/hkask-types/src/ifc.rs` |
| `json_extract` | balanced JSON extraction from model output; property tests and Kani proofs (2026-09-16) cover the extraction core | `kask/crates/hkask-types/src/json_extract.rs:47,187-269` |
| `kanban_status` / `kanban_wire` / `media_wire` / `nostr_wire` | task lifecycle and server/tool wire constants for panels | `kask/crates/hkask-types/src/kanban_status.rs:11-71`; `kask/crates/hkask-ipc-wire/src/kanban_wire.rs:17-36`; `kask/crates/hkask-ipc-wire/src/media_wire.rs:1-15`; `kask/crates/hkask-ipc-wire/src/nostr_wire.rs:1-45` |
| `maybe_string` | numeric-string-tolerant serde deserializers for `Option<u64>`, `Option<u32>`, `Option<f64>` | `kask/crates/hkask-types/src/maybe_string.rs:20,47,74` |
| `model_names` | `strip_provider_prefix` and provider-qualified model-name helpers | `kask/crates/hkask-types/src/model_names.rs:1-40` |
| `net_guard` | canonical SSRF classification (IPv4/IPv6/hostname, IPv4-mapped/NAT64/6to4, NAT64 local-use and Teredo fail-closed, public-FQDN-only host admission) shared by every network-reaching server; `relay_url_key` canonicalizes relay identity and returns `None` for uncanonicalizable tunneled forms (`kask/crates/hkask-types/src/net_guard.rs:17-40`, `:198-232`, `:277-291`) | `kask/crates/hkask-types/src/net_guard.rs` |
| `render_probe` | widget re-ask probe request/response contracts | `kask/crates/hkask-types/src/render_probe.rs` |
| `similarity` | cosine-similarity primitives | `kask/crates/hkask-types/src/similarity.rs` |
| `secret` | `SecretRef` — declarative env/keychain secret-source reference | `kask/crates/hkask-types/src/secret.rs:14-35` |
| `template` | `LLMParameters` | `kask/crates/hkask-types/src/template.rs:14-85` |
| `time` | RFC 3339 timestamp helpers | `kask/crates/hkask-types/src/time.rs:18-20` |
| `tool_response` | tool envelopes, parsing, error classification, display hints | `kask/crates/hkask-types/src/tool_response.rs:30-196` |
| `tool_schema` | `AnyJsonValue` JSON-text wire codec, native object-map codec, boolean-schema inspection, and closed-vocabulary enum helpers | `kask/crates/hkask-types/src/tool_schema.rs` (`AnyJsonValue`, `json_text_schema`, `deserialize_json_text_object`, `string_enum`, `optional_string_enum`, `optional_string_enum_list`) |
| `visibility` | visibility, access control, confidence, and `InferenceProvenance` | `kask/crates/hkask-types/src/visibility.rs:34-269` |

## Shared invariant modules

| Module | Contract | Evidence |
|---|---|---|
| `ocr_health` | bounded `OcrHealthSnapshot` and canonical health-file path | `kask/crates/hkask-types/src/ocr_health.rs:11-71` |
| `server_env` | canonical MCP child environment wrapper | `kask/crates/hkask-types/src/server_env.rs:19-52` |
| `process_global` | re-settable clone-out-of-lock, poison-recovering hook slot | `kask/crates/hkask-types/src/process_global.rs:35-77` |

## Port surface

The `ports` module re-exports the current port and companion types at
`kask/crates/hkask-types/src/ports.rs:7-26`; the crate root re-exports the module at
`kask/crates/hkask-types/src/hkask_types.rs:84`.

```mermaid
classDiagram
    class InferencePort {
        <<interface>>
        +generate()
        +generate_with_model()
        +generate_with_messages()
        +generate_stream_with_messages()
        +generate_n()
        +generate_stream()
        +generate_stream_with_model()
        +generate_vision()
        +embed()
        +embed_with_identity()
        +embed_with_dimensions()
        +rerank()
        +decide()
        +list_models()
        +list_vision_models()
        +media_generate()
    }
    class WorktreeSpawnPort {
        <<interface>>
        +create_worktree_thread()
    }
    class MemoryPort {
        <<interface>>
        +ingest_turn()
        +store_private_memory()
        +recall_context()
        +recall_thread()
    }
    class RegulationSink {
        <<interface>>
        +persist()
        +persist_if_absent()
    }
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-TYPES-006
verified_date: 2026-12-28
verified_against: kask/crates/hkask-types/src/ports/inference_port.rs:101-404; kask/crates/hkask-types/src/ports/memory_port.rs:100-160; kask/crates/hkask-types/src/event.rs:532-541
status: VERIFIED
-->

| Cluster | Types | Evidence |
|---|---|---|
| Inference values | `ChatMessage`, `InferenceError`, `InferenceUsage` (with the `reported` flag), `ChatToolDefinition`, `ChatToolFunction`, `StructuredToolCall`, `InferenceResult`, `InferenceStreamChunk` | `kask/crates/hkask-types/src/ports/inference_types.rs:15-156` |
| Inference port | `DecisionFuture`, `EmbedFuture`, `EmbedWithIdentityFuture`, `InferenceFuture`, `MediaFuture`, `PortFuture`, `RerankFuture`, `MediaGenerateParams`, `ModelEntry`, `InferencePort` | `kask/crates/hkask-types/src/ports/inference_port.rs:16-95,114-404` |
| Worktree port | `WorktreeSpawnPort` | `kask/crates/hkask-types/src/ports/inference_port.rs:101-112` |
| Memory | `TurnRecord`, `MemorySnippet`, `MemoryError`, `MemoryFuture`, `MemoryPort` (including `store_private_memory`); the obsolete goal-event wire type/re-export is removed | `kask/crates/hkask-types/src/ports/memory_port.rs:27-160` (current goal custody is the separate canonical pact and host drainer, not this turn port) |
| Embedding & decisions | `DecisionAnswer`, `DecisionBatch`, `DecisionLevelProbability`, `DecisionQuestion`, `EmbeddingBatch`, `EmbeddingGenerationError`, `RerankBatch`, `RerankScoreEntry` | `kask/crates/hkask-types/src/ports/embedding.rs` |
| Consolidation | `ConsolidationOutcome` (`deleted_count`, `failed_count`) | `kask/crates/hkask-types/src/ports/regulation.rs::ConsolidationOutcome` |

## Event and Regulation surface

| Type | Contract | Evidence |
|---|---|---|
| `RegulationRecord` | observer, span, phase, observation, optional regulation/outcome, parent, visibility | `kask/crates/hkask-types/src/event.rs:16-28` |
| `SpanNamespace` | validated namespace wrapper | `kask/crates/hkask-types/src/event.rs:65` |
| `SpanCategory` | Cybernetics, Curation, Inference, Memory, Skill, Unknown | `kask/crates/hkask-types/src/event.rs:260-280` |
| `Span` | validated namespace plus full path | `kask/crates/hkask-types/src/event.rs:358-398` |
| `SpanKind` | canonical reusable event pairs, including inference transition/recovery | `kask/crates/hkask-types/src/event.rs:405-449` |
| `CyclePhase` | Sense, Compute, Compare, Act | `kask/crates/hkask-types/src/event.rs:492-497` |
| `RegulationSink` | persistence and source-ID dedup port | `kask/crates/hkask-types/src/event.rs:532-541` |
| `LedgerHealth`, `RegulationHealth`, `RegulationSpan` | Regulation measurements and typed namespace source | `kask/crates/hkask-types/src/regulation.rs:25-155` |

## Inference IPC surface

The protocol is newline-delimited JSON between MCP child processes and the Zed
inference bridge (`kask/crates/hkask-ipc-wire/src/inference_ipc.rs:1-47`).

```mermaid
sequenceDiagram
    participant Child as MCP child
    participant Request as InferenceRequest
    participant Zed as Zed inference bridge
    participant Response as InferenceResponse
    Child->>Request: id + method + params
    Request->>Zed: one JSON line
    Zed->>Response: same id + outcome
    Response-->>Child: one JSON line
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-TYPES-010
verified_date: 2026-12-28
verified_against: kask/crates/hkask-ipc-wire/src/inference_ipc.rs:1-47,114-517
status: VERIFIED
-->

| Surface | Current members | Evidence |
|---|---|---|
| Environment & grants | `INFERENCE_SOCKET_ENV`, `MAX_IPC_LINE_BYTES`, `LINE_TOO_LONG`, `TOOL_GRANT_ENV`, `NOSTR_SIGN_GRANT`, `WALLET_DB_UNLOCK_GRANT`, `WALLET_SPEND_APPROVE_GRANT`, `NOSTR_ZAP_SIGN_GRANT`, `INFERENCE_TIMEOUT_ENV` | `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:61-110` |
| Request envelope | `InferenceRequest { id, method, params }` | `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:114-121` |
| Methods (28) | Generate, GenerateWithModel, GenerateWithMessages, GenerateVision, Embed, ListModels, CreateWorktreeThread, Rerank, Decision, SignNostrNote, SignBlossomUpload, SignNostrZapRequest, SignNostrNutzap, SignNostrReaction, SignNostrDeletion, SignNostrReply, SignNostrRepost, SignNostrFollows, SignNostrArticle, SignNostrProfile, SignNostrHighlight, SignNostrGitNip34, SignNostrKanban, SignNostrWon, SignNostrList, WalletSpendApprove, WalletNwcQuery, WalletToolCall | `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:126-262` |
| Parameters | prompts/messages/images/model/tools, embedding (model, texts, and the MRL `embed_dimensions` width), worktree, rerank, decision, Nostr/Blossom signing, and wallet fields | `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:266-420` |
| Response envelope | `InferenceResponse { id, outcome }` | `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:424-430` |
| Outcomes (11) | Result, Embeddings, ModelList, WorktreeThread, RerankScores, DecisionAnswers, NostrSignedEvent, WalletSpendApproved, WalletNwcResult, WalletToolResult, Error | `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:435-510` |
| Auxiliary payloads | `RerankScoreEntry` (`kask/crates/hkask-types/src/ports/embedding.rs:6-12`), `ModelListEntry`, `WorktreeThreadInfo`, `InferenceErrorPayload` (`inference_ipc.rs:520-552`) | `kask/crates/hkask-types/src/ports/embedding.rs`; `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:520-552` |

There are no batch companion envelopes in the current IPC surface. Multi-text
embedding and multi-document reranking are fields on `InferenceParams`, preserving
one correlation identity per request
(`kask/crates/hkask-ipc-wire/src/inference_ipc.rs:276,320`).

## Filesystem path model

```mermaid
flowchart TD
    D[resolve_data_dir] --> A[agents]
    D --> M[mcp]
    D --> S[skills]
    D --> T[threads]
    U[resolve_artifacts_dir] --> V[visible server artifact directories]
    A --> AD[agent_dir and agent_db]
    M --> MD[mcp_server_db and mcp_server_subdir]
    V --> MA[mcp_artifacts_subdir]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-TYPES-005
verified_date: 2026-12-09
verified_against: kask/crates/hkask-types/src/agent_paths.rs:12-26,42-46,63-265
status: VERIFIED
-->

`resolve_data_dir` and `resolve_artifacts_dir` are the two root regulators;
relative layout helpers compose beneath them
(`kask/crates/hkask-types/src/agent_paths.rs:63-265`). User-controlled segments
pass through `sanitize_name` at
`kask/crates/hkask-types/src/agent_paths.rs:238-265`.

## Identifier model

`Id<T: IdKind>` is a sealed phantom-generic newtype
(`kask/crates/hkask-types/src/id/core.rs:8-36`). Current aliases are declared at
`kask/crates/hkask-types/src/id/core.rs:170-178`. `WebID` supplies the stable
agent identity and deterministic `for_agent_name` derivation
(`kask/crates/hkask-types/src/id/webid.rs:9-64`).

## Procedures

Use these procedures when several kask crates must share a path, port, wire envelope,
resource limit, health snapshot, child-process environment, or process-global hook
without depending on one another's implementations. They apply the
ports and adapters pattern at the workspace boundary.[^hexagonal]

### Choose the smallest owning surface

| Need | Extend | Current examples |
|---|---|---|
| Relative data/artifact path | `agent_paths` | `kask/crates/hkask-types/src/agent_paths.rs:157-235` |
| Infrastructure behavior contract | `ports` | `kask/crates/hkask-types/src/ports.rs:7-23` |
| Parent/child inference wire shape | `inference_ipc` | `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:77-298` |
| Regulation event shape | `event` / `regulation` | `kask/crates/hkask-types/src/event.rs:15-28,258-515` |
| Closed vocabulary normalization | `closed_vocab` | `kask/crates/hkask-types/src/closed_vocab.rs:1-40` |
| Cross-process OCR health | `ocr_health` | `kask/crates/hkask-types/src/ocr_health.rs:11-71` |
| Canonical MCP child environment | `server_env` | `kask/crates/hkask-types/src/server_env.rs:19-52` |
| Re-settable cross-crate hook | `process_global` | `kask/crates/hkask-types/src/process_global.rs:35-77` |

Do not create a generic companion type merely because one operation accepts
multiple values. Add a type only when it carries an independent invariant or wire
identity.

### Procedure A: Add a path helper

```mermaid
flowchart TD
    A[Choose internal-data or user-artifact root] --> B[Compose existing class directories]
    B --> C[Sanitize user-controlled segments]
    C --> D[Return relative PathBuf]
    D --> E[Resolve through the matching root helper]
    E --> F[Pin layout and hostile-name behavior]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-TYPES-002
verified_date: 2026-12-09
verified_against: kask/crates/hkask-types/src/agent_paths.rs:12-26,63-154,157-235,238-265,312-443
status: VERIFIED
-->

1. Choose internal app data (`resolve_data_dir`) or visible user artifacts
   (`resolve_artifacts_dir`) at
   `kask/crates/hkask-types/src/agent_paths.rs:63-154`.
2. Reuse the existing class layout and helpers at
   `kask/crates/hkask-types/src/agent_paths.rs:157-235`.
3. Pass every user-controlled path segment through `sanitize_name`
   (`kask/crates/hkask-types/src/agent_paths.rs:238-265`).
4. Return a relative `PathBuf`; let the caller resolve it through
   `resolve_under_data_dir` or `resolve_under_artifacts_dir`.
5. Add a layout test alongside the current tests at
   `kask/crates/hkask-types/src/agent_paths.rs:312-443`.

### Procedure B: Add or extend a port

```mermaid
flowchart TD
    A[Define a Send + Sync trait in ports] --> B[Use named boxed future aliases when needed]
    B --> C[Re-export through ports.rs]
    C --> D[Implement in a downstream adapter]
    D --> E[Wire at the composition root]
    E --> F[Test object safety, delegation, and surfaced degradation]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-TYPES-003
verified_date: 2026-12-28
verified_against: kask/crates/hkask-types/src/ports.rs:7-26; kask/crates/hkask-types/src/ports/inference_port.rs:16-55,101-404; kask/crates/hkask-types/src/ports/memory_port.rs:87,100-160; kask/crates/hkask-types/src/hkask_types.rs:84
status: VERIFIED
-->

1. Put the trait in the appropriate `ports/` module. Current public traits are
   `WorktreeSpawnPort`, `InferencePort`, and `MemoryPort`
   (`kask/crates/hkask-types/src/ports/inference_port.rs:101-404`;
   `kask/crates/hkask-types/src/ports/memory_port.rs:100-160`).
2. Use explicit `Pin<Box<dyn Future + Send>>` or a named alias when the trait must
   remain object-safe. Current public aliases are `EmbedFuture`,
   `EmbedWithIdentityFuture`, `MediaFuture`, `RerankFuture`, `DecisionFuture`,
   `InferenceFuture`, `PortFuture`, and `MemoryFuture`
   (`kask/crates/hkask-types/src/ports/inference_port.rs:16-55`;
   `kask/crates/hkask-types/src/ports/memory_port.rs:87`).
3. Re-export through `kask/crates/hkask-types/src/ports.rs:7-26`; the crate root
   already re-exports `ports::*` at
   `kask/crates/hkask-types/src/hkask_types.rs:84`.
4. Implement the port in the crate that owns the concrete backend and wire that
   adapter in the composition root.
5. Test object safety, delegation, and the unavailable path. Degradation must be
   surfaced as an error or explicit status, not disguised as successful empty data.

### Procedure C: Change an IPC or event contract

1. Update both sides of the boundary in the same change. For inference IPC, the
   request side is `InferenceRequest` / `InferenceMethod` / `InferenceParams` at
   `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:114-420`; the response side is
   `InferenceResponse` / `InferenceOutcome` and auxiliary payloads at
   `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:424-552`.
2. Preserve one request correlation ID and one response correlation ID. Do not add
   removed batch companion envelopes; multi-item operation inputs belong in the
   method parameters, as `embed_texts` and `rerank_documents` do at
   `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:276,320`.
3. For Regulation events, construct a validated namespace and add a `SpanKind`
   only when a canonical pair is reused across emitters
   (`kask/crates/hkask-types/src/event.rs:65,358-449`).
4. Add a serialization round-trip and an integration test that exercises the
   writer/reader or parent/child seam.

### Procedure D: Add a shared invariant module

Use a dedicated module when the shared item is not an infrastructure port:

- Add closed-vocabulary normalizers to `closed_vocab`; callers must reject unlisted values rather than coerce (`kask/crates/hkask-types/src/closed_vocab.rs:1-40`). (Media-specific admission caps live in `hkask_media::media_limits` at `kask/crates/hkask-media/src/media_limits.rs:8-18`.)
- Extend `OcrHealthSnapshot` only with fields both file writer and reader can
  support, and preserve the canonical path helper
  (`kask/crates/hkask-types/src/ocr_health.rs:18-71`).
- Extend `ServerEnv` only for child-environment behavior that remains composed by
  the canonical builder (`kask/crates/hkask-types/src/server_env.rs:21-52`).
- Use `ProcessGlobal<T>` only for re-settable `Mutex<Option<T>>` hooks; use a
  set-once startup mechanism for immutable startup configuration
  (`kask/crates/hkask-types/src/process_global.rs:37-77`).

### Validation

Run the focused crate tests, then the project clippy wrapper:

```sh
cargo test -p hkask-types
./script/clippy
```

Also run the tests for every downstream writer, reader, or adapter changed with the
contract. A foundation type that serializes locally but is not consumed by the
other side has not validated the seam.

## Design rationale

`hkask-types` owns the contracts that cross kask crate and process boundaries (forbidding unsafe code; `kask/crates/hkask-types/src/hkask_types.rs:1-49,53-84`). Consumers depend on stable contracts while the composition root supplies implementations.[^hexagonal]

### Why boundaries are split by failure domain

- `ports` (`ports.rs:7-26`) owns object-safe inference, worktree-spawn, memory, embedding-error, and consolidation contracts (tool dispatch lives in `hkask-mcp`).
- `closed_vocab` (`closed_vocab.rs:1-40`) normalizes whitespace, wrapping quotes, and ASCII case before rejecting unknown values rather than coercing them.
- `ServerEnv` (`server_env.rs:1-52`) makes canonical child-environment construction (`build_mcp_server_env`) reviewable in signatures; `ProcessGlobal<T>` (`process_global.rs:35-77`) clones out of its `Mutex<Option<T>>` lock so callers never hold a lock across an await.
- Panel wire constants (`kanban_wire`, `media_wire`, `nostr_wire`) live in `hkask-ipc-wire`, and media admission caps live in `hkask-media` (`kask/crates/hkask-media/src/hkask_media.rs:13,21`).

### Why OCR health is a file contract

The corpus MCP server runs as a child process, so `OcrHealthSnapshot` and `ocr_health_path()` (`kask/crates/hkask-types/src/ocr_health.rs:11-71`) form an atomic shared-file seam that Zed's Regulation tick reads without cross-process runtime coupling.

```mermaid
sequenceDiagram
    participant Corpus as Corpus child process
    participant File as ocr-health.json
    participant Bridge as Zed health source
    participant Regulation as CyberneticsLoop
    Corpus->>File: write OcrHealthSnapshot atomically
    Bridge->>File: read canonical snapshot path
    Bridge->>Regulation: report recent failures and breaker state
    Regulation->>Regulation: compare with set-point
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-TYPES-008
verified_date: 2026-12-28
verified_against: kask/crates/hkask-types/src/ocr_health.rs:1-71; kask/crates/hkask-regulation/src/sensor_provider.rs:416-418@OcrHealthSensor
status: VERIFIED
-->

### Why the event substrate and IPC envelope are shared

`RegulationRecord` pairs a validated `Span` (`SpanNamespace` + path, or `SpanKind`) with `SpanCategory` and `CyclePhase` (`kask/crates/hkask-types/src/event.rs:15-28,75-163,258-502`), persisted via `RegulationSink` (`:532-541`).

```mermaid
flowchart TD
    K[SpanKind] --> S[Span::from_kind]
    N[Validated SpanNamespace] --> S
    S --> R[RegulationRecord]
    R --> P[RegulationSink]
    S --> C[SpanCategory dispatch]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-TYPES-009
verified_date: 2026-12-28
verified_against: kask/crates/hkask-types/src/event.rs:16-28,65,260-312,358-541
status: VERIFIED
-->

`InferenceRequest` / `InferenceResponse` (`kask/crates/hkask-ipc-wire/src/inference_ipc.rs:114-121,424-510`) carry one correlation ID per call across generation, messages, vision, embedding (`embed_texts` at `:276`), model listing, worktree-thread creation, reranking, System One decisions, editor-side Nostr/Blossom signing, and wallet approval/NWC/tool calls.

## See also

- [Architecture principles](../../architecture/core/PRINCIPLES.md)

---

[^hexagonal]: Cockburn, A. (2005). *Hexagonal Architecture.* <https://alistair.cockburn.us/hexagonal-architecture/>.
[^newtype]: Rust Community. (2024). *Rust API Guidelines — Newtype Pattern.* <https://rust-lang.github.io/api-guidelines/type-conventions.html#c-newtype>.
