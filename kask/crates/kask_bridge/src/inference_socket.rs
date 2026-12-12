//! Inference IPC socket path management (D8).
//!
//! The inference IPC socket path is set by the deferred task in
//! `main.rs` when the `InferenceIpcServer` starts. It must be re-settable
//! because the IPC server can restart — e.g. when the real model is configured
//! after the no-op fallback, or when the user re-logs in. A `OnceLock` cannot
//! be updated once set, so the first `set()` wins and subsequent attempts are
//! silently dropped, leaving MCP servers with a stale or no-op socket path.
//!
//! This module provides a re-settable `Mutex<String>` so the socket path can
//! be updated whenever the IPC server restarts. `main.rs` calls
//! [`set_inference_socket_path`] after the IPC server starts, and
//! [`get_inference_socket_path`] when building MCP server env maps.

use std::sync::Mutex;

static INFERENCE_SOCKET_PATH: Mutex<String> = Mutex::new(String::new());

/// Set the inference IPC socket path. Replaces any previous value.
///
/// Called from the deferred task in `main.rs` after `InferenceIpcServer::start`
/// succeeds. Unlike `OnceLock::set`, this can be called multiple times — the
/// latest value wins. Also publishes the path to the discovery file MCP
/// servers fall back to.
pub fn set_inference_socket_path(path: &str) {
    remember_inference_socket_path(path);
    publish_inference_socket_path(path);
}

/// Record the socket path for this process only. Tests use this: publishing
/// from a test would replace the running editor's discovery file with a
/// path that does not exist (mcp-tool-review KK-23).
pub(crate) fn remember_inference_socket_path(path: &str) {
    let mut guard = match INFERENCE_SOCKET_PATH.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::warn!(
                target: "hkask.inference_socket",
                "INFERENCE_SOCKET_PATH mutex poisoned — recovering via into_inner"
            );
            poisoned.into_inner()
        }
    };
    if !guard.is_empty() && *guard != path {
        tracing::info!(
            target: "hkask.inference_socket",
            old = %*guard,
            new = %path,
            "Inference IPC socket path updated — IPC server restarted"
        );
    }
    *guard = path.to_string();
}

/// Write the socket path to the discovery file in the runtime directory.
fn publish_inference_socket_path(path: &str) {
    // Write the socket path to a well-known file so MCP server child
    // processes that were relaunched with a stale LaunchSpec (missing
    // HKASK_INFERENCE_SOCKET in their env) can discover the socket via the
    // file fallback in `InferenceIpcClient::from_env`. Publication and
    // discovery share ONE resolver (`hkask_inference`'s `runtime_dir`) —
    // pre-fix, publication hardcoded /run/user/1000 while discovery
    // resolved the real UID, so discovery silently failed for every
    // non-1000 user.
    // Publication must use the SAME directory the listener binds in.
    // `inference_socket_dir` falls back to a temp dir when XDG_RUNTIME_DIR
    // is unset; `runtime_dir()` would target /run/user/{uid}/kask, whose
    // parent may not exist, so the write failed and stale-env children
    // could not discover the socket.
    match crate::inference_ipc_server::inference_socket_dir() {
        Ok(dir) => {
            if let Err(error) = std::fs::create_dir_all(&dir) {
                tracing::warn!(
                    target: "hkask.inference_socket",
                    directory = %dir.display(),
                    %error,
                    "Failed to create the inference socket directory — \
                     MCP servers relaunched with stale env will not find the socket"
                );
                return;
            }
            let file_path = dir.join("inference-socket-path");
            if let Err(error) = std::fs::write(&file_path, path) {
                tracing::warn!(
                    target: "hkask.inference_socket",
                    path = %file_path.display(),
                    %error,
                    "Failed to write inference socket path — \
                     MCP servers relaunched with stale env will not find the socket"
                );
            }
        }
        Err(error) => tracing::warn!(
            target: "hkask.inference_socket",
            %error,
            "No inference socket directory resolved — skipping socket-path \
             publication; MCP servers relaunched with stale env will not find the socket"
        ),
    }
}

/// Get the current inference IPC socket path, or `None` if not yet set.
///
/// Called from `kask_server_env()` in `main.rs` when building the env map
/// for MCP server child processes (the former `KaskMcpDescriptor` caller
/// was deleted with the per-project spawn path, 2026-08-29).
#[must_use]
pub fn get_inference_socket_path() -> Option<String> {
    let guard = match INFERENCE_SOCKET_PATH.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::warn!(
                target: "hkask.inference_socket",
                "INFERENCE_SOCKET_PATH mutex poisoned — recovering via into_inner"
            );
            poisoned.into_inner()
        }
    };
    if guard.is_empty() {
        None
    } else {
        Some(guard.clone())
    }
}

/// The admission-to-completion inference timeout in seconds, published to MCP server
/// child processes so IPC clients can align their read deadline with the
/// server's. See `hkask_ipc_wire::inference_ipc::INFERENCE_TIMEOUT_ENV` for the
/// rationale.
static INFERENCE_TIMEOUT_SECS: Mutex<u64> = Mutex::new(0);

/// Set the admission-to-completion timeout (seconds). Replaces any previous
/// value.
///
/// Called from the deferred task in `main.rs` after `LanguageModelInferencePort`
/// is constructed, so the value matches what the server is actually enforcing.
/// Zero means "unset" — `get_inference_timeout_secs` returns `None` for it.
pub fn set_inference_timeout_secs(secs: u64) {
    let mut guard = match INFERENCE_TIMEOUT_SECS.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::warn!(
                target: "hkask.inference_socket",
                "INFERENCE_TIMEOUT_SECS mutex poisoned — recovering via into_inner"
            );
            poisoned.into_inner()
        }
    };
    if *guard != 0 && *guard != secs {
        tracing::info!(
            target: "hkask.inference_socket",
            old = %*guard,
            new = %secs,
            "Inference IPC timeout updated — IPC server restarted"
        );
    }
    *guard = secs;
}

/// Get the admission-to-completion timeout, or `None` if not set or disabled.
/// A disabled server deadline leaves IPC clients using their 600-second
/// transport fallback; it does not disable admission bounds or cancellation.
///
/// Called from the same sites as `get_inference_socket_path` to inject
/// `HKASK_INFERENCE_TIMEOUT_SECS` into MCP server child-process env maps.
#[must_use]
pub fn get_inference_timeout_secs() -> Option<u64> {
    let guard = match INFERENCE_TIMEOUT_SECS.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::warn!(
                target: "hkask.inference_socket",
                "INFERENCE_TIMEOUT_SECS mutex poisoned — recovering via into_inner"
            );
            poisoned.into_inner()
        }
    };
    (*guard != 0).then_some(*guard)
}
