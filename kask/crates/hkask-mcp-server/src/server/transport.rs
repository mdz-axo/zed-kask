//! Server bootstrap — credential resolution, WebID derivation, and rmcp stdio serve.

use std::str::FromStr;

use rmcp::ServiceExt as _;

use super::context::{CredentialRequirement, ServerContext};
use super::credentials::parse_env_warn;
#[cfg(feature = "keystore")]
use super::credentials::resolve_credential;
use super::error::McpError;

/// Env var overriding the maximum inbound stdio JSON-RPC line length in bytes.
/// Defaults to `rmcp::transport::async_rw::DEFAULT_MAX_LINE_LENGTH` (16 MiB).
pub const MAX_MCP_MESSAGE_BYTES_ENV: &str = "HKASK_MCP_MAX_MESSAGE_BYTES";

/// Resolve the inbound stdio frame cap from `HKASK_MCP_MAX_MESSAGE_BYTES`,
/// falling back to `rmcp::transport::async_rw::DEFAULT_MAX_LINE_LENGTH` on
/// absence, zero, or malformed values (never silently swallowing bad config).
pub(crate) fn resolve_max_message_bytes() -> usize {
    let default = rmcp::transport::async_rw::DEFAULT_MAX_LINE_LENGTH;
    match parse_env_warn::<usize>(MAX_MCP_MESSAGE_BYTES_ENV, default) {
        0 => {
            tracing::warn!(
                env = MAX_MCP_MESSAGE_BYTES_ENV,
                default,
                "HKASK_MCP_MAX_MESSAGE_BYTES=0 is invalid; using default"
            );
            default
        }
        bytes => bytes,
    }
}

fn is_broken_pipe_error(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = cur {
        if let Some(io_err) = e.downcast_ref::<std::io::Error>()
            && io_err.kind() == std::io::ErrorKind::BrokenPipe
        {
            return true;
        }
        cur = e.source();
    }
    false
}

