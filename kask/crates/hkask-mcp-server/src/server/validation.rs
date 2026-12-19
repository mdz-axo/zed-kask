//! Input validation — shared sanitization for MCP tool parameters.

use std::io::{Read, Write};
use std::path::PathBuf;

use super::error::McpToolError;

/// A file being written to a contained destination via a temporary sibling.
///
/// The destination is never opened directly: the bytes go to a same-directory
/// temporary file and are atomically renamed over the destination on
/// [`ContainedWriter::commit`]. A pre-existing hardlink at the destination
/// therefore cannot redirect the write to an outside inode, and a symlink
/// swapped in after the containment check is replaced rather than followed.
#[must_use = "call commit() to place the file at its contained destination"]
pub struct ContainedWriter {
    temp: tempfile::NamedTempFile,
    final_path: PathBuf,
    /// Mode of a pre-existing regular destination, preserved across the
    /// atomic replacement. New destinations keep the tempfile's owner-only
    /// mode. Unix-only; Windows uses the platform default ACL.
    #[cfg(unix)]
    destination_mode: Option<u32>,
}

impl ContainedWriter {
    /// Flush the temporary file and atomically place it at the destination.
    pub fn commit(self) -> Result<PathBuf, McpToolError> {
        #[cfg(unix)]
        if let Some(mode) = self.destination_mode {
            use std::os::unix::fs::PermissionsExt;
            self.temp
                .as_file()
                .set_permissions(std::fs::Permissions::from_mode(mode))
                .map_err(|error| {
                    map_io_error(
                        error,
                        &format!(
                            "Cannot preserve permissions on '{}'",
                            self.final_path.display()
                        ),
                    )
                })?;
        }
        self.temp.as_file().sync_all().map_err(|error| {
            map_io_error(
                error,
                &format!("Cannot flush '{}'", self.final_path.display()),
            )
        })?;
        self.temp.persist(&self.final_path).map_err(|error| {
            map_io_error(
                error.error,
                &format!("Cannot place '{}'", self.final_path.display()),
            )
        })?;
        Ok(self.final_path)
    }
}

impl Write for ContainedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.temp.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.temp.flush()
    }
}

/// Shared non-empty and bounded-length checks for caller-named string
/// fields: the identifier and path validators reject the same two
/// degenerate shapes before their field-specific rules.
#[must_use = "result must be used"]
fn validate_nonempty_bounded(name: &str, value: &str, max_len: usize) -> Result<(), McpToolError> {
    if value.is_empty() {
        return Err(McpToolError::invalid_argument(format!(
            "{name} must not be empty"
        )));
    }
    if value.len() > max_len {
        return Err(McpToolError::invalid_argument(format!(
            "{name} exceeds maximum length of {max_len} (got {})",
            value.len()
        )));
    }
    Ok(())
}

/// Validate a string identifier.
/// Validate an identifier (tool name, server name, etc.).
///
/// expect: "The system validates tool input against safety and length constraints"
/// pre:  name and value are non-empty, max_len > 0
/// post: returns Ok(()) if valid (non-empty, ≤max_len, alphanumeric+hyphen+underscore+dot+colon)
/// post: returns Err if invalid
#[must_use = "result must be used"]
pub fn validate_identifier(name: &str, value: &str, max_len: usize) -> Result<(), McpToolError> {
    validate_nonempty_bounded(name, value, max_len)?;
    if !value
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '-' || c == ':')
    {
        return Err(McpToolError::invalid_argument(format!(
            "{name} contains invalid characters (allowed: alphanumeric, _, ., -, :)"
        )));
    }
    Ok(())
}

/// Validate a filesystem path without restricting legitimate filename punctuation.
///
/// expect: "The system validates tool input against safety and length constraints"
/// pre:  name and value are non-empty, max_len > 0
/// post: returns Ok(()) if valid
/// post: returns Err if invalid
#[must_use = "result must be used"]
pub fn validate_path(name: &str, value: &str, max_len: usize) -> Result<(), McpToolError> {
    validate_nonempty_bounded(name, value, max_len)?;
    if value.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(McpToolError::invalid_argument(format!(
            "{name} contains a NUL or control character"
        )));
    }
    if std::path::Path::new(value)
        .components()
        .any(|component| component == std::path::Component::ParentDir)
    {
        return Err(McpToolError::invalid_argument(format!(
            "{name} must not contain parent-directory traversal"
        )));
    }
    Ok(())
}

/// Classify a `std::io::Error` from a caller-facing file operation into the
/// appropriate `McpToolError` kind.
///
/// `NotFound` and `PermissionDenied` are caller-fixable (the user supplied a
/// missing path or lacks access), so they map to `not_found` /
/// `permission_denied` rather than `internal`. Other IO failures remain genuine
/// system errors. This is the canonical per-variant IO-error mapper for MCP
/// tool file operations — reuse it instead of re-implementing
/// `McpToolError::internal(format!("...: {e}"))` (which mis-classifies
/// caller-fixable errors as Internal).
#[must_use = "result must be used"]
pub fn map_io_error(e: std::io::Error, context: &str) -> McpToolError {
    match e.kind() {
        std::io::ErrorKind::NotFound => McpToolError::not_found(format!("{context}: {e}")),
        std::io::ErrorKind::PermissionDenied => {
            McpToolError::permission_denied(format!("{context}: {e}"))
        }
        _ => McpToolError::internal(format!("{context}: {e}")),
    }
}

