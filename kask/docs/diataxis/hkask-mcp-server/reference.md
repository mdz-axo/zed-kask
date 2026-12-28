---
title: "hkask-mcp-server — Reference: API Surface"
audience: [developers building or extending hKask MCP servers]
last_updated: 2026-12-28
version: "3.1.0"
status: "Active"
domain: "MCP"
mds_categories: [trust, curation]
---

# hkask-mcp-server — Reference: API Surface

Lookup reference for the current public types, functions, and macros exported by `hkask-mcp-server`.

**Reference models:** Model Context Protocol Specification (`zk-ref-open`: `mcp-spec.html`, entity ref `corpus:zk-ref-open::fine:utf8-6d63702d737065632e68746d6c:19`) for JSON-RPC stdio transport, tool discovery, `isError` envelopes, and `_meta` propagation; Nygard, *Release It!*, 2nd ed. (2018) for fail-fast boundary validation and error isolation at `execute_tool`.

| Section | Jump to |
| --- | --- |
| Modules & exports | [Module and export map](#module-and-export-map) |
| Entry points & macros | [Entry points and macros](#entry-points-and-macros) |
| Server construction & execution | [Server construction types](#server-construction-types), [Tool execution](#tool-execution) |
| Error & credential APIs | [Error types](#error-types), [Credential APIs](#credential-apis) |
| Validation & schema helpers | [Validation APIs](#validation-apis), [Tool-schema helpers](#tool-schema-helpers) |
| Extension recipes | [Procedures](#procedures) |

## Module and export map

The crate declares public `loopback`, `loopback_announcement`, and `server` modules, crate-private `security` (with `#[cfg(feature = "http-guard")] pub use security::http_guard`), and feature-gated `nostr_transport` (`kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:10-19`). The `server` facade declares private implementation modules (`context`, `credentials`, `db`, `error`, `tool_execution`, `transport`, `validation`) plus public `call_provenance` and re-exports their public APIs (`kask/crates/hkask-mcp-server/src/server.rs:22-64`).

```mermaid
classDiagram
    class crate_root {
        +run_server()
        +execute_tool()
        +mcp_server!()
        +tool_surface_pin!()
    }
    class server_context {
        +credentials: HashMap
        +webid: WebID
    }
    class tool_execution {
        +ToolContext
        +execute_tool()
        +record_tool_usage()
    }
    class tool_error {
        +kind: McpErrorKind
        +message: String
        +to_json_string()
    }
    class tool_result_envelope {
        +content
        +duration_ms
        +usage
    }

    crate_root --> server_context
    crate_root --> tool_execution
    tool_execution --> tool_error
    tool_execution --> tool_result_envelope
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-MCPSRV-020
verified_date: 2026-12-28
verified_against: kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:10-72,460-549; kask/crates/hkask-mcp-server/src/server.rs:22-64; kask/crates/hkask-mcp-server/src/server/tool_execution.rs:1-89; kask/crates/hkask-mcp-server/src/server/error.rs (McpToolError, IntoCallToolResult impl)
status: VERIFIED
-->

### Root re-exports

Defined at `kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:33-53`.

| Export | Implementation |
|---|---|
| `CredentialRequirement`, `ServerContext` | `kask/crates/hkask-mcp-server/src/server/context.rs` (`CredentialRequirement`, `ServerContext`) |
| `McpError` | `kask/crates/hkask-mcp-server/src/server/error.rs` (`McpError`) |
| `ToolContext`, `execute_tool` | `kask/crates/hkask-mcp-server/src/server/tool_execution.rs:62-89` |
| `current_call_provenance`, `with_call_provenance` | `kask/crates/hkask-mcp-server/src/server/call_provenance.rs` |
| `parse_env_warn`, `parse_env_warn_trimmed`, `resolve_credential` (`keystore`), `resolve_db_passphrase` (`keystore`) | `kask/crates/hkask-mcp-server/src/server/credentials.rs:28-177` |
| `db_passphrase_requirement*`, `resolve_server_db_path`, `ServerDatabase` (`storage`), `open_server_db` (`storage`) | `kask/crates/hkask-mcp-server/src/server/db.rs` |
| `run_stdio_server` | `kask/crates/hkask-mcp-server/src/server/transport.rs:35-160` |
| `validate_identifier`, `validate_path` | `kask/crates/hkask-mcp-server/src/server/validation.rs:98-134` |
| `validate_tool_url_with_dns` | `kask/crates/hkask-mcp-server/src/security.rs:266-270` |
| `MAX_READ_BYTES`, `contain_for_read`, `contain_for_write`, `ensure_existing_dir`, `ensure_existing_file`, `read_capped`, `write_contained` | `kask/crates/hkask-mcp-server/src/server/validation.rs:326-348,619-742` |
| `map_database_error` (`storage`), `map_infra_error`, `map_io_error`, `map_join_error`, `map_memory_store_error` (`memory`) | `kask/crates/hkask-mcp-server/src/server/validation.rs:147-296` |
| `AnyJsonValue`, `find_boolean_schema_positions`, `string_enum`, `optional_string_enum`, `optional_string_enum_list` | `kask/crates/hkask-types/src/tool_schema.rs` (the arbitrary-JSON codec, the boolean-schema scan, and the closed-vocabulary enum helpers) |

`McpToolError` and additional helpers remain available through the public `server` module (`kask/crates/hkask-mcp-server/src/server.rs:40-64`).

### `server` module re-exports

| Export | Facade location |
|---|---|
| `ServerDatabase`, `open_server_db` (`storage`), `db_passphrase_requirement*`, `resolve_server_db_path` | `kask/crates/hkask-mcp-server/src/server.rs:27-32` |
| `validate_resolved_addresses`, `validate_tool_url_literal`, `validate_tool_url_with_dns` | `kask/crates/hkask-mcp-server/src/server.rs:40-42` |
| `ProvenanceScopedService`, `current_call_provenance`, `request_meta_provenance`, `with_call_provenance` | `kask/crates/hkask-mcp-server/src/server.rs:43-45` |
| `CredentialRequirement`, `ServerContext` | `kask/crates/hkask-mcp-server/src/server.rs:46` |
| `parse_env_warn`, `parse_env_warn_trimmed`, `resolve_credential` (`keystore`), `resolve_db_passphrase` (`keystore`) | `kask/crates/hkask-mcp-server/src/server.rs:47-49` |
| `McpError`, `McpToolError` | `kask/crates/hkask-mcp-server/src/server.rs:50` |
| `ToolContext`, `execute_tool`, `record_tool_usage` | `kask/crates/hkask-mcp-server/src/server.rs:51` |
| `run_stdio_server` | `kask/crates/hkask-mcp-server/src/server.rs:52` |
| `ContainedWriter`, `MAX_READ_BYTES`, containment/read/write helpers, `resolve_max_read_bytes`, `set_artifact_owner` | `kask/crates/hkask-mcp-server/src/server.rs:57-61` |
| error mappers (`map_database_error`, `map_memory_store_error`, `map_infra_error`, `map_io_error`, `map_join_error`) and input validators | `kask/crates/hkask-mcp-server/src/server.rs:53-56,62-64` |

## Entry points and macros

### `run_server`

```rust
pub async fn run_server<S, F>(
    name: &str,
    version: &str,
    factory: F,
    credentials: Vec<CredentialRequirement>,
) -> Result<(), McpError>
```

Delegates to `run_stdio_server`; generic bounds require an rmcp server service and a one-shot `ServerContext` factory (`kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:60-72`).

### `mcp_server!`

Generates a WebID-bearing server struct, constructor, and `ToolContext` implementation. With an annotate path, the generated implementation overrides `annotate_response`; without one, it uses the identity default. There is no separate context-implementation macro or compatibility layer (`kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:444-533`).

## Server construction types

### `CredentialRequirement`

```rust
pub struct CredentialRequirement {
    pub env_var: String,
    pub description: String,
    pub required: bool,
}
```

Definition: `kask/crates/hkask-mcp-server/src/server/context.rs` (`CredentialRequirement`).

| Constructor | Effect | Evidence |
|---|---|---|
| `required(env_var, description)` | `required = true` | `kask/crates/hkask-mcp-server/src/server/context.rs` (`CredentialRequirement::required`) |
| `optional(env_var, description)` | `required = false` | `kask/crates/hkask-mcp-server/src/server/context.rs` (`CredentialRequirement::optional`) |


### `ServerContext`

```rust
pub struct ServerContext {
    pub credentials: HashMap<String, String>,
    pub webid: hkask_types::WebID,
}
```

Definition: `kask/crates/hkask-mcp-server/src/server/context.rs` (`ServerContext`). The context carries resolved credentials and WebID; database opening remains server-specific.

## Tool execution

### `ToolContext`

```rust
pub trait ToolContext {
    fn annotate_response(&self, tool_name: &str, body: Value) -> Value {
        body
    }
}
```

Definition: `kask/crates/hkask-mcp-server/src/server/tool_execution.rs:62-66`. The default is an identity transform; ontology-enabled servers override it through `mcp_server!`.

### `execute_tool`

```rust
pub async fn execute_tool<C: ToolContext>(
    ctx: &C,
    tool_name: &str,
    fut: impl Future<Output = Result<Value, McpToolError>>,
) -> Result<String, McpToolError>
```

Records the start time, scopes inference-usage collection to this call, awaits the business future, and applies the server annotation only to success (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:71-89`).

Success is a JSON string containing `content`, numeric `duration_ms`, and either aggregate `usage` or explicit `null`. Failure remains the original `Err(McpToolError)` so rmcp carries native error semantics. The framework emits no duplicate child-side outcome event; governed and agent-path dispatch record outcomes at the host boundary.

## Error types

### `McpError`

Server-level enum defined at `kask/crates/hkask-mcp-server/src/server/error.rs` (`McpError`).

| Variant | Payload |
|---|---|

| `UnexpectedResponse` | `{ context: String, detail: String }` |
| `MissingCredentials` | `{ missing: String }` |
| `Storage` | `hkask_storage::DatabaseError` |
| `Infrastructure` | `hkask_types::InfrastructureError` |
| `Transport` | boxed `rmcp::RmcpError` |

### `McpToolError`

```rust
pub struct McpToolError {
    pub kind: McpErrorKind,
    pub message: String,
}
```

Definition and constructors: `kask/crates/hkask-mcp-server/src/server/error.rs` (`McpToolError` and its inherent impl).

| Constructor | Kind |
|---|---|
| `new` | caller-supplied |
| `internal` | `Internal` |
| `not_found` | `NotFound` |
| `invalid_argument` | `InvalidArgument` |
| `unavailable` | `Unavailable` |
| `permission_denied` | `PermissionDenied` |
| `rate_limited` | `RateLimited` |
| `failed_precondition` | `FailedPrecondition` |

`to_json_string()` returns `{"error": message, "kind": kind}` (`kask/crates/hkask-mcp-server/src/server/error.rs`, `McpToolError::to_json_string`). Its rmcp conversion sets `is_error`, text content, and structured content (`kask/crates/hkask-mcp-server/src/server/error.rs`, `IntoCallToolResult for McpToolError`).

## Credential APIs

| API | Behavior | Evidence |
|---|---|---|
| `resolve_credential(env_var)` (`keystore`) | API/config values from env; shared DB passphrase via keystore resolver | `kask/crates/hkask-mcp-server/src/server/credentials.rs:28-62` |
| `resolve_db_passphrase(credentials)` (`keystore`) | credential map, then canonical passphrase chain; typed permission failure | `kask/crates/hkask-mcp-server/src/server/credentials.rs:80-108` |
| `parse_env_warn(key, default)` / `parse_env_warn_trimmed` | parse env value (optionally trimmed); warn and default on malformed value | `kask/crates/hkask-mcp-server/src/server/credentials.rs:157-177` |

## Validation APIs

### Identifiers and paths

| API | Behavior | Evidence |
|---|---|---|
| `validate_identifier` | non-empty, bounded, alphanumeric plus `_ . - :` | `kask/crates/hkask-mcp-server/src/server/validation.rs:98-109` |
| `validate_path` | non-empty, bounded, no control chars or parent traversal | `kask/crates/hkask-mcp-server/src/server/validation.rs:118-134` |
| `ensure_existing_file` / `ensure_existing_dir` | verify existing path kind with typed error | `kask/crates/hkask-mcp-server/src/server/validation.rs:326-340` |
| `contain_for_write` | canonicalize leniently under an allowed root | `kask/crates/hkask-mcp-server/src/server/validation.rs:619-621` |
| `open_contained_for_write` / `write_contained` | refuse symlink destinations and atomically commit via `ContainedWriter` | `kask/crates/hkask-mcp-server/src/server/validation.rs:16-24,635-685` |
| `contain_for_read` | canonicalize existing target under an allowed root | `kask/crates/hkask-mcp-server/src/server/validation.rs:691-693` |
| `read_capped` | contain, stat, enforce cap, read | `kask/crates/hkask-mcp-server/src/server/validation.rs:700-742` |
| `set_artifact_owner` | record the running server's artifact owner once at bootstrap | `kask/crates/hkask-mcp-server/src/server/validation.rs:455-468` |
| `MAX_READ_BYTES` | 32 MiB | `kask/crates/hkask-mcp-server/src/server/validation.rs:346` |
| `resolve_max_read_bytes` | `HKASK_MCP_MAX_READ_BYTES`, warn/default on invalid | `kask/crates/hkask-mcp-server/src/server/validation.rs:354-379` |

Allowed roots are the process current directory, hKask data directory, and hKask artifacts directory. Reads may use the whole artifacts tree; writes are confined to the running server's own `{server}-mcp/` folder through the artifact owner recorded by `set_artifact_owner` at bootstrap (`kask/crates/hkask-mcp-server/src/server/validation.rs:455-475`).[^cwe22]

### URL safety

| API | Behavior | Evidence |
|---|---|---|
| `validate_tool_url_with_dns` | strict syntax/literal checks plus DNS address validation | `kask/crates/hkask-mcp-server/src/security.rs:266-270` |
| `validate_tool_url_literal` | strict synchronous literal-address checks, no DNS | `kask/crates/hkask-mcp-server/src/security.rs:283-286` |
| `validate_resolved_addresses` | strict policy over exact connection addresses | `kask/crates/hkask-mcp-server/src/security.rs:295-301` |

The strict policy rejects non-HTTP(S) schemes, embedded credentials, loopback, private, and unspecified destinations, including mapped/embedded IPv4 forms (`kask/crates/hkask-mcp-server/src/security.rs:51-265`).[^cwe918]

### Error mappers

| API | Source | Evidence |
|---|---|---|
| `map_io_error` | `std::io::Error` | `kask/crates/hkask-mcp-server/src/server/validation.rs:147-155` |
| `map_join_error` | `tokio::task::JoinError` | `kask/crates/hkask-mcp-server/src/server/validation.rs:163-169` |
| `map_infra_error` | `InfrastructureError` | `kask/crates/hkask-mcp-server/src/server/validation.rs:179-194` |
| `map_memory_store_error` (`memory`) | `MemoryStoreError` | `kask/crates/hkask-mcp-server/src/server/validation.rs:234-272` |
| `map_database_error` (`storage`) | `DatabaseError` | `kask/crates/hkask-mcp-server/src/server/validation.rs:283-296` |

## Tool-schema helpers

`AnyJsonValue` and `find_boolean_schema_positions` are re-exported from `hkask_types::tool_schema` at the crate root (`kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:33-36`), and `tool_surface_pin!` automatically asserts `no_boolean_schema_positions_in_live_router` across every server's live router. Use `AnyJsonValue` for tool inputs that intentionally accept arbitrary JSON. Its model-facing schema is a string containing complete JSON text; serde decodes it to the inner `serde_json::Value` before the handler runs. This replaces the open-object wire format across providers, without provider-specific parsers.

For an object, send `"value": "{\"text\":\"lesson\",\"count\":7}"`; for a literal string, send `"value": "\"plain text\""`; for an array, send `"value": "[1,true]"`. JSON text `"null"` is a null value, distinct from omitting an optional argument. Bare unencoded objects and malformed JSON text are rejected. Native `render_template.context`, `lisp_eval.env`, and their delegated host forms use the same JSON-text contract but require an object document. Skill/template context examples describe semantic values: encode the outer argument once, not each nested value separately.

## Procedures

Use these independent recipes when extending an hKask MCP server. Each recipe points to the current public entry point and its implementation.

### Task map

```mermaid
flowchart TD
    A[Declare credentials] --> B[Construct from ServerContext]
    B --> C[Execute a typed tool]
    C --> D[Map failures by variant]
    D --> E[Contain file paths]
    E --> F[Validate URLs]
    F --> G[Inspect response envelope fields]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-MCPSRV-010
verified_date: 2026-12-28
verified_against: kask/crates/hkask-mcp-server/src/server/context.rs (CredentialRequirement, ServerContext); kask/crates/hkask-mcp-server/src/server/tool_execution.rs:1-89; kask/crates/hkask-mcp-server/src/server/validation.rs:97-296,454-742; kask/crates/hkask-mcp-server/src/security.rs:266-301
status: VERIFIED
-->

### Declare required and optional credentials

```rust
use hkask_mcp_server::CredentialRequirement;

let requirements = vec![
    CredentialRequirement::required("SERVICE_API_KEY", "Service API key"),
    CredentialRequirement::optional("SERVICE_CACHE_PATH", "Persistent cache path"),
];
```

`required` and `optional` set the `required` field to `true` and `false`, respectively (`kask/crates/hkask-mcp-server/src/server/context.rs`, `CredentialRequirement::required` and `CredentialRequirement::optional`). Bootstrap resolves every requirement and rejects the complete missing-required set before calling the factory (`kask/crates/hkask-mcp-server/src/server/transport.rs:78-121`).

API keys resolve from environment variables. `HKASK_DB_PASSPHRASE` alone uses the dedicated hKask keystore resolver (`kask/crates/hkask-mcp-server/src/server/credentials.rs:28-62`).

### Resolve a database passphrase for server-specific persistence

For custom DDL, open with `hkask_storage::Database::open_with_extensions` directly, as the research server does, or use the shared `open_server_db` helper when the `storage` feature is enabled (`kask/crates/hkask-mcp-server/src/server/db.rs`). For tools that resolve the passphrase after startup, call the root-exported `resolve_db_passphrase(&ctx.credentials)`; missing configuration is `McpToolError::permission_denied` and names the env/keychain sources (`kask/crates/hkask-mcp-server/src/server/credentials.rs:80-108`).

### Execute a tool and preserve typed errors

```rust
use hkask_mcp_server::{McpToolError, execute_tool};
use serde_json::json;

async fn status(&self) -> Result<String, McpToolError> {
    execute_tool(self, "status", async {
        Ok(json!({"ready": true}))
    })
    .await
}
```

The future must return `Result<serde_json::Value, McpToolError>`. `execute_tool` returns `Result<String, McpToolError>` (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:71-89`). A successful value becomes a `{"content": value, "duration_ms": …, "usage": …}` JSON string (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:83-88`). A failure remains a typed error; rmcp marks it with `is_error: true` and includes `{"error", "kind"}` as structured content (`kask/crates/hkask-mcp-server/src/server/error.rs`, `IntoCallToolResult for McpToolError`).

Use the constructor that matches the recovery action:

```rust
return Err(McpToolError::not_found("record does not exist"));
```

Constructors cover `internal`, `not_found`, `invalid_argument`, `unavailable`, `permission_denied`, `rate_limited`, and `failed_precondition` (`kask/crates/hkask-mcp-server/src/server/error.rs`, `impl McpToolError`).

### Validate an identifier or path string

For identifiers:

```rust
use hkask_mcp_server::validate_identifier;

validate_identifier("session_id", &session_id, 256)?;
```

Allowed characters are alphanumeric, `_`, `.`, `-`, and `:`; empty and overlong inputs fail as `invalid_argument` (`kask/crates/hkask-mcp-server/src/server/validation.rs:98-109`).

For path syntax:

```rust
use hkask_mcp_server::validate_path;

validate_path("output", &output_path, 4096)?;
```

`validate_path` rejects empty/overlong values, control characters, and parent-directory components (`kask/crates/hkask-mcp-server/src/server/validation.rs:118-134`). Syntax validation does not replace containment.

### Contain and read caller-supplied files

```rust
use hkask_mcp_server::{MAX_READ_BYTES, contain_for_write, read_capped};

let destination = contain_for_write(&output_path)?;
let input = read_capped(&input_path, MAX_READ_BYTES)?;
```

`contain_for_read` and `contain_for_write` accept paths only under the process working directory, hKask data directory, or artifact directory after canonicalization (`kask/crates/hkask-mcp-server/src/server/validation.rs:619-621,691-693`). Reads may use the whole artifacts tree; writes are confined to the running server's own `{server}-mcp/` folder through the artifact owner recorded at bootstrap. Writes may target a not-yet-created path (use `write_contained` / `open_contained_for_write` for symlink-safe atomic writes); reads require an existing path. `read_capped` checks metadata length before reading (`kask/crates/hkask-mcp-server/src/server/validation.rs:700-742`). The default cap is 32 MiB (`kask/crates/hkask-mcp-server/src/server/validation.rs:346`).[^cwe22]

If the tool needs the environment-configurable cap, use `hkask_mcp_server::server::resolve_max_read_bytes()` (`kask/crates/hkask-mcp-server/src/server/validation.rs:354-379`). It warns on zero or malformed values and falls back to `MAX_READ_BYTES`.

### Validate an untrusted URL

For a normal tool input:

```rust
use hkask_mcp_server::validate_tool_url_with_dns;

validate_tool_url_with_dns(&url).await?;
```

This root-exported helper checks scheme, embedded credentials, literal destination addresses, and all DNS-resolved addresses (`kask/crates/hkask-mcp-server/src/security.rs:51-270`).[^cwe918]

Both public helpers remain strict. There is no public permissive URL helper for user-curated local targets. The crate-private `UrlValidationConfig` has `allow_private_ips` and `allow_loopback` switches (`kask/crates/hkask-mcp-server/src/security.rs:38-43`), but those switches are not a public tool-input API. Do not describe or use them as permission to gate arbitrary untrusted input.

A redirect policy or connect-time validating resolver can use the public `server` module:

```rust
hkask_mcp_server::server::validate_tool_url_literal(&redirect_url)?;
hkask_mcp_server::server::validate_resolved_addresses(hostname, &addresses)?;
```

The first performs synchronous strict checks without DNS; the second validates the exact resolved addresses used for connection (`kask/crates/hkask-mcp-server/src/security.rs:283-301`).

### Classify storage and infrastructure errors

Use the root exports to map runtime failures into typed tool categories:

- `map_io_error`: file-not-found and permission failures remain caller-fixable (`kask/crates/hkask-mcp-server/src/server/validation.rs:147-155`);
- `map_join_error`: cancellation becomes `unavailable`, panic becomes `internal` (`kask/crates/hkask-mcp-server/src/server/validation.rs:163-169`);
- `map_infra_error`: not-found and database connection variants retain their categories (`kask/crates/hkask-mcp-server/src/server/validation.rs:179-194`);
- `map_memory_store_error` (`memory`): memory/storage variants delegate to the same classification policy (`kask/crates/hkask-mcp-server/src/server/validation.rs:234-272`);
- `map_database_error` (`storage`): SQLCipher/database variants map to `not_found`, `permission_denied`, `invalid_argument`, or `internal` (`kask/crates/hkask-mcp-server/src/server/validation.rs:283-296`).

### Inspect tool outcome accounting

Every `execute_tool` call returns a JSON envelope on success or preserves the typed error (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:71-89`):

| Field | Value |
|---|---|
| `content` | the handler's successful value, annotated once by the `ToolContext` |
| `duration_ms` | elapsed wall-clock milliseconds |
| `usage` | isolated inference usage for the call (null when none was recorded) |

Inference usage recorded inside the handler via `record_tool_usage` is isolated per call (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:14-33`) and never mixes across concurrent calls. Identity and outcome recording happen in the caller-side runtime (host dispatch), not by a child-side guard (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:60-66`).

## Design rationale

`hkask-mcp-server` centralizes construction context, typed tool outcomes, input safety, credential resolution, call provenance, and stdio bootstrap while leaving domain behavior in each MCP server (`kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:3-9`; `kask/crates/hkask-mcp-server/src/server.rs:22-64`).

### Why construction flows through `ServerContext`

`run_stdio_server` resolves declared credentials and WebID before calling the server factory with `ServerContext { credentials, webid }`, then serves the `ProvenanceScopedService`-wrapped server over a bounded `AsyncRwTransport` (default 16 MiB line cap, overridable via `HKASK_MCP_MAX_MESSAGE_BYTES`; `kask/crates/hkask-mcp-server/src/server/transport.rs:15-218`; `kask/crates/hkask-mcp-server/src/server/context.rs`, `ServerContext`). Bootstrap and credential helpers read launch configuration (`transport.rs:88-175`; `credentials.rs:28-62`), so domain constructors never invent independent resolution chains.

```mermaid
sequenceDiagram
    participant Main as main
    participant Bootstrap as run_stdio_server
    participant Resolver as resolve_credential
    participant Factory as server factory
    participant Server as ProvenanceScopedService(Server)

    Main->>Bootstrap: run_server(name, version, factory, reqs)
    Bootstrap->>Bootstrap: init tracing to stderr
    Bootstrap->>Bootstrap: record artifact owner
    Bootstrap->>Bootstrap: configure database catalog (storage feature)
    loop each requirement
        Bootstrap->>Resolver: resolve_credential(env_var)
        Resolver-->>Bootstrap: value or missing
    end
    Bootstrap->>Bootstrap: reject missing required credentials
    Bootstrap->>Bootstrap: derive WebID
    Bootstrap->>Factory: ServerContext
    Factory-->>Bootstrap: Server
    Bootstrap->>Server: wrap with ProvenanceScopedService and serve(bounded stdio, 16 MiB default)
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-MCPSRV-030
verified_date: 2026-12-28
verified_against: kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:60-72; kask/crates/hkask-mcp-server/src/server/transport.rs:15-218; kask/crates/hkask-mcp-server/src/server/context.rs (ServerContext)
status: VERIFIED
-->

### Why `mcp_server!`, typed errors, safety helpers, and `AnyJsonValue` stay narrow

- **`mcp_server!`** (`hkask_mcp_server.rs:460-549`) emits uniform WebID, constructor, and `ToolContext` impls via `macro_rules!` without a proc-macro crate; tool discovery stays in rmcp and built-in registration stays in `kask_bridge` (`:21-25`).
- **`execute_tool` and two error layers** (`tool_execution.rs:60-89`; `error.rs`; `validation.rs:147-296`): `McpError` covers startup/infrastructure while `McpToolError` preserves typed `McpErrorKind` protocol errors (`is_error: true` + `{"error", "kind"}`) instead of in-band prose sniffing.[^mcp] Outcome telemetry lives on the host side (`SpanKind::ToolCompleted` / `record_mcp_tool_outcome`), not in a duplicate child stderr guard.
- **Path and URL safety** (`validation.rs:118-134,454-475,619-742`; `security.rs:51-270,283-301`): shared traversal checks, canonical containment, capped reads, and strict DNS/connect-time URL validation enforce CWE-22 and CWE-918 once.[^cwe22][^cwe918]
- **`AnyJsonValue`** (`hkask_mcp_server.rs:33-36`): arbitrary JSON crosses the model boundary as JSON text in a declared string and decodes before handler validation, avoiding provider-specific open-object decoding variance.

## See also

- [Tutorial: build your first MCP server](./tutorial.md)

---

[^mcp]: Model Context Protocol. (2025). *Tools.* <https://modelcontextprotocol.io/specification/2025-06-18/server/tools>.
[^cwe22]: MITRE. (n.d.). *CWE-22: Improper Limitation of a Pathname to a Restricted Directory.* <https://cwe.mitre.org/data/definitions/22.html>.
[^cwe918]: MITRE. (n.d.). *CWE-918: Server-Side Request Forgery.* <https://cwe.mitre.org/data/definitions/918.html>.