/// Common bootstrap for hKask MCP server binaries.
///
/// Handles:
/// 1. Tracing subscriber initialization
/// 2. Credential requirement checks (keychain → env var)
/// 3. WebID resolution (HKASK_WEBID → anonymous)
/// 4. Server construction via factory (only after credential checks pass)
/// 5. rmcp stdio serve
///
/// The factory pattern ensures server constructors that need credentials
/// only run AFTER credential availability is confirmed. The factory receives
/// a `ServerContext` containing resolved credentials and shared infrastructure
/// — no ambient authority via `std::env::var`.
///
/// # Arguments
/// - `server_name` — Human-readable server name for logging (e.g., `"hkask-mcp-web"`)
/// - `version` — SemVer version string (use `env!("CARGO_PKG_VERSION")`)
/// - `server_factory` — Closure that constructs the server, receiving a `ServerContext`
/// - `credentials` — Declared credential requirements
///
/// # Errors
/// Returns an error if a required credential is missing or server construction fails.
#[must_use = "result must be used"]
pub async fn run_stdio_server<S, F>(
    server_name: &str,
    version: &str,
    server_factory: F,
    credentials: Vec<CredentialRequirement>,
) -> Result<(), McpError>
where
    S: rmcp::ServiceExt<rmcp::RoleServer> + rmcp::Service<rmcp::RoleServer>,
    F: FnOnce(ServerContext) -> Result<S, McpError>,
{
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    super::validation::set_artifact_owner(server_name);

    #[cfg(feature = "storage")]
    {
        let catalog = match std::env::var(hkask_storage::DATABASE_CATALOG_ENV) {
            Ok(path) => std::path::PathBuf::from(path),
            Err(std::env::VarError::NotPresent) => {
                hkask_types::agent_paths::resolve_under_data_dir(std::path::Path::new(
                    hkask_storage::DATABASE_CATALOG_RELATIVE_PATH,
                ))
            }
            Err(error) => {
                return Err(McpError::Storage(hkask_storage::DatabaseError::Inventory(
                    error.to_string(),
                )));
            }
        };
        if let Err(error) = hkask_storage::configure_database_catalog(catalog) {
            tracing::warn!(%error, "Database inventory could not be configured; refusing server startup");
            return Err(McpError::Storage(hkask_storage::DatabaseError::Inventory(
                error.to_string(),
            )));
        }
    }

    let mut resolved = std::collections::HashMap::new();
    let mut missing_required = Vec::new();
    for cred in &credentials {
        let resolved_val: Option<String> = {
            #[cfg(feature = "keystore")]
            {
                match resolve_credential(&cred.env_var) {
                    Ok(val) => Some(val),
                    Err(err) => {
                        tracing::warn!(
                            credential = %cred.env_var,
                            error = %err,
                            "Credential lookup via keystore failed"
                        );
                        None
                    }
                }
            }
            #[cfg(not(feature = "keystore"))]
            {
                std::env::var(&cred.env_var)
                    .ok()
                    .filter(|val| !val.is_empty())
            }
        };
        match resolved_val {
            Some(val) => {
                tracing::debug!(credential = %cred.env_var, "Credential resolved");
                resolved.insert(cred.env_var.clone(), val);
            }
            None if cred.required => {
                tracing::error!(credential = %cred.env_var, description = %cred.description, "Required credential not set — server cannot function");
                missing_required.push(cred.env_var.clone());
            }
            None => {
                tracing::info!(credential = %cred.env_var, description = %cred.description, "Optional credential not set — server will use default or in-memory fallback")
            }
        }
    }
    if !missing_required.is_empty() {
        return Err(McpError::MissingCredentials {
            missing: missing_required.join(", "),
        });
    }

    let webid = if let Ok(uuid_str) = std::env::var("HKASK_WEBID") {
        hkask_types::WebID::from_str(&uuid_str).unwrap_or_else(|_| {
            tracing::warn!(
                "HKASK_WEBID set but invalid format — falling back to anonymous identity"
            );
            hkask_types::WebID::anonymous()
        })
    } else {
        tracing::warn!(
            "No HKASK_WEBID set — MCP server starting with anonymous identity. Set HKASK_WEBID for P12-compliant attribution."
        );
        hkask_types::WebID::anonymous()
    };

    tracing::info!(webid = %webid.redacted_display(), "Agent identity resolved");

    let ctx = ServerContext {
        credentials: resolved,
        webid,
    };
    let server = server_factory(ctx)?;
    tracing::info!(
        server = server_name,
        version = version,
        "MCP server starting"
    );
    // M5 (FR-4 read side): the provenance-scoped decorator wraps every
    // kask server's dispatch — the tools/call `_meta` mark (parent-set,
    // the calling thread's D100 mark) scopes the per-call provenance
    // handlers read; every method delegates untouched.
    let server =
        crate::server::call_provenance::ProvenanceScopedService::new(server, server_name, version);
    let max_message_bytes = resolve_max_message_bytes();
    let (stdin, stdout) = rmcp::transport::stdio();
    let transport = rmcp::transport::async_rw::AsyncRwTransport::new(stdin, stdout)
        .with_max_line_length(max_message_bytes);
    let running = match server.serve(transport).await {
        Ok(running) => running,
        Err(rmcp::service::ServerInitializeError::TransportError { error, .. })
            if is_broken_pipe_error(&error) =>
        {
            tracing::debug!(
                server = server_name,
                "MCP client closed pipe during initialize"
            );
            return Ok(());
        }
        Err(err) => return Err(rmcp::RmcpError::from(err).into()),
    };
    running.waiting().await.map_err(rmcp::RmcpError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_pipe_classifier_distinguishes_broken_pipe() {
        assert!(is_broken_pipe_error(&std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "pipe closed"
        )));
        assert!(!is_broken_pipe_error(&std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "eof"
        )));
    }
}