/// Classify a `tokio::task::JoinError` from a `spawn_blocking` task into the
/// MCP wire-level `McpToolError` kind: cancellation → `unavailable` (the task
/// could not run to completion), panic → `internal` (a bug in the task body).
/// Replaces the blanket `internal(format!("... task failed: {e}"))` that
/// flattened both variants to Internal.
#[must_use = "result must be used"]
pub fn map_join_error(error: tokio::task::JoinError, context: &str) -> McpToolError {
    if error.is_cancelled() {
        McpToolError::unavailable(format!("{context}: task cancelled"))
    } else {
        McpToolError::internal(format!("{context}: {error}"))
    }
}

/// Classify an `hkask_types::InfrastructureError` from a storage-layer query
/// into the MCP wire-level `McpToolError` kind: `NotFound` → `not_found`,
/// database connection failures → `unavailable`, lock poisoning → `internal`
/// (a panic happened while holding the lock), serialization/IO/query failures
/// → `internal`. Replaces the blanket `internal(format!("...: {e}"))` that
/// flattened caller-fixable `NotFound`s and transient connection failures to
/// Internal.
#[must_use = "result must be used"]
pub fn map_infra_error(error: &hkask_types::InfrastructureError, context: &str) -> McpToolError {
    let message = format!("{context}: {error}");
    match error {
        hkask_types::InfrastructureError::NotFound(_) => McpToolError::not_found(message),
        hkask_types::InfrastructureError::Database {
            kind: hkask_types::DatabaseErrorKind::Connection,
            ..
        } => McpToolError::unavailable(message),
        hkask_types::InfrastructureError::Database { .. }
        | hkask_types::InfrastructureError::Serialization(_)
        | hkask_types::InfrastructureError::LockPoisoned
        | hkask_types::InfrastructureError::Io(_) => McpToolError::internal(message),
        // Non-exhaustive enum: future variants stay internal (conservative).
        _ => McpToolError::internal(message),
    }
}

/// `HMemError` → `McpToolError` for guarded transactional writes: the
/// guard's own classified refusal (e.g. a temporal contradiction's
/// `failed_precondition`) passes through unchanged, while storage failures
/// classify through the same canonical mapping as
/// [`map_memory_store_error`].
#[cfg(feature = "storage")]
impl From<hkask_storage::HMemError> for McpToolError {
    fn from(error: hkask_storage::HMemError) -> Self {
        match &error {
            hkask_storage::HMemError::NotFound(_) => {
                McpToolError::not_found(format!("h_mem operation failed: {error}"))
            }
            hkask_storage::HMemError::Infra(infra) => {
                map_infra_error(infra, "h_mem operation failed")
            }
            // An untagged write is a server-side writer defect (write
            // invariant 7), never caller input: internal.
            hkask_storage::HMemError::Untagged { .. } => {
                McpToolError::internal(format!("h_mem operation failed: {error}"))
            }
            // A non-canonical entity key is caller input: the error names
            // the canonical form.
            hkask_storage::HMemError::InvalidEntityKey { .. } => {
                McpToolError::invalid_argument(format!("h_mem operation failed: {error}"))
            }
        }
    }
}

/// Classify a `MemoryStoreError` from a memory-DB operation into the
/// appropriate `McpToolError` kind. Infrastructure variants (HMem/Embedding
/// wrapping an `InfrastructureError`) route through [`map_infra_error`];
/// missing entities and centroid embeddings are `not_found`; remaining
/// embedding failures are `internal`. Canonical mapper shared by the
/// memory-backed corpus and curator servers — reuse it instead of
/// re-implementing per-crate copies.
#[cfg(feature = "memory")]
#[must_use = "result must be used"]
pub fn map_memory_store_error(
    error: hkask_memory::MemoryStoreError,
    context: &str,
) -> McpToolError {
    use hkask_memory::MemoryStoreError;
    match error {
        MemoryStoreError::HMem(hkask_storage::HMemError::NotFound(_)) => {
            McpToolError::not_found(format!("{context}: {error}"))
        }
        MemoryStoreError::HMem(hkask_storage::HMemError::Infra(ref infra)) => {
            map_infra_error(infra, context)
        }
        // An untagged write is a server-side writer defect (write invariant
        // 7), never caller input: internal.
        MemoryStoreError::HMem(hkask_storage::HMemError::Untagged { .. }) => {
            McpToolError::internal(format!("{context}: {error}"))
        }
        MemoryStoreError::HMem(hkask_storage::HMemError::InvalidEntityKey { .. }) => {
            McpToolError::invalid_argument(format!("{context}: {error}"))
        }
        MemoryStoreError::Embedding(hkask_storage::EmbeddingError::NotFound(_)) => {
            McpToolError::not_found(format!("{context}: {error}"))
        }
        MemoryStoreError::Embedding(hkask_storage::EmbeddingError::Infrastructure(ref infra)) => {
            map_infra_error(infra, context)
        }
        MemoryStoreError::NoEmbeddingsForCentroid(_) => {
            McpToolError::not_found(format!("{context}: {error}"))
        }
        // Closed-set validation (canonical contract, operator ruling
        // 2026-10-05): a non-canonical entity key is an invalid argument —
        // the error text itself names the canonical form per class.
        MemoryStoreError::InvalidEntityKey(_) => {
            McpToolError::invalid_argument(format!("{context}: {error}"))
        }

        MemoryStoreError::Embedding(_) => McpToolError::internal(format!("{context}: {error}")),
    }
}

