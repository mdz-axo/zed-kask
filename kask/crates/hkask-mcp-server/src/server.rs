//! MCP server scaffolding — shared helpers for hKask MCP server binaries.
//
//! WebID resolution order: `HKASK_WEBID` → anonymous.
//! No ambient authority — all identity and credentials flow through `ServerContext`.
//
//! ```rust,ignore
//! use hkask_mcp_server::{run_stdio_server, CredentialRequirement, ServerContext};
//!
//! #[tokio::main]
//! async fn main() -> anyhow::Result<()> {
//!     run_stdio_server(
//!         "hkask-mcp-web",
//!         env!("CARGO_PKG_VERSION"),
//!         |ctx: ServerContext| {
//!             Ok(WebServer::new(ctx.webid))
//!         },
//!         vec![],
//!     ).await
//! }
//! ```

mod context;
mod credentials;
mod db;
mod error;

#[cfg(feature = "storage")]
pub use db::{ServerDatabase, open_server_db};
pub use db::{
    db_passphrase_requirement, db_passphrase_requirement_optional_with,
    db_passphrase_requirement_with, resolve_server_db_path,
};
pub mod call_provenance;
mod tool_execution;
mod transport;
mod validation;

// ── Re-exports ─────────────────────────────────────────────────────────────

pub use crate::security::{
    validate_resolved_addresses, validate_tool_url_literal, validate_tool_url_with_dns,
};
pub use call_provenance::{
    ProvenanceScopedService, current_call_provenance, request_meta_provenance, with_call_provenance,
};
pub use context::{CredentialRequirement, ServerContext};
pub use credentials::{parse_env_warn, parse_env_warn_trimmed};
#[cfg(feature = "keystore")]
pub use credentials::{resolve_credential, resolve_db_passphrase};
pub use error::{McpError, McpToolError};
pub use tool_execution::{ToolContext, execute_tool, record_tool_usage};
pub use transport::run_stdio_server;
#[cfg(feature = "storage")]
pub use validation::map_database_error;
#[cfg(feature = "memory")]
pub use validation::map_memory_store_error;
pub use validation::{
    ContainedWriter, MAX_READ_BYTES, contain_for_read, contain_for_write, ensure_existing_dir,
    ensure_existing_file, open_contained_for_write, read_capped, resolve_max_read_bytes,
    set_artifact_owner, write_contained,
};
pub use validation::{
    map_infra_error, map_io_error, map_join_error, validate_identifier, validate_path,
};