/// Classify a `DatabaseError` from opening a SQLCipher/SQLite database into the
/// appropriate `McpToolError` kind: a passphrase mismatch or key-derivation
/// failure is an auth/credential failure (`permission_denied`) — `KeyDerivation`
/// is raised when `HKASK_DB_PASSPHRASE` is unset/empty, which is a missing
/// credential, not an infrastructure fault; a corrupted DB file is a
/// caller-fixable data problem (`invalid_argument`); SQLite/SQLCipher
/// failures are infrastructure (`internal`).
#[cfg(feature = "storage")]
#[must_use = "result must be used"]
pub fn map_database_error(error: hkask_storage::DatabaseError, context: &str) -> McpToolError {
    use hkask_storage::DatabaseError;
    let message = format!("{context}: {error}");
    match error {
        DatabaseError::NotFound { .. } => McpToolError::not_found(message),
        DatabaseError::PassphraseMismatch(_) => McpToolError::permission_denied(message),
        DatabaseError::KeyDerivation(_) => McpToolError::permission_denied(format!(
            "{message}. Set HKASK_DB_PASSPHRASE to a non-empty passphrase"
        )),
        DatabaseError::Corrupted(_) => McpToolError::invalid_argument(message),
        DatabaseError::Sqlite(_) | DatabaseError::SqlCipher(_) => McpToolError::internal(message),
        _ => McpToolError::internal(message),
    }
}

fn ensure_existing_path(
    path: &std::path::Path,
    label: &str,
    expect_dir: bool,
) -> Result<(), McpToolError> {
    if !path.exists() {
        return Err(McpToolError::not_found(format!(
            "{label} does not exist: {}",
            path.display()
        )));
    }
    let valid_kind = if expect_dir {
        path.is_dir()
    } else {
        path.is_file()
    };
    if !valid_kind {
        let kind_name = if expect_dir { "directory" } else { "file" };
        return Err(McpToolError::invalid_argument(format!(
            "{label} is not a {kind_name}: {}",
            path.display()
        )));
    }
    Ok(())
}

/// Verify that `path` exists on disk (`not_found` when absent) and is a
/// regular file (`invalid_argument` when it is a directory or non-file).
pub fn ensure_existing_file(
    path: impl AsRef<std::path::Path>,
    label: &str,
) -> Result<(), McpToolError> {
    ensure_existing_path(path.as_ref(), label, false)
}

/// Verify that `path` exists on disk (`not_found` when absent) and is a
/// directory (`invalid_argument` when it is a file or non-directory).
pub fn ensure_existing_dir(
    path: impl AsRef<std::path::Path>,
    label: &str,
) -> Result<(), McpToolError> {
    ensure_existing_path(path.as_ref(), label, true)
}

/// Default read size cap for [`read_capped`] (32 MiB). Bounds a hostile or
/// mistaken path from exhausting memory (CWE-400).
///
/// Override: `HKASK_MCP_MAX_READ_BYTES` env var (parsed as u64 bytes).
pub const MAX_READ_BYTES: u64 = 32 * 1024 * 1024;

/// Resolve the effective read size cap from env var or default.
///
/// Reads `HKASK_MCP_MAX_READ_BYTES` and parses as u64 bytes. Falls back to
/// `MAX_READ_BYTES` if unset or unparsable (with a `warn!` on parse failure
/// per `.rules`).
#[must_use]
pub fn resolve_max_read_bytes() -> u64 {
    match std::env::var("HKASK_MCP_MAX_READ_BYTES") {
        Ok(val) => match val.parse::<u64>() {
            Ok(0) => {
                tracing::warn!(
                    target: "hkask.mcp_server",
                    env_var = "HKASK_MCP_MAX_READ_BYTES",
                    value = %val,
                    "Parsed as 0 — using default (a zero cap would reject all reads)"
                );
                MAX_READ_BYTES
            }
            Ok(n) => n,
            Err(_) => {
                tracing::warn!(
                    target: "hkask.mcp_server",
                    env_var = "HKASK_MCP_MAX_READ_BYTES",
                    value = %val,
                    "Failed to parse as u64 — using default"
                );
                MAX_READ_BYTES
            }
        },
        Err(_) => MAX_READ_BYTES,
    }
}

/// Canonicalize `path` for a target that may not exist yet (writes): resolve
/// the nearest existing ancestor, then re-append the remaining components.
/// Reads use `Path::canonicalize` directly (the target must exist).
///
/// Any walked component that exists as a symlink (dangling symlink, where
/// `canonicalize` returned `NotFound` because the target does not exist yet) is
/// rejected so callers that write the returned path without the atomic
/// contained writer cannot be redirected outside the allowed roots (SEC-05).
fn canonicalize_lenient(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    match path.canonicalize() {
        Ok(canonical) => Ok(canonical),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut ancestor = path;
            let mut suffix: Vec<&std::ffi::OsStr> = Vec::new();
            loop {
                if let Ok(meta) = std::fs::symlink_metadata(ancestor)
                    && meta.file_type().is_symlink()
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "refusing dangling symlink '{}' on write path",
                            ancestor.display()
                        ),
                    ));
                }
                match ancestor.parent() {
                    Some(parent) => {
                        if let Some(name) = ancestor.file_name() {
                            suffix.push(name);
                        }
                        ancestor = parent;
                        if ancestor.exists() {
                            break;
                        }
                    }
                    None => return Err(e),
                }
            }
            let mut resolved = ancestor.canonicalize()?;
            for component in suffix.iter().rev() {
                resolved.push(component);
            }
            Ok(resolved)
        }
        Err(e) => Err(e),
    }
}

fn rejection(path: &std::path::Path, root: &std::path::Path, reason: &str) -> McpToolError {
    tracing::warn!(
        target: "hkask.mcp.path_safety",
        path = %path.display(),
        root = %root.display(),
        reason = %reason,
        "Path rejected by containment check — refusing file operation outside the project root"
    );
    McpToolError::invalid_argument(format!(
        "Path '{}' is outside the allowed root '{}': {}",
        path.display(),
        root.display(),
        reason
    ))
}

/// The running server's artifact owner (e.g. `corpus` for `hkask-mcp-corpus`),
/// recorded once by `run_stdio_server`. Writes into the visible artifacts tree
/// are confined to that server's own `{server}-mcp/` folder so every file in
/// `zk-data` names the server that produced it
/// (`standardized-artifact-storage.md` §0).
static ARTIFACT_OWNER: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Record the server whose artifacts this process writes. `server_name` is the
/// binary name (`hkask-mcp-corpus`) or the bare owner (`corpus`).
pub fn set_artifact_owner(server_name: &str) {
    let owner = server_name
        .strip_prefix("hkask-mcp-")
        .unwrap_or(server_name)
        .to_string();
    if let Err(existing) = ARTIFACT_OWNER.set(owner) {
        tracing::warn!(
            target: "hkask.mcp.paths",
            requested = %existing,
            current = ?ARTIFACT_OWNER.get(),
            "Artifact owner already recorded; keeping the first owner"
        );
    }
}

/// The artifacts-tree root this process may write under: the owner's
/// `{server}-mcp/` folder when an owner is recorded, the whole tree otherwise.
fn artifacts_write_root() -> std::path::PathBuf {
    match ARTIFACT_OWNER.get() {
        Some(owner) => hkask_types::agent_paths::resolve_under_artifacts_dir(
            &hkask_types::agent_paths::mcp_artifacts_subdir(owner, ""),
        ),
        None => hkask_types::agent_paths::resolve_artifacts_dir(),
    }
}

/// The data-tree roots this process may write under: its own
/// `mcp/{owner}/` and `agents/{owner}/` subtrees (D28 ownership). Reads stay
/// whole-data-dir; writes do not. With no recorded owner there are no
/// data-dir write roots — a server that never identified itself cannot
/// write the internal tree (fail closed).
fn data_write_roots() -> Vec<std::path::PathBuf> {
    let Some(owner) = ARTIFACT_OWNER.get() else {
        return Vec::new();
    };
    let data_dir = hkask_types::agent_paths::resolve_data_dir();
    vec![
        data_dir.join("mcp").join(owner),
        data_dir.join("agents").join(owner),
    ]
}

/// Contain `path` under an allowed root. The allowed roots are:
/// 1. The process current working directory (the project root when the MCP
///    server is launched per-project via `ContextServerStore`, or zed's
///    launch cwd for the app-global `McpRuntime` spawn).
/// 2. Reads: the whole kask data directory (`HKASK_DATA_DIR` or
///    `~/.local/share/zed-kask`) and the whole artifacts directory
///    (`~/Documents/zk-data`) — another server's output is valid input.
/// 3. Writes: the running server's own `mcp/{owner}/` and `agents/{owner}/`
///    subtrees of the data directory, and its own `{server}-mcp/` folder of
///    the artifacts tree (see `set_artifact_owner`). A server that never
///    recorded an owner has no data-dir write root.
///
/// Canonicalization collapses symlink escapes. Absolute paths like
/// `/etc/passwd` and traversals like `../../escape` are rejected unless they
/// resolve under one of the allowed roots.
fn contain(path: &std::path::Path, write: bool) -> Result<std::path::PathBuf, McpToolError> {
    let cwd = std::env::current_dir()
        .and_then(|cwd| cwd.canonicalize())
        .map_err(|e| McpToolError::internal(format!("Cannot resolve working directory: {e}")))?;

    // Anchor once: a new basename's parent is otherwise the empty path, not CWD.
    let absolute = cwd.join(path);
    let path = absolute.as_path();
    // Collect allowed roots. Reads use the whole data/artifacts trees;
    // writes use only the running server's own subtrees (D28 ownership).
    let mut allowed_roots = vec![cwd];
    if write {
        for root in data_write_roots() {
            // Self-healing: the owner's folders are recreated before they
            // anchor a write, so a user deleting one cannot turn valid
            // writes into rejections.
            if let Err(error) = std::fs::create_dir_all(&root) {
                tracing::warn!(
                    target: "hkask.mcp.paths",
                    path = %root.display(),
                    %error,
                    "Cannot create the server's data folder; writes under it will be rejected"
                );
                continue;
            }
            if let Ok(canonical) = root.canonicalize() {
                allowed_roots.push(canonical);
            }
        }
        let artifacts_root = artifacts_write_root();
        if let Err(error) = std::fs::create_dir_all(&artifacts_root) {
            tracing::warn!(
                target: "hkask.mcp.paths",
                path = %artifacts_root.display(),
                %error,
                "Cannot create the server's artifacts folder; writes under it will be rejected"
            );
        }
        if let Some(artifacts_dir) = artifacts_root.canonicalize().ok() {
            allowed_roots.push(artifacts_dir);
        }
    } else {
        if let Some(data_dir) = hkask_types::agent_paths::resolve_data_dir()
            .canonicalize()
            .ok()
        {
            allowed_roots.push(data_dir);
        }
        if let Some(artifacts_dir) = hkask_types::agent_paths::resolve_artifacts_dir()
            .canonicalize()
            .ok()
        {
            allowed_roots.push(artifacts_dir);
        }
    }

    // CO2-20: resolve leniently and check containment FIRST so any path outside
    // all allowed roots returns the same containment error whether or not it
    // exists (no existence oracle, CWE-200). Only after containment passes do
    // we distinguish a missing read target (`not_found`) from an existing one.
    let resolved = canonicalize_lenient(path).map_err(|e| {
        McpToolError::invalid_argument(format!("Cannot resolve path '{}': {e}", path.display()))
    })?;

    if !allowed_roots.iter().any(|root| resolved.starts_with(root)) {
        let roots_display: Vec<String> = allowed_roots
            .iter()
            .map(|r| r.display().to_string())
            .collect();
        return Err(rejection(
            path,
            &allowed_roots[0],
            &format!(
                "path escapes all allowed roots: {}",
                roots_display.join(", ")
            ),
        ));
    }
    if !write {
        let canonical = resolved.canonicalize().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                McpToolError::not_found(format!("Path does not exist: '{}'", resolved.display()))
            } else {
                McpToolError::invalid_argument(format!(
                    "Cannot resolve path '{}': {e}",
                    resolved.display()
                ))
            }
        })?;
        if !allowed_roots.iter().any(|root| canonical.starts_with(root)) {
            let roots_display: Vec<String> = allowed_roots
                .iter()
                .map(|r| r.display().to_string())
                .collect();
            return Err(rejection(
                path,
                &allowed_roots[0],
                &format!(
                    "path escapes all allowed roots: {}",
                    roots_display.join(", ")
                ),
            ));
        }
        return Ok(canonical);
    }
    Ok(resolved)
}

/// Resolve a caller-supplied write target, rejecting anything outside the
/// allowed roots (CWE-73). The target need not exist yet; relative paths,
/// including new basenames, are resolved against the server's CWD.
#[must_use = "result must be used"]
pub fn contain_for_write(path: &str) -> Result<std::path::PathBuf, McpToolError> {
    contain(std::path::Path::new(path), true)
}

/// Write `bytes` to a caller-supplied path under containment.
///
/// `contain_for_write` resolves and checks the path first. A final-component
/// symlink is refused explicitly; otherwise the bytes go to a same-directory
/// temporary file and are atomically renamed over the destination. This closes
/// both the final-component symlink swap and the hardlink case where opening
/// the destination with `O_NOFOLLOW` would still follow the hardlink to an
/// outside inode. Returns the contained path written.
///
/// Residual window, documented: an intermediate DIRECTORY component swapped
/// for a symlink after the check is still followed — full protection needs an
/// `openat(2)` component walk, which this deliberately is not.
pub fn write_contained(path: &str, bytes: &[u8]) -> Result<std::path::PathBuf, McpToolError> {
    let mut writer = open_contained_for_write(path)?;
    writer
        .write_all(bytes)
        .map_err(|error| map_io_error(error, "Cannot write the contained file"))?;
    writer.commit()
}

/// Open a caller-supplied write destination as an atomic streaming writer
/// under the same containment discipline as [`write_contained`].
///
/// Export paths that write many bytes (bundle parts, archives) need a
/// streaming sink rather than a single byte slice. The destination is not
/// opened directly: a same-directory temporary file receives the bytes and
/// [`ContainedWriter::commit`] atomically renames it over the destination.
#[must_use = "result must be used"]
pub fn open_contained_for_write(path: &str) -> Result<ContainedWriter, McpToolError> {
    let contained = contain_for_write(path)?;
    if let Ok(metadata) = std::fs::symlink_metadata(&contained)
        && metadata.file_type().is_symlink()
    {
        return Err(McpToolError::invalid_argument(format!(
            "refusing to write '{}': the destination is a symlink — \
             write to its target or remove the link",
            contained.display()
        )));
    }
    let parent = contained.parent().ok_or_else(|| {
        McpToolError::invalid_argument(format!(
            "Cannot write '{}': destination has no parent directory",
            contained.display()
        ))
    })?;
    #[cfg(unix)]
    let destination_mode = std::fs::symlink_metadata(&contained)
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|metadata| {
            use std::os::unix::fs::PermissionsExt;
            metadata.permissions().mode() & 0o777
        });
    let temp = tempfile::Builder::new()
        .prefix(".hkask-write-")
        .tempfile_in(parent)
        .map_err(|error| map_io_error(error, &format!("Cannot write '{}'", contained.display())))?;
    Ok(ContainedWriter {
        temp,
        final_path: contained,
        #[cfg(unix)]
        destination_mode,
    })
}

/// Resolve a caller-supplied read path, rejecting anything outside the
/// project root (CWE-22/CWE-200). The target must exist.
#[must_use = "result must be used"]
pub fn contain_for_read(path: &str) -> Result<std::path::PathBuf, McpToolError> {
    contain(std::path::Path::new(path), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// expect: "A symlink planted on the write destination between the
    /// containment check and the open is refused, not followed" [P4]
    /// (repair-plan F4's symlink-race ask: the final component is checked
    /// again immediately before the atomic rename, and a swapped link is
    /// refused as invalid_argument rather than followed).
    #[test]
    #[cfg(unix)]
    fn write_contained_refuses_a_final_component_symlink() -> Result<(), Box<dyn std::error::Error>>
    {
        // Fixtures must live inside an allowed root (the crate dir for tests);
        // the symlink TARGET may be anywhere — the refusal happens at open.
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let outside = tempfile::tempdir()?;
        let real_target = outside.path().join("escaped.txt");
        // The destination inside the contained root is a symlink pointing out.
        let symlinked = dir.path().join("output.txt");
        std::os::unix::fs::symlink(&real_target, &symlinked)?;

        let contained_root = dir.path().to_string_lossy().to_string();
        let destination = format!("{contained_root}/output.txt");
        let error = write_contained(&destination, b"payload").expect_err("symlink refused");
        assert_eq!(
            error.kind,
            hkask_types::McpErrorKind::InvalidArgument,
            "the refusal is a caller-input problem: {error}"
        );
        assert!(
            error.to_string().contains("symlink"),
            "message names the refusal: {error}"
        );
        // The escape never happened: the outside target was not created.
        assert!(
            !real_target.exists(),
            "the symlinked write must not have reached the outside target"
        );
        Ok(())
    }

    /// expect: "A hardlink at the destination cannot redirect a contained write
    /// to an outside inode" [P4]
    #[test]
    #[cfg(unix)]
    fn write_contained_replaces_a_hardlink_without_touching_the_outside_inode()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        // The hardlink must stay on one filesystem; the distinct directory
        // stands in for an outside location while satisfying that constraint.
        let outside = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let outside_target = outside.path().join("outside.txt");
        std::fs::write(&outside_target, b"outside-original")?;
        let destination = dir.path().join("output.txt");
        std::fs::hard_link(&outside_target, &destination)?;

        let written = write_contained(&destination.to_string_lossy(), b"safe")?;
        assert_eq!(written, destination);
        assert_eq!(std::fs::read(&destination)?, b"safe");
        assert_eq!(
            std::fs::read(&outside_target)?,
            b"outside-original",
            "the outside hardlink target must keep its original bytes"
        );
        Ok(())
    }

    /// expect: "contain_for_write itself refuses a dangling symlink pointing
    /// outside the allowed root (SEC-05), protecting callers that do not use
    /// write_contained's atomic writer." [P4]
    #[test]
    #[cfg(unix)]
    fn contain_for_write_refuses_dangling_symlink_escape() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let outside = tempfile::tempdir()?;
        let outside_target = outside.path().join("escaped-new.jsonl");
        let symlinked = dir.path().join("out.jsonl");
        std::os::unix::fs::symlink(&outside_target, &symlinked)?;

        let err = contain_for_write(&symlinked.to_string_lossy())
            .expect_err("dangling symlink must be refused by contain_for_write");
        assert_eq!(err.kind, hkask_types::McpErrorKind::InvalidArgument);
        assert!(
            err.to_string().contains("symlink"),
            "error should name the symlink refusal: {err}"
        );
        Ok(())
    }

    /// expect: "A symlink whose target is INSIDE the allowed root still works —
    /// canonicalize resolves it at check time, so the atomic writer places
    /// the real file, not the link" [P4] (the legitimate-use boundary of the
    /// F4 fix: only the check-to-open RACE refuses, not operator symlinks).
    #[test]
    #[cfg(unix)]
    fn write_contained_follows_a_symlink_resolved_to_an_inside_root_target()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let real = dir.path().join("real.txt");
        std::fs::write(&real, b"before")?;
        let link = dir.path().join("link.txt");
        std::os::unix::fs::symlink(&real, &link)?;

        let written = write_contained(&link.to_string_lossy(), b"after")?;
        // The write landed on the symlink's RESOLVED target.
        assert_eq!(std::fs::read(&real)?, b"after");
        assert_eq!(written, real.canonicalize()?);
        Ok(())
    }

    /// expect: "Atomic replacement preserves an existing destination's
    /// permissions and gives a new destination an owner-only mode" [P4]
    #[test]
    #[cfg(unix)]
    fn write_contained_preserves_existing_mode_and_protects_new_files()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let existing = dir.path().join("existing.txt");
        std::fs::write(&existing, b"before")?;
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o640))?;

        write_contained(&existing.to_string_lossy(), b"after")?;
        assert_eq!(
            std::fs::metadata(&existing)?.permissions().mode() & 0o777,
            0o640
        );

        let new_file = dir.path().join("new.txt");
        write_contained(&new_file.to_string_lossy(), b"new")?;
        assert_eq!(
            std::fs::metadata(&new_file)?.permissions().mode() & 0o777,
            0o600
        );
        Ok(())
    }

    /// expect: "A normal contained write still lands" [P4]
    #[test]
    fn write_contained_writes_a_plain_destination() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let destination = dir.path().join("output.txt");
        let written = write_contained(&destination.to_string_lossy(), b"payload")?;
        assert_eq!(std::fs::read(&written)?, b"payload");
        Ok(())
    }

    /// Run this test's child branch in an isolated subprocess — the shared
    /// parent tail of the env-sensitive containment tests: a fresh tempdir
    /// with the caller's subdirectories, the current executable re-invoked
    /// with `--exact <test_name>` from `work/`, the child marker env var
    /// set, and the data/artifacts roots redirected into the tempdir. The
    /// child branch's assertions are each test's own; the harness asserts
    /// the child exited 0, surfacing its output on failure.
    #[allow(
        clippy::disallowed_methods,
        reason = "isolated synchronous test subprocess; never runs on GPUI"
    )]
    fn run_child_exact(
        child_env: &'static str,
        test_name: &str,
        dirs: &[&str],
    ) -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        for name in dirs {
            std::fs::create_dir(directory.path().join(name))?;
        }
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", test_name])
            .current_dir(directory.path().join("work"))
            .env(child_env, "1")
            .env("HKASK_DATA_DIR", directory.path().join("data"))
            .env("HKASK_ARTIFACTS_DIR", directory.path().join("artifacts"))
            .output()?;
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    /// expect: "New relative outputs work without weakening path containment" [P4]
    #[test]
    fn relative_write_paths_preserve_containment() -> Result<(), Box<dyn std::error::Error>> {
        const CHILD: &str = "HKASK_RELATIVE_WRITE_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let cwd = std::env::current_dir()?.canonicalize()?;
            for name in ["output.txt", "new/nested/output.txt"] {
                let destination = contain_for_write(name).expect("new relative output");
                assert_eq!(destination, cwd.join(name));
                assert_eq!(
                    destination,
                    contain_for_write(&format!("./{name}")).expect("dot-prefixed output")
                );
                assert_eq!(
                    destination,
                    contain_for_write(cwd.join(name).to_str().expect("UTF-8 test path"))
                        .expect("absolute output")
                );
                std::fs::create_dir_all(destination.parent().expect("parent"))?;
                std::fs::write(&destination, "output")?;
                assert_eq!(
                    contain_for_write(name).expect("existing output"),
                    destination
                );
                assert_eq!(contain_for_read(name).expect("existing input"), destination);
            }
            assert!(contain_for_write("../outside/escape.txt").is_err());
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink("../outside", "escape")?;
                assert!(contain_for_write("escape/output.txt").is_err());
                assert!(contain_for_write("escape/nested/output.txt").is_err());
            }
            return Ok(());
        }
        // Only the child changes CWD/env; other tests retain their process state.
        run_child_exact(
            CHILD,
            "server::validation::tests::relative_write_paths_preserve_containment",
            &["work", "outside", "data", "artifacts"],
        )
    }

    /// A server may write only inside its own `{server}-mcp/` folder of the
    /// visible artifacts tree; the tree's top level and other servers' folders
    /// are rejected, while reads across the whole tree stay allowed
    /// (standardized-artifact-storage §0, operator ruling 2026-09-24).
    #[test]
    fn artifact_writes_are_confined_to_the_owning_server() -> Result<(), Box<dyn std::error::Error>>
    {
        const CHILD: &str = "HKASK_ARTIFACT_OWNER_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let artifacts = hkask_types::agent_paths::resolve_artifacts_dir();
            let other = artifacts.join("media-mcp").join("generated");
            std::fs::create_dir_all(&other)?;
            std::fs::write(other.join("input.txt"), "input")?;
            set_artifact_owner("hkask-mcp-corpus");

            let own = artifacts.join("corpus-mcp").join("qa").join("out.jsonl");
            assert!(
                contain_for_write(own.to_str().ok_or("utf-8")?).is_ok(),
                "the owner's folder accepts writes, and is created on demand"
            );
            for path in [
                artifacts.join("loose-folder").join("out.jsonl"),
                artifacts.join("out.jsonl"),
                other.join("out.jsonl"),
            ] {
                assert!(
                    contain_for_write(path.to_str().ok_or("utf-8")?).is_err(),
                    "write outside corpus-mcp/ must be rejected: {}",
                    path.display()
                );
            }
            assert!(
                contain_for_read(other.join("input.txt").to_str().ok_or("utf-8")?).is_ok(),
                "reads may use another server's output"
            );
            return Ok(());
        }
        run_child_exact(
            CHILD,
            "server::validation::tests::artifact_writes_are_confined_to_the_owning_server",
            &["work", "data", "artifacts"],
        )
    }

    /// D28-1: a server may write only inside its own `mcp/{owner}/` and
    /// `agents/{owner}/` subtrees of the data dir; other servers' DBs and
    /// the data-dir top level are rejected, while reads stay whole-tree.
    #[test]
    fn data_writes_are_confined_to_the_owning_server() -> Result<(), Box<dyn std::error::Error>> {
        const CHILD: &str = "HKASK_DATA_OWNER_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let data = hkask_types::agent_paths::resolve_data_dir();
            let other = data.join("mcp").join("media");
            std::fs::create_dir_all(&other)?;
            std::fs::write(other.join("input.txt"), "input")?;
            set_artifact_owner("hkask-mcp-corpus");

            for own in [
                data.join("mcp").join("corpus").join("qa").join("out.jsonl"),
                data.join("agents").join("corpus").join("agent.db"),
            ] {
                assert!(
                    contain_for_write(own.to_str().ok_or("utf-8")?).is_ok(),
                    "the owner's subtree accepts writes: {}",
                    own.display()
                );
            }
            for path in [
                data.join("mcp").join("media").join("out.db"),
                data.join("agents").join("curator").join("curator.db"),
                data.join("loose.db"),
            ] {
                assert!(
                    contain_for_write(path.to_str().ok_or("utf-8")?).is_err(),
                    "write outside the owner's subtrees must be rejected: {}",
                    path.display()
                );
            }
            assert!(
                contain_for_read(other.join("input.txt").to_str().ok_or("utf-8")?).is_ok(),
                "reads may use another server's data"
            );
            return Ok(());
        }
        run_child_exact(
            CHILD,
            "server::validation::tests::data_writes_are_confined_to_the_owning_server",
            &["work", "data", "artifacts"],
        )
    }

    /// A server that never recorded an owner cannot write the internal data
    /// tree at all (fail closed); reads remain whole-tree.
    #[test]
    fn data_writes_require_a_recorded_owner() -> Result<(), Box<dyn std::error::Error>> {
        const CHILD: &str = "HKASK_DATA_OWNER_REQUIRED_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let data = hkask_types::agent_paths::resolve_data_dir();
            let target = data.join("mcp").join("corpus").join("out.db");
            assert!(
                contain_for_write(target.to_str().ok_or("utf-8")?).is_err(),
                "no owner means no data-dir write root"
            );
            return Ok(());
        }
        run_child_exact(
            CHILD,
            "server::validation::tests::data_writes_require_a_recorded_owner",
            &["work", "data", "artifacts"],
        )
    }

    /// The containment must accept paths under the CWD (the project root
    /// when launched per-project). This is the pre-existing behavior the
    /// multi-root change must preserve.
    #[test]
    fn contain_accepts_cwd_relative_path() {
        // The test binary's CWD is the crate root — a relative path under it
        // must resolve and be accepted.
        let result = contain_for_read("Cargo.toml");
        assert!(result.is_ok(), "relative path under CWD must be accepted");
    }

    /// The containment must accept absolute paths under the CWD.
    #[test]
    fn contain_accepts_absolute_cwd_path() {
        let cwd = std::env::current_dir().expect("cwd must resolve");
        let target = cwd.join("Cargo.toml");
        let result = contain_for_read(target.to_str().expect("utf-8 path"));
        assert!(result.is_ok(), "absolute path under CWD must be accepted");
    }

    /// The containment must accept paths under the kask data dir (D28 —
    /// where MCP server DBs live). This is the new behavior.
    #[test]
    fn contain_accepts_data_dir_path() {
        let data_dir = hkask_types::agent_paths::resolve_data_dir();
        // The data dir itself may not exist in the test environment; create
        // a temp marker file to canonicalize against.
        std::fs::create_dir_all(&data_dir).expect("data dir must be creatable");
        let marker = data_dir.join(".containment-test-marker");
        std::fs::write(&marker, b"test").expect("marker must be writable");
        let result = contain_for_read(marker.to_str().expect("utf-8 path"));
        std::fs::remove_file(&marker).ok();
        assert!(result.is_ok(), "path under data dir must be accepted");
    }

    /// The containment must accept paths under the kask artifacts dir (D28 —
    /// where user-facing artifacts live). This is the new behavior.
    #[test]
    fn contain_accepts_artifacts_dir_path() {
        let artifacts_dir = hkask_types::agent_paths::resolve_artifacts_dir();
        std::fs::create_dir_all(&artifacts_dir).expect("artifacts dir must be creatable");
        let marker = artifacts_dir.join(".containment-test-marker");
        std::fs::write(&marker, b"test").expect("marker must be writable");
        let result = contain_for_read(marker.to_str().expect("utf-8 path"));
        std::fs::remove_file(&marker).ok();
        assert!(result.is_ok(), "path under artifacts dir must be accepted");
    }

    /// The containment must reject paths outside all allowed roots —
    /// e.g. `/etc/passwd` (CWE-22).
    #[test]
    fn contain_rejects_etc_passwd() {
        let result = contain_for_read("/etc/passwd");
        assert!(result.is_err(), "/etc/passwd must be rejected");
    }

    /// The containment must reject traversal escapes (CWE-73).
    #[test]
    fn contain_rejects_traversal_escape() {
        // `..` from the CWD lands outside the CWD; unless the parent happens
        // to be the data dir or artifacts dir (it is not — it's the workspace
        // root containing all crates), this must be rejected.
        let result = contain_for_read("../../../etc/passwd");
        assert!(result.is_err(), "traversal escape must be rejected");
    }

    /// The containment must reject nonexistent paths (read mode requires
    /// the target to exist for canonicalization).
    #[test]
    fn contain_rejects_nonexistent_read_path() {
        // Outside all allowed roots: same containment refusal (no existence oracle).
        let outside = contain_for_read("/definitely/does/not/exist.txt")
            .expect_err("nonexistent outside read path must be rejected");
        assert_eq!(outside.kind, hkask_types::McpErrorKind::InvalidArgument);

        // Inside an allowed root (CWD): clearly reported as NotFound (CO2-20).
        let inside = contain_for_read("definitely-does-not-exist-co2-20.txt")
            .expect_err("nonexistent inside read path must be NotFound");
        assert_eq!(inside.kind, hkask_types::McpErrorKind::NotFound);
    }
}

/// Read a caller-supplied file with containment and a size cap, so a hostile
/// or mistaken path cannot exfiltrate arbitrary files (CWE-200) or exhaust
/// memory (CWE-400). Combines [`contain_for_read`] with a metadata size check
/// before the read.
#[must_use = "result must be used"]
pub fn read_capped(path: &str, max_bytes: u64) -> Result<Vec<u8>, McpToolError> {
    let resolved = contain_for_read(path)?;
    let metadata = std::fs::metadata(&resolved)
        .map_err(|e| map_io_error(e, &format!("Cannot stat file '{}'", resolved.display())))?;
    if metadata.len() > max_bytes {
        tracing::warn!(
            target: "hkask.mcp.path_safety",
            path = %resolved.display(),
            size = metadata.len(),
            cap = max_bytes,
            "Read rejected — file exceeds size cap"
        );
        return Err(McpToolError::invalid_argument(format!(
            "File '{}' is {} bytes, exceeding the {} byte read cap",
            resolved.display(),
            metadata.len(),
            max_bytes
        )));
    }
    // The metadata check above is only a fast path: the file can grow before
    // or during the read. Bound the actual read so a growing file cannot
    // allocate past the cap.
    let file = std::fs::File::open(&resolved)
        .map_err(|e| map_io_error(e, &format!("Failed to read file '{}'", path)))?;
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| map_io_error(e, &format!("Failed to read file '{}'", path)))?;
    if bytes.len() as u64 > max_bytes {
        tracing::warn!(
            target: "hkask.mcp.path_safety",
            path = %resolved.display(),
            cap = max_bytes,
            "Read rejected — file grew past the size cap during read"
        );
        return Err(McpToolError::invalid_argument(format!(
            "File '{}' exceeds the {} byte read cap",
            resolved.display(),
            max_bytes
        )));
    }
    Ok(bytes)
}
