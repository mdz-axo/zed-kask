//! Database connection with SQLCipher encryption.
//!
//! Uses SQLCipher's native passphrase KDF: `PRAGMA key = '<passphrase>'`
//! derives the page key via PBKDF2 inside SQLCipher, and the salt lives in
//! the DB file header — no external key material, no custom KDF.
//!
//! # Architecture
//!
//! ```text
//! Database::open(path, passphrase)  →  validates passphrase, no SQLite connection
//! Database::sqlite_pool()           →  creates r2d2 pool with encryption + WAL + schema
//! ```rust,no_run
//!
//! `open()` handles file infrastructure. `sqlite_pool()` handles everything
//! SQLite-related. One path for each. No dual-path bugs. A composition-root
//! `DatabaseRegistry` makes every opener of one canonical path share the
//! same pool.

use thiserror::Error;

/// How long a pool waits for a connection before giving up. SQLCipher
/// establishment is KDF-bound and can take seconds under CPU saturation;
/// the r2d2 default (30 s) produced spurious pool-build failures, so both
/// pools wait this long. Named 2026-12-01 (audit K-008).
const POOL_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// `busy_timeout` (milliseconds) for the read-only pool per-connection
/// PRAGMA. NOTE (audit K-008): the writable pool gets its busy_timeout from
/// `WAL_PRAGMA_BATCH` (5_000 ms) instead — deliberately asymmetric? A
/// reader waiting out a long writer makes sense; a writer waiting 120 s
/// does not. No operator ruling on record; values unchanged, flagged not
/// unified.
const READ_ONLY_BUSY_TIMEOUT_MS: u64 = 120_000;

/// STO-1: create a directory owner-only (0700) on Unix; the platform
/// default elsewhere.
#[cfg(unix)]
pub(crate) fn create_private_dir_all(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700).create(path)
}

#[cfg(not(unix))]
pub(crate) fn create_private_dir_all(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)
}

/// STO-1: create a file owner-only (0600) on Unix if it does not already
/// exist; the platform default elsewhere. An existing file is never opened
/// here. Closing any descriptor for a database file releases the calling
/// process's POSIX fcntl locks on it, so opening (and immediately closing)
/// an existing DB outside SQLite would silently drop the locks held by this
/// process's live connections. Another process could then conclude the
/// database is unused and unlink the live WAL/SHM — the 2026-12-06 curator
/// incident. `create_new(true)` also makes the claim atomic.
pub(crate) fn create_private_file(path: &std::path::Path) -> std::io::Result<()> {
    match create_new_private_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

/// STO-5: atomically claim a new file, refusing any existing directory
/// entry (including a dangling symlink). Owner-only (0600) on Unix.
#[cfg(unix)]
pub(crate) fn create_new_private_file(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map(|_| ())
}

#[cfg(not(unix))]
pub(crate) fn create_new_private_file(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map(|_| ())
}

/// Main registry DB page-cache tuning (performance policy, not a SQLite
/// requirement). `mmap_size` is bytes; `cache_size` is KiB (the PRAGMA takes
/// a negative KiB value); `wal_autocheckpoint` is pages.
const REGISTRY_MMAP_SIZE_BYTES: u64 = 256 * 1024 * 1024;
const REGISTRY_CACHE_SIZE_KIB: u64 = 64 * 1024;
const REGISTRY_WAL_AUTOCHECKPOINT_PAGES: u64 = 256;

/// SQLite's connection is dropped before its lease. Keeping the lease on the
/// pool manager alone is insufficient: r2d2 drops that manager before idle
/// connections, and background pool workers can outlive the public pool handle.
pub struct LeasedSqliteConnection {
    connection: rusqlite::Connection,
    _lease: Option<std::sync::Arc<std::fs::File>>,
}

impl std::ops::Deref for LeasedSqliteConnection {
    type Target = rusqlite::Connection;
    fn deref(&self) -> &Self::Target {
        &self.connection
    }
}

impl std::ops::DerefMut for LeasedSqliteConnection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.connection
    }
}

/// A pool connection failure carrying the database path it belongs to.
/// r2d2's default `LoggingErrorHandler` logs only the manager error's
/// `Display`; for a bare `rusqlite::Error` that is a pathless
/// `disk I/O error` — the 2026-12-06 incident's 42 log lines could not be
/// attributed to a database. Carrying the path in the error makes every
/// r2d2 log line (and the `last_error` surfaced on pool timeout) name its
/// file.
#[derive(Debug, Error)]
#[error("{path}: {source}")]
pub struct SqlitePoolError {
    path: String,
    #[source]
    source: rusqlite::Error,
}

/// r2d2 manager whose connections retain the optional maintenance lease.
/// Unencrypted file and in-memory pools use the same type without a lease.
pub struct SqliteConnectionManager {
    inner: r2d2_sqlite::SqliteConnectionManager,
    lease: Option<std::sync::Arc<std::fs::File>>,
    path: String,
}

impl SqliteConnectionManager {
    pub fn file(path: impl AsRef<std::path::Path>) -> Self {
        let path = path.as_ref();
        Self {
            inner: r2d2_sqlite::SqliteConnectionManager::file(path),
            lease: None,
            path: path.to_string_lossy().into_owned(),
        }
    }

    pub fn with_flags(self, flags: rusqlite::OpenFlags) -> Self {
        Self {
            inner: self.inner.with_flags(flags),
            ..self
        }
    }

    pub fn memory() -> Self {
        Self {
            inner: r2d2_sqlite::SqliteConnectionManager::memory(),
            lease: None,
            path: ":memory:".to_string(),
        }
    }

    pub fn with_init<F>(self, initialize: F) -> Self
    where
        F: Fn(&mut rusqlite::Connection) -> rusqlite::Result<()> + Send + Sync + 'static,
    {
        Self {
            inner: self.inner.with_init(initialize),
            ..self
        }
    }

    fn with_lease(mut self, lease: std::sync::Arc<std::fs::File>) -> Self {
        self.lease = Some(lease);
        self
    }
}

impl r2d2::ManageConnection for SqliteConnectionManager {
    type Connection = LeasedSqliteConnection;
    type Error = SqlitePoolError;

    fn connect(&self) -> Result<Self::Connection, Self::Error> {
        Ok(LeasedSqliteConnection {
            connection: self.inner.connect().map_err(|source| SqlitePoolError {
                path: self.path.clone(),
                source,
            })?,
            _lease: self.lease.clone(),
        })
    }

    fn is_valid(&self, connection: &mut Self::Connection) -> Result<(), Self::Error> {
        self.inner
            .is_valid(&mut connection.connection)
            .map_err(|source| SqlitePoolError {
                path: self.path.clone(),
                source,
            })
    }

    fn has_broken(&self, connection: &mut Self::Connection) -> bool {
        self.inner.has_broken(&mut connection.connection)
    }
}

/// Default embedding dimension (configurable via HKASK_EMBEDDING_DIM).
///
/// This is the MRL truncation width embed requests ask for via the
/// `dimensions` parameter — NOT the embedding model's native width. Since the
/// 2026-09-28 migration to Qwen3-Embedding-8B (native 4096), the width stays
/// 1024 so width-bound vec0 tables keep receiving fitting vectors; a store
/// built before the migration keeps its schema and only its embedding ROWS
/// changed model space (stale rows are purged, not reinterpreted).
pub(crate) const DEFAULT_EMBEDDING_DIM: usize = 1024;
pub fn embedding_dim() -> usize {
    match std::env::var("HKASK_EMBEDDING_DIM") {
        Ok(raw) => match raw.parse::<usize>() {
            Ok(dim) if dim > 0 => dim,
            _ => {
                tracing::warn!(
                    target: "reg.storage",
                    value = %raw,
                    fallback = DEFAULT_EMBEDDING_DIM,
                    "HKASK_EMBEDDING_DIM malformed or non-positive; using default",
                );
                DEFAULT_EMBEDDING_DIM
            }
        },
        Err(_) => DEFAULT_EMBEDDING_DIM,
    }
}

/// The C extension-init signature shared by the real symbol and the test
/// failure injector.
type Sqlite3ExtInitFn = unsafe extern "C" fn(
    *mut rusqlite::ffi::sqlite3,
    *mut *mut std::os::raw::c_char,
    *const rusqlite::ffi::sqlite3_api_routines,
) -> std::os::raw::c_int;

/// Load the sqlite-vec extension into a single connection.
///
/// Per-connection loading avoids `sqlite3_auto_extension`, whose
/// process-global registration is deprecated on Apple platforms and is a
/// known teardown-segfault source (the sqlite-vec author reports unreliable
/// segfaults from the auto-extension path). Scoping the extension's lifetime
/// to each connection means its state is torn down with the connection, not
/// orphaned at process exit. Must run BEFORE schema init, which creates
/// `vec0` virtual tables.
///
/// SAFETY: `sqlite3_vec_init` is the canonical C entry point
/// `int sqlite3_vec_init(sqlite3*, char**, const sqlite3_api_routines*)`.
/// The `sqlite_vec` crate declares it with no Rust args, so the C symbol is
/// declared here with its real typed signature instead of transmuting a
/// zero-arg function pointer. The error out-parameter is caller-owned and
/// initialized to NULL as SQLite's extension contract requires; any returned
/// message is copied and released with `sqlite3_free`.
#[allow(unsafe_code)]
pub(crate) fn init_sqlite_vec_on(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    #[link(name = "sqlite_vec0")]
    unsafe extern "C" {
        #[link_name = "sqlite3_vec_init"]
        fn sqlite3_vec_init_typed(
            db: *mut rusqlite::ffi::sqlite3,
            error_message: *mut *mut std::os::raw::c_char,
            api: *const rusqlite::ffi::sqlite3_api_routines,
        ) -> std::os::raw::c_int;
    }

    // SAFETY: the connection is live for the duration of the call.
    let db = unsafe { conn.handle() };
    call_sqlite_vec_init(sqlite3_vec_init_typed, db)
}

/// Invoke an extension initializer with a valid error out-parameter. Kept
/// separate so a controlled failing initializer can exercise the error path.
#[allow(unsafe_code)]
fn call_sqlite_vec_init(
    init_fn: Sqlite3ExtInitFn,
    db: *mut rusqlite::ffi::sqlite3,
) -> rusqlite::Result<()> {
    use std::ffi::CStr;

    let mut error_message: *mut std::os::raw::c_char = std::ptr::null_mut();
    // SAFETY: `db` is a live connection handle owned by the caller. The
    // out-parameter points at a writable local initialized to NULL, and the
    // API-routines argument is NULL for the static-link invocation.
    let rc = unsafe { init_fn(db, &mut error_message, std::ptr::null()) };
    let message = if error_message.is_null() {
        None
    } else {
        // SAFETY: SQLite's extension contract returns a NUL-terminated string
        // allocated by sqlite3_malloc. Copy before releasing it below.
        let copied = unsafe { CStr::from_ptr(error_message) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: `error_message` is the non-null sqlite3_malloc allocation
        // returned through the out-parameter, released exactly once.
        unsafe { rusqlite::ffi::sqlite3_free(error_message.cast()) };
        Some(copied)
    };

    if rc != rusqlite::ffi::SQLITE_OK {
        let detail = message
            .filter(|message| !message.is_empty())
            .map(|message| format!(": {message}"))
            .unwrap_or_default();
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rc),
            Some(format!("sqlite3_vec_init failed (rc={rc}){detail}")),
        ));
    }
    Ok(())
}

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum DatabaseError {
    #[error("Database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("SQLCipher error: {0}")]
    SqlCipher(String),
    #[error("Key derivation error: {0}")]
    KeyDerivation(String),
    #[error("Passphrase mismatch — database was encrypted with a different passphrase: {0}")]
    PassphraseMismatch(String),
    #[error("Corrupted database — file is not a valid SQLite database: {0}")]
    Corrupted(String),
    #[error("Database does not exist: {path}")]
    NotFound { path: String },
    #[error("Database inventory is unavailable: {0}")]
    Inventory(String),
    #[error("Database maintenance lease unavailable for {path}: {reason}")]
    MaintenanceLease { path: String, reason: String },
    #[error("Database vec_embeddings migration required for {path}: {reason}")]
    MigrationRequired { path: String, reason: String },
    #[error("Read-only database open failed for {path}: {reason}")]
    ReadOnlyOpen { path: String, reason: String },
    #[error("Operation is not available on a read-only database: {0}")]
    ReadOnlyOperation(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DatabaseAccess {
    ReadWrite,
    ReadWriteExisting,
    /// Sealed retrieval: `mode=ro&immutable=1`, no WAL, no writes.
    ReadOnly,
    /// Live retrieval: `SQLITE_OPEN_READ_ONLY` without `immutable`, so a
    /// WAL-mode database is read correctly, but with `query_only` and no
    /// schema, lease, inventory, or migration writes (CORP-2).
    ReadOnlyLive,
}

/// The journal sidecar that marks a possibly-live database (`-wal`,
/// `-shm`, or a hot `-journal`) — the immutable read-only open assumes
/// the file never changes, so its presence is warned, not refused
/// (operator ruling 2026-11-07, dual-axis review T4; the sealed federated
/// sources the open is designed for are never written while open).
fn journal_sidecar(path: &str) -> Option<String> {
    ["-wal", "-shm", "-journal"]
        .iter()
        .map(|suffix| format!("{path}{suffix}"))
        .find(|sidecar| std::path::Path::new(sidecar).exists())
}

fn immutable_sqlite_uri(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b':' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(byte))
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    format!("file:{encoded}?mode=ro&immutable=1")
}

/// One pool per database file per process.
///
/// A `Database` facade is cheap, but each `sqlite_pool()` used to build an
/// independent r2d2 pool. Two pools on one file in one process are not just
/// waste: they are the enabling condition for the 2026-12-06 curator
/// corruption, because process-level POSIX lock state and WAL ownership are
/// shared across pools in ways independent pool creation cannot see.
///
/// A `DatabaseRegistry` is created by the composition root (one per process
/// per user) and passed to every opener. The first open of a canonical path
/// builds the pool; every later opener of that path clones the same pool.
/// The registry owns the pool for the process lifetime, so a store dropping
/// its handle cannot strand another store on a different pool.
#[derive(Clone)]
pub struct DatabaseRegistry {
    pools: std::sync::Arc<
        std::sync::Mutex<
            std::collections::HashMap<DatabasePoolKey, r2d2::Pool<SqliteConnectionManager>>,
        >,
    >,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct DatabasePoolKey {
    canonical_path: std::path::PathBuf,
    access: DatabaseAccess,
}

impl Default for DatabaseRegistry {
    fn default() -> Self {
        Self {
            pools: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }
}

impl DatabaseRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn pool_for(
        &self,
        key: DatabasePoolKey,
        create: impl FnOnce() -> Result<r2d2::Pool<SqliteConnectionManager>, DatabaseError>,
        validate_cached: impl FnOnce() -> Result<(), DatabaseError>,
    ) -> Result<r2d2::Pool<SqliteConnectionManager>, DatabaseError> {
        let mut pools = self
            .pools
            .lock()
            .map_err(|error| DatabaseError::SqlCipher(format!("registry lock: {error}")))?;
        if let Some(pool) = pools.get(&key) {
            // A cache hit must not bypass credential verification: the pool
            // was keyed by an earlier caller's passphrase, so prove this
            // caller's passphrase against the file before lending it.
            validate_cached()?;
            return Ok(pool.clone());
        }
        // The first open of a path builds the pool while holding the registry
        // lock, so two concurrent openers cannot each build one.
        let pool = create()?;
        pools.insert(key, pool.clone());
        Ok(pool)
    }
}

/// Database handle — path, passphrase, access mode, optional shared registry,
/// and cached pool.
///
/// `open()` handles writable file infrastructure. `open_read_only()` requires
/// an existing file and creates no directories, maintenance lock, inventory
/// entry, WAL sidecar, schema, or migration. `sqlite_pool()` selects the pool
/// initializer from the access mode.
///
/// The pool is cached after first creation — subsequent calls return the
/// same pool. When the handle carries a [`DatabaseRegistry`], the cache is
/// process-wide for that canonical path instead of per-handle.
pub struct Database {
    path: String,
    passphrase: zeroize::Zeroizing<String>,
    extensions: Option<String>,
    access: DatabaseAccess,
    maintenance_lease: Option<std::sync::Arc<std::fs::File>>,
    registry: Option<DatabaseRegistry>,
    /// Cached r2d2 pool — created on first `sqlite_pool()` call.
    pool_cache: std::sync::Mutex<Option<r2d2::Pool<SqliteConnectionManager>>>,
}

impl Database {
    /// Open a database at `path`, creating parent directories if needed.
    ///
    /// Validates the passphrase. Does NOT open a SQLite connection — call
    /// `sqlite_pool()` for that. Creates no external key material: with the
    /// native SQLCipher KDF the salt lives in the DB file header.
    fn open_impl(
        path: &str,
        passphrase: &str,
        extensions: Option<&str>,
        access: DatabaseAccess,
        check_zero_byte: bool,
    ) -> Result<Self, DatabaseError> {
        if passphrase.is_empty() {
            return Err(DatabaseError::KeyDerivation(
                "Passphrase cannot be empty".to_string(),
            ));
        }
        // STO-6: a NUL byte would be interpolated into `PRAGMA key` and
        // reflected in the SQL parse error, leaking the passphrase into
        // logs. Refuse it before any SQL is built.
        validate_passphrase_sql(passphrase)
            .map_err(|message| DatabaseError::KeyDerivation(message.to_string()))?;
        if passphrase.len() < 8 {
            return Err(DatabaseError::KeyDerivation(
                "Passphrase must be at least 8 characters".to_string(),
            ));
        }
        // STO-2: an existing zero-length file is not a database. Callers
        // that can race a concurrent first create pass
        // `check_zero_byte = false` (the registry path) and defer the
        // check to `file_pool_inner`, where the registry lock serializes
        // first initialization. Checking here would let a concurrent
        // opener observe another opener's in-progress zero-byte file and
        // refuse a fresh database. Other opens refuse it here, before any
        // pool work.
        if check_zero_byte
            && let Ok(metadata) = std::fs::metadata(path)
            && metadata.is_file()
            && metadata.len() == 0
        {
            return Err(match access {
                DatabaseAccess::ReadOnly | DatabaseAccess::ReadOnlyLive => {
                    DatabaseError::ReadOnlyOpen {
                        path: path.to_string(),
                        reason: "database file is empty".to_string(),
                    }
                }
                _ => DatabaseError::SqlCipher(format!(
                    "Database file '{path}' is empty — refusing to initialize it"
                )),
            });
        }

        let resolved_path = match access {
            DatabaseAccess::ReadWrite => {
                if let Some(parent) = std::path::Path::new(path)
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                {
                    create_private_dir_all(parent).map_err(|e| {
                        DatabaseError::SqlCipher(format!(
                            "Failed to create database directory {}: {}",
                            parent.display(),
                            e
                        ))
                    })?;
                }
                path.to_string()
            }
            DatabaseAccess::ReadWriteExisting => {
                if !std::path::Path::new(path).is_file() {
                    return Err(DatabaseError::NotFound {
                        path: path.to_string(),
                    });
                }
                path.to_string()
            }
            DatabaseAccess::ReadOnly | DatabaseAccess::ReadOnlyLive => {
                let canonical =
                    std::fs::canonicalize(path).map_err(|error| DatabaseError::ReadOnlyOpen {
                        path: path.to_string(),
                        reason: error.to_string(),
                    })?;
                if !canonical.is_file() {
                    return Err(DatabaseError::ReadOnlyOpen {
                        path: path.to_string(),
                        reason: "path is not a regular file".to_string(),
                    });
                }
                canonical
                    .to_str()
                    .ok_or_else(|| DatabaseError::ReadOnlyOpen {
                        path: path.to_string(),
                        reason: "canonical path is not UTF-8".to_string(),
                    })?
                    .to_string()
            }
        };

        tracing::info!(
            target: "reg.storage",
            operation = match access {
                            DatabaseAccess::ReadOnly => "open_read_only",
                            DatabaseAccess::ReadOnlyLive => "open_read_only_live",
                            _ => "open",
                        },
            path = %resolved_path,
            "Database opened"
        );

        Ok(Self {
            path: resolved_path,
            passphrase: zeroize::Zeroizing::new(passphrase.to_string()),
            extensions: extensions.map(|s| s.to_string()),
            access,
            maintenance_lease: None,
            registry: None,
            pool_cache: std::sync::Mutex::new(None),
        })
    }

    /// Route this handle's pool through the process-wide registry.
    #[must_use]
    pub fn with_registry(mut self, registry: DatabaseRegistry) -> Self {
        self.registry = Some(registry);
        self
    }

    pub fn open(path: &str, passphrase: &str) -> Result<Self, DatabaseError> {
        Self::open_impl(path, passphrase, None, DatabaseAccess::ReadWrite, true)
    }

    /// Open for the registry-backed path. The zero-byte check is deferred to
    /// `file_pool_inner`, which runs under the registry lock, so a
    /// concurrent first opener's in-progress file is not mistaken for a
    /// truncated database.
    pub(crate) fn open_for_registry(path: &str, passphrase: &str) -> Result<Self, DatabaseError> {
        Self::open_impl(path, passphrase, None, DatabaseAccess::ReadWrite, false)
    }

    /// Open an existing SQLCipher database for read-write WAL access without
    /// creating directories or a new database file when `path` is absent.
    pub fn open_existing(path: &str, passphrase: &str) -> Result<Self, DatabaseError> {
        Self::open_impl(
            path,
            passphrase,
            None,
            DatabaseAccess::ReadWriteExisting,
            true,
        )
    }

    /// Open an existing SQLCipher database for sealed retrieval.
    ///
    /// The returned handle never creates filesystem state or runs writable
    /// initialization. `sqlite_pool()` uses SQLite read-only flags and
    /// `PRAGMA query_only`, so write methods fail at the storage boundary.
    pub fn open_read_only(path: &str, passphrase: &str) -> Result<Self, DatabaseError> {
        // A live database carries a journal sidecar — the immutable=1 open
        // below assumes the file never changes and can return stale reads
        // against an active writer. Warn (do not refuse) when the path
        // looks live (operator ruling 2026-11-07, dual-axis review T4).
        if let Some(sidecar) = journal_sidecar(path) {
            tracing::warn!(
                target: "reg.storage",
                path,
                sidecar,
                "read-only immutable open on a database with a journal sidecar — \
                 the file may be live; reads assume it never changes"
            );
        }
        Self::open_impl(path, passphrase, None, DatabaseAccess::ReadOnly, true)
    }

    /// Open an existing database for live read-only retrieval (CORP-2).
    ///
    /// Unlike [`Self::open_read_only`], this does not use `immutable=1`, so
    /// a WAL-mode database is read correctly while a writer is active. It
    /// still creates no directories, maintenance lock, inventory entry,
    /// schema, or migration, and `PRAGMA query_only` makes every write fail
    /// at the storage boundary. Use this for read-only tools that may run
    /// against a live corpus DB; use `open_read_only` for sealed sources.
    pub fn open_read_only_live(path: &str, passphrase: &str) -> Result<Self, DatabaseError> {
        Self::open_impl(path, passphrase, None, DatabaseAccess::ReadOnlyLive, true)
    }

    pub fn open_with_extensions(
        path: &str,
        passphrase: &str,
        extensions: &str,
    ) -> Result<Self, DatabaseError> {
        Self::open_impl(
            path,
            passphrase,
            Some(extensions),
            DatabaseAccess::ReadWrite,
            true,
        )
    }

    pub fn in_memory() -> Self {
        Self {
            path: String::from(":memory:"),
            passphrase: zeroize::Zeroizing::new(String::new()),
            extensions: None,
            access: DatabaseAccess::ReadWrite,
            maintenance_lease: None,
            registry: None,
            pool_cache: std::sync::Mutex::new(None),
        }
    }

    fn initialize_schema(conn: &rusqlite::Connection) -> Result<(), DatabaseError> {
        let schema = include_str!("sql/schema.sql");
        let dim = embedding_dim();
        conn.execute_batch(&schema.replace("$DIM", &dim.to_string()))?;
        Ok(())
    }

    /// True when an existing `vec_embeddings` table is not the current
    /// int8 schema (e.g. a legacy float32 table). A missing table is not a
    /// migration case — schema initialization creates it.
    fn vec_embeddings_needs_int8_migration(conn: &rusqlite::Connection) -> bool {
        use rusqlite::OptionalExtension;
        let sql: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'vec_embeddings'",
                [],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten();
        matches!(sql, Some(sql) if !sql.contains("int8["))
    }

    /// Migrate a legacy float32 `vec_embeddings` table under the exclusive
    /// maintenance lease. Called from `file_pool` before the shared lease is
    /// taken; on failure the open fails explicitly rather than serving reads
    /// that would decode float32 blobs as int8.
    fn migrate_legacy_vec_embeddings(&self) -> Result<(), DatabaseError> {
        let migration_error = |reason: String| DatabaseError::MigrationRequired {
            path: self.path.clone(),
            reason,
        };
        let quiesced = QuiescedDatabase::acquire(&self.path).map_err(|error| {
            migration_error(format!(
                "legacy float32 vec_embeddings requires migration and the exclusive \
                 maintenance lease is unavailable: {error}"
            ))
        })?;
        let database = quiesced
            .open(&self.passphrase)
            .map_err(|error| migration_error(format!("open for migration failed: {error}")))?;
        let pool = database
            .sqlite_pool()
            .map_err(|error| migration_error(format!("pool for migration failed: {error}")))?;
        let mut connection = pool.get().map_err(|error| {
            migration_error(format!("connection for migration failed: {error}"))
        })?;
        let outcome = crate::vec0::migrate_vec0_connection(&mut connection).map_err(|error| {
            migration_error(format!("vec_embeddings migration failed: {error}"))
        })?;
        tracing::info!(
            target: "reg.storage",
            path = %self.path,
            status = outcome.status,
            dim = outcome.dim,
            rows = outcome.rows,
            "vec_embeddings migration complete"
        );
        Ok(())
    }

    /// Create an r2d2 connection pool for this database.
    ///
    /// The pool is cached — subsequent calls return the same pool.
    /// This handles:
    /// - SQLCipher encryption (PRAGMA key + header_size for new DBs)
    /// - WAL mode, busy timeout, synchronous=NORMAL, foreign keys, mmap, cache
    /// - Schema initialization on the first connection
    ///
    /// For in-memory databases, creates an unencrypted pool.
    pub fn sqlite_pool(&self) -> Result<r2d2::Pool<SqliteConnectionManager>, DatabaseError> {
        {
            let cached = self
                .pool_cache
                .lock()
                .map_err(|e| DatabaseError::SqlCipher(format!("pool lock: {e}")))?;
            if let Some(ref pool) = *cached {
                return Ok(pool.clone());
            }
        }
        let pool = if self.path == ":memory:" {
            self.in_memory_pool()?
        } else if matches!(
            self.access,
            DatabaseAccess::ReadOnly | DatabaseAccess::ReadOnlyLive
        ) {
            self.read_only_file_pool()?
        } else {
            self.file_pool()?
        };
        self.pool_cache
            .lock()
            .map_err(|e| DatabaseError::SqlCipher(format!("pool lock: {e}")))?
            .replace(pool.clone());
        Ok(pool)
    }

    /// Run a passive WAL checkpoint and refresh index statistics.
    ///
    /// Call periodically (e.g. on a maintenance tick) to prevent WAL
    /// checkpoint starvation under long-lived readers. PASSIVE mode
    /// checkpoints as much as possible without blocking concurrent
    /// readers/writers. `PRAGMA optimize` refreshes index statistics.
    ///
    /// This deliberately does NOT run `incremental_vacuum`. Reclaiming free
    /// pages truncates the database file, and a second process holding a
    /// stale page-1 image can then write the old page count back into the
    /// WAL. The resulting WAL/DB page-count mismatch makes new-page
    /// allocation fail with SQLITE_CORRUPT (2026-12-06 incident). Free-page
    /// reclamation belongs to an explicit, quiesced maintenance operation,
    /// not a periodic tick.
    pub fn checkpoint(&self) -> Result<(), DatabaseError> {
        if self.path == ":memory:" {
            return Ok(());
        }
        if matches!(
            self.access,
            DatabaseAccess::ReadOnly | DatabaseAccess::ReadOnlyLive
        ) {
            return Err(DatabaseError::ReadOnlyOperation("checkpoint".to_string()));
        }
        let pool = self.sqlite_pool()?;
        let conn = pool
            .get()
            .map_err(|e| DatabaseError::SqlCipher(e.to_string()))?;
        conn.execute_batch(
            "PRAGMA wal_checkpoint(PASSIVE);
             PRAGMA optimize;",
        )
        .map_err(|e| DatabaseError::SqlCipher(format!("checkpoint: {e}")))?;
        Ok(())
    }

    fn in_memory_pool(&self) -> Result<r2d2::Pool<SqliteConnectionManager>, DatabaseError> {
        // Use max_size(1) because SqliteConnectionManager::memory() creates
        // a separate in-memory database per connection. A pool size >1 would
        // scatter writes across independent databases.
        let manager = SqliteConnectionManager::memory().with_init(|conn| {
            // Load sqlite-vec per-connection before schema init (vec0 tables).
            init_sqlite_vec_on(conn)?;
            conn.execute_batch("PRAGMA foreign_keys = ON;")
        });
        let pool = r2d2::Pool::builder()
            .max_size(1)
            .build(manager)
            .map_err(|e| DatabaseError::SqlCipher(e.to_string()))?;
        let conn = pool
            .get()
            .map_err(|e| DatabaseError::SqlCipher(e.to_string()))?;
        Self::initialize_schema(&conn)?;
        if let Some(ext) = &self.extensions {
            conn.execute_batch(ext)?;
        }
        Ok(pool)
    }

    fn configured_pool_size() -> u32 {
        match std::env::var("HKASK_DB_POOL_SIZE") {
            Ok(raw) => match raw.parse::<u32>() {
                Ok(size) if size > 0 => size,
                _ => {
                    tracing::warn!(
                        target: "reg.storage",
                        value = %raw,
                        fallback = 8,
                        "HKASK_DB_POOL_SIZE malformed or non-positive; using default",
                    );
                    8
                }
            },
            Err(_) => 8,
        }
    }

    fn read_only_file_pool(&self) -> Result<r2d2::Pool<SqliteConnectionManager>, DatabaseError> {
        let key_pragma = pragma_key_sql(&self.passphrase)
            .map_err(|message| DatabaseError::KeyDerivation(message.to_string()))?;
        let live = self.access == DatabaseAccess::ReadOnlyLive;
        let flags = if live {
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
        } else {
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
                | rusqlite::OpenFlags::SQLITE_OPEN_URI
        };
        let open_path = if live {
            self.path.clone()
        } else {
            immutable_sqlite_uri(&self.path)
        };

        {
            let probe =
                rusqlite::Connection::open_with_flags(&open_path, flags).map_err(|error| {
                    DatabaseError::ReadOnlyOpen {
                        path: self.path.clone(),
                        reason: error.to_string(),
                    }
                })?;
            probe.execute_batch(&key_pragma)?;
            probe
                .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
                .map_err(|error| classify_open_probe_failure(&self.path, Some(&error)))?;
            if Self::vec_embeddings_needs_int8_migration(&probe) {
                return Err(DatabaseError::MigrationRequired {
                    path: self.path.clone(),
                    reason: "legacy float32 vec_embeddings; open read-write once to migrate"
                        .to_string(),
                });
            }
        }

        let key_for_connections = key_pragma;
        let manager = SqliteConnectionManager::file(&open_path)
            .with_flags(flags)
            .with_init(move |connection| {
                init_sqlite_vec_on(connection)?;
                connection.execute_batch(&key_for_connections)?;
                connection.execute_batch(&format!(
                    "PRAGMA query_only = ON;\n                     PRAGMA busy_timeout = {READ_ONLY_BUSY_TIMEOUT_MS};"
                ))
            });
        let pool = r2d2::Pool::builder()
            .max_size(Self::configured_pool_size())
            .min_idle(Some(0))
            .connection_timeout(POOL_CONNECT_TIMEOUT)
            .build(manager)
            .map_err(|error| DatabaseError::ReadOnlyOpen {
                path: self.path.clone(),
                reason: error.to_string(),
            })?;
        let connection = pool.get().map_err(|error| {
            let message = error.to_string().to_lowercase();
            if message.contains("file is not a database") || message.contains("not a database") {
                classify_open_probe_failure(&self.path, None)
            } else {
                DatabaseError::ReadOnlyOpen {
                    path: self.path.clone(),
                    reason: error.to_string(),
                }
            }
        })?;
        connection
            .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
            .map_err(|error| DatabaseError::ReadOnlyOpen {
                path: self.path.clone(),
                reason: error.to_string(),
            })?;
        Ok(pool)
    }

    fn file_pool(&self) -> Result<r2d2::Pool<SqliteConnectionManager>, DatabaseError> {
        let Some(registry) = &self.registry else {
            return self.file_pool_inner(true);
        };
        let key = self.registry_key();
        registry.pool_for(
            key,
            || self.file_pool_inner(true),
            || self.verify_passphrase_probe(),
        )
    }

    /// Verify this handle's passphrase against the file with a standalone
    /// SQLite connection, used when the registry already holds the pool.
    fn verify_passphrase_probe(&self) -> Result<(), DatabaseError> {
        let key_pragma = pragma_key_sql(&self.passphrase)
            .map_err(|message| DatabaseError::KeyDerivation(message.to_string()))?;
        let probe = rusqlite::Connection::open(&self.path)
            .map_err(|error| DatabaseError::SqlCipher(format!("probe open: {error}")))?;
        probe.execute_batch(&key_pragma)?;
        probe
            .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
            .map_err(|error| classify_open_probe_failure(&self.path, Some(&error)))?;
        Ok(())
    }

    /// Canonical identity of this handle's file for registry lookup.
    ///
    /// The parent is canonicalized and the file name appended, whether or not
    /// the file exists yet. This makes a first open of a new database key the
    /// same as every later open of it, and keeps a symlinked path on one key
    /// instead of splitting it from its target after the first open.
    fn registry_key(&self) -> DatabasePoolKey {
        let path = std::path::Path::new(&self.path);
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let parent = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        // Resolve an existing symlinked database file to its target so the
        // symlink and the target share one pool. For a not-yet-created file
        // fall back to the canonical parent plus the file name.
        let canonical_path = std::fs::canonicalize(path)
            .unwrap_or_else(|_| parent.join(path.file_name().unwrap_or_default()));
        // ReadWrite and ReadWriteExisting are the same pool: both open the
        // file read-write. The distinction is only whether this call may
        // create it, which `open_impl` has already enforced.
        let access = match self.access {
            DatabaseAccess::ReadWrite | DatabaseAccess::ReadWriteExisting => {
                DatabaseAccess::ReadWrite
            }
            other => other,
        };
        DatabasePoolKey {
            canonical_path,
            access,
        }
    }

    fn file_pool_inner(
        &self,
        allow_migration: bool,
    ) -> Result<r2d2::Pool<SqliteConnectionManager>, DatabaseError> {
        // STO-2, deferred from `open_impl` for writable opens: the registry
        // lock is held here, so a zero-byte file can only be a genuinely
        // truncated database, never another opener's in-progress create.
        if let Ok(metadata) = std::fs::metadata(&self.path)
            && metadata.is_file()
            && metadata.len() == 0
        {
            return Err(DatabaseError::SqlCipher(format!(
                "Database file '{}' is empty — refusing to initialize it",
                self.path
            )));
        }
        let lease = match &self.maintenance_lease {
            Some(lease) => lease.clone(),
            None => database_lease(&self.path, false)?,
        };
        if self.maintenance_lease.is_none() {
            crate::maintenance_inventory::record_managed_database(std::path::Path::new(&self.path))
                .map_err(|error| DatabaseError::Inventory(error.to_string()))?;
        }
        // STO-1: create the database file owner-only only after the lease
        // and inventory admit it. `Database::open` alone must not create a
        // file (the missing-source and inventory-denial contracts).
        if self.access == DatabaseAccess::ReadWrite {
            create_private_file(std::path::Path::new(&self.path)).map_err(|error| {
                DatabaseError::SqlCipher(format!(
                    "Failed to create database file {}: {error}",
                    self.path
                ))
            })?;
        }
        // SQLCipher native passphrase KDF. The passphrase is passed as a
        // SQL string literal (single quotes doubled) — SQLCipher derives
        // the page key via PBKDF2 internally and stores the salt in the DB
        // header. No external key material exists to lose.
        let key_pragma = pragma_key_sql(&self.passphrase)
            .map_err(|message| DatabaseError::KeyDerivation(message.to_string()))?;

        // Verify the passphrase with a standalone connection BEFORE creating
        // the pool. A wrong key leaves SQLCipher's native codec in a corrupted
        // state; when the pool later drops that connection during teardown,
        // the codec cleanup can SIGSEGV. By verifying first, the pool only
        // ever holds connections with a validated key.
        let needs_migration;
        {
            let probe = rusqlite::Connection::open(&self.path)
                .map_err(|e| DatabaseError::SqlCipher(format!("probe open: {e}")))?;
            probe.execute_batch(&key_pragma)?;
            probe
                .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
                .map_err(|error| classify_open_probe_failure(&self.path, Some(&error)))?;
            needs_migration = Self::vec_embeddings_needs_int8_migration(&probe);
        }

        if needs_migration && self.maintenance_lease.is_none() {
            if !allow_migration {
                return Err(DatabaseError::MigrationRequired {
                    path: self.path.clone(),
                    reason: "vec_embeddings is still not int8 after migration".to_string(),
                });
            }
            // Release the shared lease before taking the exclusive one.
            drop(lease);
            self.migrate_legacy_vec_embeddings()?;
            return self.file_pool_inner(false);
        }

        let path = self.path.clone();

        let manager = SqliteConnectionManager::file(&path)
            .with_lease(lease)
            .with_init(move |conn| {
                // Load sqlite-vec per-connection (before schema init — vec0).
                init_sqlite_vec_on(conn)?;
                conn.execute_batch(&key_pragma)?;
                // Standard WAL PRAGMAs — busy_timeout MUST precede journal_mode = WAL
                // (see super::database::init_wal_pragmas for rationale).
                conn.execute_batch(crate::database::WAL_PRAGMA_BATCH)?;
                // Additional performance tuning for the main registry DB pool.
                let tuning_pragmas = format!(
                    "PRAGMA synchronous = NORMAL;
                     PRAGMA mmap_size = {REGISTRY_MMAP_SIZE_BYTES};
                     PRAGMA cache_size = -{REGISTRY_CACHE_SIZE_KIB};
                     PRAGMA wal_autocheckpoint = {REGISTRY_WAL_AUTOCHECKPOINT_PAGES};
                     PRAGMA auto_vacuum = INCREMENTAL;"
                );
                conn.execute_batch(&tuning_pragmas)
            });

        let pool = r2d2::Pool::builder()
            .max_size(Self::configured_pool_size())
            // Establish connections strictly on demand: every established
            // connection pays the SQLCipher KDF (seconds-scale), so eagerly
            // opening `min_idle` connections taxes every pool build —
            // including server startup — with KDF rounds for concurrency that
            // may never arrive. min_idle(0) also means r2d2 never spawns
            // background replenish tasks: a replenish task in flight at pool
            // teardown keeps the manager (and its maintenance lease) alive
            // past the last handle drop, which blocked exclusive lease
            // acquisition (rotation) deterministically. With min_idle(0),
            // establishment happens only while a get() is itself waiting on
            // the pool, so the pool's lifetime is exactly its handles'.
            .min_idle(Some(0))
            // A local SQLite connection is worth waiting for: establishment
            // is KDF-bound and takes seconds, and under CPU saturation the
            // r2d2 default 30s timeout turned pool builds into spurious
            // "timed out waiting for connection" failures. A failed get() is
            // a broken feedback loop for a recoverable condition.
            .connection_timeout(POOL_CONNECT_TIMEOUT)
            .build(manager)
            .map_err(|e| DatabaseError::SqlCipher(e.to_string()))?;

        // Initialize schema on first connection. Also serves as passphrase
        // verification — a wrong passphrase produces an error here. The
        // standalone probe above is the authoritative verifier; reaching this
        // branch with "not a database" maps to PassphraseMismatch (never
        // destructive — a corrupt file is preserved for manual recovery).
        let conn = pool.get().map_err(|e| {
            let msg = e.to_string().to_lowercase();
            if msg.contains("file is not a database") || msg.contains("not a database") {
                classify_open_probe_failure(&self.path, None)
            } else {
                DatabaseError::SqlCipher(e.to_string())
            }
        })?;
        Self::initialize_schema(&conn)?;
        if let Some(ext) = &self.extensions {
            conn.execute_batch(ext)?;
        }
        Ok(pool)
    }
}

/// The exclusive lease is acquired before any rotation connection is opened
/// and remains held through replacement. Its private path prevents opening an
/// unrelated database under this lease.
pub(crate) struct QuiescedDatabase {
    path: String,
    lease: std::sync::Arc<std::fs::File>,
}

impl QuiescedDatabase {
    pub(crate) fn acquire(path: &str) -> Result<Self, DatabaseError> {
        Ok(Self {
            path: path.into(),
            lease: database_lease(path, true)?,
        })
    }

    pub(crate) fn open(&self, passphrase: &str) -> Result<Database, DatabaseError> {
        let mut database = Database::open(&self.path, passphrase)?;
        database.maintenance_lease = Some(self.lease.clone());
        Ok(database)
    }
}

/// How long the exclusive (maintenance) lease waits for a shared lease to
/// release before reporting failure. r2d2 establishes connections on worker
/// threads and drops idle pooled connections asynchronously relative to the
/// caller, and SQLCipher's KDF can hold a worker for seconds; a single
/// non-blocking probe can therefore observe EWOULDBLOCK while no consumer is
/// logically open. Waiting converts that recoverable race into a bounded
/// wait instead of a spurious rotation failure.
const EXCLUSIVE_LEASE_WAIT: std::time::Duration = std::time::Duration::from_millis(1000);
/// Shared (open) leases get only a short grace window: fail fast on a
/// genuinely running maintenance pass, but don't lose the release race.
const SHARED_LEASE_WAIT: std::time::Duration = std::time::Duration::from_millis(250);
const LEASE_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(10);

/// Try to take `file`'s lock, retrying for up to `wait` while it is held.
/// Any other error returns immediately.
fn try_lock_with_retry(
    file: &std::fs::File,
    exclusive: bool,
    wait: std::time::Duration,
) -> std::io::Result<()> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        let result = if exclusive {
            file.try_lock()
        } else {
            file.try_lock_shared()
        };
        match result {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        "lock acquisition failed because the operation would block",
                    ));
                }
                std::thread::sleep(LEASE_POLL_INTERVAL);
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
    }
}

fn database_lease(
    path: &str,
    exclusive: bool,
) -> Result<std::sync::Arc<std::fs::File>, DatabaseError> {
    // Keep the lease inode stable across database renames. Never unlink this
    // file: unlinking would let two owners lock different inodes for one DB.
    let path = std::path::Path::new(path);
    let canonical = if path.exists() {
        std::fs::canonicalize(path)
    } else {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        std::fs::canonicalize(parent)
            .map(|parent| parent.join(path.file_name().unwrap_or_default()))
    }
    .map_err(|error| DatabaseError::MaintenanceLease {
        path: path.display().to_string(),
        reason: error.to_string(),
    })?;
    let mut lock_path = canonical.as_os_str().to_os_string();
    lock_path.push(".maintenance-lock");
    let mut lock_options = std::fs::OpenOptions::new();
    lock_options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        lock_options.mode(0o600);
    }
    let file = lock_options
        .open(&lock_path)
        .map_err(|error| DatabaseError::MaintenanceLease {
            path: canonical.display().to_string(),
            reason: error.to_string(),
        })?;
    let wait = if exclusive {
        EXCLUSIVE_LEASE_WAIT
    } else {
        SHARED_LEASE_WAIT
    };
    try_lock_with_retry(&file, exclusive, wait).map_err(|error| {
        DatabaseError::MaintenanceLease {
            path: canonical.display().to_string(),
            reason: format!(
                "{error}; close existing database consumers or finish maintenance before retrying"
            ),
        }
    })?;
    if !exclusive {
        let canonical_path = canonical
            .to_str()
            .ok_or_else(|| DatabaseError::MaintenanceLease {
                path: canonical.display().to_string(),
                reason: "Canonical database path is not UTF-8".into(),
            })?;
        crate::rotation::ensure_no_recovery_artifacts(canonical_path).map_err(|error| {
            DatabaseError::MaintenanceLease {
                path: canonical_path.into(),
                reason: error.to_string(),
            }
        })?;
    }
    Ok(std::sync::Arc::new(file))
}

impl Drop for Database {
    fn drop(&mut self) {
        // Only emit close for real databases (not :memory:).
        // Dropping this facade releases only its cached pool reference. Other
        // pool clones and checked-out connections retain the shared lease.
        if self.path != ":memory:" {
            tracing::info!(
                target: "reg.storage",
                operation = "close",
                path = %self.path,
                "Database closed"
            );
        }
    }
}

/// expect: "A passphrase mistake never destroys my encrypted database."
/// \[P1\] Motivating: User Sovereignty — user data remains under the user's control.
/// pre: `path` identifies a SQLCipher database and `passphrase` is non-empty.
/// post: returns an opened database only when the passphrase verifies.
/// inv: a failed passphrase check never deletes or modifies the database;
///      a successful open applies schema migrations.
/// \[P4\] Constraining: Clear Boundaries — recovery is an explicit operation, not an implicit side effect.
///
/// Classify a SQLCipher key-probe failure. The probe's own error is the
/// primary evidence: SQLCipher reports a wrong key as `SQLITE_NOTADB`, while
/// structural damage that still decrypts (valid page HMACs) surfaces as
/// `SQLITE_CORRUPT`. Discarding that error — the pre-fix behavior — collapsed
/// corruption into a credential failure and sent recovery down the wrong path.
///
/// `SQLITE_NOTADB` is ambiguous between a wrong passphrase and a non-database
/// file, so the file-shape checks decide it: a valid SQLCipher DB is at least
/// one page (4096 bytes) and 512-byte-aligned with an opaque encrypted header,
/// so a real wrong-passphrase DB returns `PassphraseMismatch`. A non-empty file
/// that is smaller than one page, unaligned, or carries the plaintext
/// `"SQLite format 3\0"` header cannot be a valid SQLCipher DB with a wrong
/// passphrase and returns `Corrupted` (CO2-30). Any other probe error is
/// operational, not passphrase evidence, and is surfaced as `SqlCipher`.
///
/// `probe_error` is `None` only on the pool-establishment fallback path, where
/// the caller has already matched a "not a database" message and no
/// `rusqlite::Error` survives.
fn classify_open_probe_failure(path: &str, probe_error: Option<&rusqlite::Error>) -> DatabaseError {
    if let Some(error) = probe_error {
        let code = match error {
            rusqlite::Error::SqliteFailure(ffi, _) => Some(ffi.code),
            _ => None,
        };
        match code {
            Some(rusqlite::ErrorCode::DatabaseCorrupt) => {
                return DatabaseError::Corrupted(format!("{path} (SQLCipher probe: {error})"));
            }
            Some(rusqlite::ErrorCode::NotADatabase) => {
                // Ambiguous at the codec; the file-shape checks below decide.
            }
            _ => {
                return DatabaseError::SqlCipher(format!("probe query failed for {path}: {error}"));
            }
        }
    }
    if let Ok(meta) = std::fs::metadata(path) {
        let len = meta.len();
        if len > 0 && (len < 4096 || !len.is_multiple_of(512)) {
            return DatabaseError::Corrupted(format!(
                "{path} ({len} bytes is not a valid SQLCipher database)"
            ));
        }
        if len >= 16
            && let Ok(mut file) = std::fs::File::open(path)
        {
            use std::io::Read as _;
            let mut header = [0u8; 16];
            if file.read_exact(&mut header).is_ok() && &header == b"SQLite format 3\0" {
                return DatabaseError::Corrupted(format!(
                    "{path} (plaintext SQLite header, not a SQLCipher-encrypted database)"
                ));
            }
        }
    }
    DatabaseError::PassphraseMismatch(path.to_string())
}

/// With the native SQLCipher KDF there is no external key material to lose,
/// so there is nothing to "repair": a wrong passphrase returns
/// `PassphraseMismatch` (the DB is preserved for manual recovery) and a
/// corrupt file returns `Corrupted`.
pub fn open_database(path: &str, passphrase: &str) -> Result<Database, DatabaseError> {
    if path == ":memory:" {
        return Ok(Database::in_memory());
    }
    let db = Database::open(path, passphrase)?;
    db.sqlite_pool()?;
    Ok(db)
}

/// Open a database under the exclusive maintenance lease.
///
/// The lease is acquired before any connection is opened, so a cooperating
/// reader or writer cannot interleave with a maintenance pass (rotation, an
/// orphan sweep). A live consumer makes this fail with
/// [`DatabaseError::MaintenanceLease`]; close the consumer and retry.
///
/// The returned handle carries the lease, so its pool uses the already-held
/// exclusive lease instead of trying to take a shared one.
pub fn open_database_quiesced(path: &str, passphrase: &str) -> Result<Database, DatabaseError> {
    if path == ":memory:" {
        return Ok(Database::in_memory());
    }
    let quiesced = QuiescedDatabase::acquire(path)?;
    let db = quiesced.open(passphrase)?;
    db.sqlite_pool()?;
    Ok(db)
}

/// [`open_database`] through a process-wide [`DatabaseRegistry`], so every
/// opener of the same canonical path shares one pool.
pub fn open_database_with_registry(
    registry: &DatabaseRegistry,
    path: &str,
    passphrase: &str,
) -> Result<Database, DatabaseError> {
    if path == ":memory:" {
        return Ok(Database::in_memory());
    }
    let db = Database::open_for_registry(path, passphrase)?.with_registry(registry.clone());
    db.sqlite_pool()?;
    Ok(db)
}

/// Validate the passphrase before it is interpolated into a SQLCipher
/// `PRAGMA key` string. NUL would otherwise reach SQLite's parser and can be
/// reflected in logs.
fn validate_passphrase_sql(passphrase: &str) -> Result<(), &'static str> {
    if passphrase.contains('\0') {
        return Err("Passphrase cannot contain NUL bytes");
    }
    Ok(())
}

/// Build the SQLCipher key pragma for a passphrase.
///
/// Single quotes are doubled; NUL is rejected before any SQL is built. The
/// returned string is a complete `PRAGMA key = '...';` statement.
pub fn pragma_key_sql(passphrase: &str) -> Result<String, &'static str> {
    validate_passphrase_sql(passphrase)?;
    let escaped = passphrase.replace('\'', "''");
    Ok(format!("PRAGMA key = '{escaped}';"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failing C initializer may return a sqlite3_malloc-owned message. The
    /// Rust wrapper must copy and free it, then surface the diagnostic.
    #[test]
    #[allow(unsafe_code)]
    fn sqlite_vec_failure_uses_and_frees_error_out_parameter() {
        unsafe extern "C" fn failing_init(
            _db: *mut rusqlite::ffi::sqlite3,
            error_message: *mut *mut std::os::raw::c_char,
            _api: *const rusqlite::ffi::sqlite3_api_routines,
        ) -> std::os::raw::c_int {
            let message = b"injected sqlite-vec failure\0";
            // SAFETY: the allocation uses SQLite's own allocator so the
            // production wrapper can release it with sqlite3_free.
            let allocation =
                unsafe { rusqlite::ffi::sqlite3_malloc(message.len() as i32) }.cast::<u8>();
            assert!(!allocation.is_null(), "sqlite3_malloc failed");
            // SAFETY: `allocation` has `message.len()` writable bytes and
            // `message` is readable for the same length.
            unsafe {
                std::ptr::copy_nonoverlapping(message.as_ptr(), allocation, message.len());
                *error_message = allocation.cast();
            }
            rusqlite::ffi::SQLITE_ERROR
        }

        let error = call_sqlite_vec_init(failing_init, std::ptr::null_mut())
            .expect_err("failing initializer must return Err");
        let message = error.to_string();
        assert!(
            message.contains("injected sqlite-vec failure"),
            "missing injected diagnostic: {message}"
        );
    }

    /// Regression: a second `Database` pool in one process must not let a
    /// different process's routine open/close unlink the live WAL.
    ///
    /// `create_private_file` used to open (and immediately close) the
    /// existing database. POSIX releases all of the process's fcntl locks on
    /// a file when *any* descriptor for it closes, so that side effect
    /// dropped the locks held by this process's live pools. The child's
    /// last-close then saw no owner and unlinked WAL/SHM, leaving the parent
    /// writing to a deleted WAL while the child wrote a new generation —
    /// the 2026-12-06 curator corruption.
    #[cfg(unix)]
    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "Cross-process WAL ownership needs a real child process; bounded and reaped"
    )]
    fn second_pool_does_not_let_child_close_unlink_wal() {
        use std::os::unix::fs::MetadataExt as _;

        const PASSPHRASE: &str = "test-passphrase";
        let directory = tempfile::tempdir().expect("temporary database");
        let path = directory
            .path()
            .join("wal-owner.db")
            .to_string_lossy()
            .into_owned();

        let db1 = Database::open(&path, PASSPHRASE).expect("first open");
        let pool1 = db1.sqlite_pool().expect("first pool");
        let db2 = Database::open(&path, PASSPHRASE).expect("second open");
        let _pool2 = db2.sqlite_pool().expect("second pool");

        let wal = format!("{path}-wal");
        let before = std::fs::metadata(&wal).expect("WAL exists").ino();

        let mut child = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "core::connection::tests::wal_unlink_child_probe",
                "--nocapture",
            ])
            .env("HKASK_WAL_UNLINK_CHILD_DB", &path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn child probe");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let status = loop {
            if let Some(status) = child.try_wait().expect("child status") {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().expect("kill child probe");
                child.wait().expect("reap child probe");
                panic!("child probe timed out");
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(status.success(), "child probe exited with {status}");

        let after = std::fs::metadata(&wal)
            .expect("WAL must survive the child's close")
            .ino();
        assert_eq!(
            before, after,
            "the child's close must not replace the parent's WAL"
        );

        let conn = pool1.get().expect("parent connection");
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .expect("integrity_check");
        assert_eq!(integrity, "ok");
    }

    /// A registry gives every opener of one canonical path the same pool;
    /// a different path gets its own. This is the structural counterpart to
    /// the WAL-unlink regression: one owner per database file per process.
    #[test]
    fn registry_shares_one_pool_per_canonical_path() {
        let directory = tempfile::tempdir().expect("temporary database");
        let path = directory
            .path()
            .join("shared.db")
            .to_string_lossy()
            .into_owned();
        let registry = DatabaseRegistry::new();

        let first = Database::open(&path, "test-passphrase")
            .expect("first open")
            .with_registry(registry.clone());
        first.sqlite_pool().expect("first pool");
        let second = Database::open(&path, "test-passphrase")
            .expect("second open")
            .with_registry(registry.clone());
        second.sqlite_pool().expect("second pool");
        assert_eq!(
            registry.pools.lock().expect("registry lock").len(),
            1,
            "two openers of one path must share one pool"
        );

        let wrong = Database::open(&path, "wrong-passphrase")
            .expect("wrong-key handle")
            .with_registry(registry.clone());
        assert!(
            matches!(
                wrong.sqlite_pool(),
                Err(DatabaseError::PassphraseMismatch(_))
            ),
            "a registry hit must still verify the caller's passphrase"
        );

        let other = directory
            .path()
            .join("other.db")
            .to_string_lossy()
            .into_owned();
        let third = Database::open(&other, "test-passphrase")
            .expect("other open")
            .with_registry(registry.clone());
        third.sqlite_pool().expect("other pool");
        assert_eq!(
            registry.pools.lock().expect("registry lock").len(),
            2,
            "a different path gets its own pool"
        );
    }

    /// characterize: today the registry, not the Database handle, owns the
    /// pool. Dropping every handle and clone leaves the entry and its shared
    /// maintenance lease alive until the registry itself is dropped. This is
    /// the retention the Slice 1 tracked-handle change must remove; the test
    /// will be updated when that contract changes.
    #[test]
    fn characterizes_registry_pool_outlives_last_database_handle() {
        let directory = tempfile::tempdir().expect("temporary database");
        let path = directory
            .path()
            .join("retained-registry.db")
            .to_string_lossy()
            .into_owned();
        let registry = DatabaseRegistry::new();
        let database = Database::open(&path, "test-passphrase")
            .expect("open")
            .with_registry(registry.clone());
        let pool = database.sqlite_pool().expect("pool");
        let connection = pool.get().expect("connection");
        drop(database);

        assert_eq!(
            registry.pools.lock().expect("registry lock").len(),
            1,
            "the registry retains the pool after its last Database handle"
        );
        assert!(
            QuiescedDatabase::acquire(&path).is_err(),
            "the retained pool's shared lease blocks exclusive maintenance"
        );

        drop(connection);
        drop(pool);
        assert_eq!(
            registry.pools.lock().expect("registry lock").len(),
            1,
            "dropping escaped pool clones does not release the registry entry"
        );
        assert!(
            QuiescedDatabase::acquire(&path).is_err(),
            "the registry-owned pool retains the lease after every clone drops"
        );
    }

    #[cfg(unix)]
    #[test]
    fn registry_shares_one_pool_for_a_symlinked_database() {
        let directory = tempfile::tempdir().expect("temporary database");
        let target = directory
            .path()
            .join("target.db")
            .to_string_lossy()
            .into_owned();
        let link = directory
            .path()
            .join("link.db")
            .to_string_lossy()
            .into_owned();
        let db = Database::open(&target, "test-passphrase").expect("target open");
        db.sqlite_pool().expect("target pool");
        drop(db);
        std::os::unix::fs::symlink(&target, &link).expect("symlink");

        let registry = DatabaseRegistry::new();
        let first = Database::open(&target, "test-passphrase")
            .expect("target reopen")
            .with_registry(registry.clone());
        first.sqlite_pool().expect("target pool");
        let second = Database::open(&link, "test-passphrase")
            .expect("symlink open")
            .with_registry(registry.clone());
        second.sqlite_pool().expect("symlink pool");

        assert_eq!(
            registry.pools.lock().expect("registry lock").len(),
            1,
            "a symlinked database and its target must share one pool"
        );
    }

    #[test]
    fn concurrent_first_opens_share_one_pool() {
        let directory = tempfile::tempdir().expect("temporary database");
        let path = directory
            .path()
            .join("fresh.db")
            .to_string_lossy()
            .into_owned();
        let registry = DatabaseRegistry::new();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for _ in 0..2 {
            let path = path.clone();
            let registry = registry.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                // The registry entry point defers the zero-byte check to
                // `file_pool_inner`, which runs under the registry lock.
                // `Database::open` checks at open time and would race the
                // other opener's in-progress create.
                let db = Database::open_for_registry(&path, "test-passphrase")
                    .expect("concurrent open")
                    .with_registry(registry);
                db.sqlite_pool().expect("concurrent pool");
            }));
        }
        for handle in handles {
            handle.join().expect("concurrent opener");
        }
        assert_eq!(
            registry.pools.lock().expect("registry lock").len(),
            1,
            "concurrent first opens must share one pool"
        );
    }

    /// Child half of [`second_pool_does_not_let_child_close_unlink_wal`].
    /// Runs only when the parent test passes the DB path; a plain
    /// `cargo test` invocation without the env var is a no-op.
    #[cfg(unix)]
    #[test]
    fn wal_unlink_child_probe() {
        let Some(path) = std::env::var_os("HKASK_WAL_UNLINK_CHILD_DB") else {
            return;
        };
        let db = Database::open(&path.to_string_lossy(), "test-passphrase").expect("child open");
        let pool = db.sqlite_pool().expect("child pool");
        let conn = pool.get().expect("child connection");
        let _: i64 = conn
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .expect("child page_count");
        drop(conn);
        drop(pool);
        drop(db);
    }

    /// The live-DB detection the sidecar warn rides on (dual-axis review
    /// T4): a journal sidecar names the file; a clean path names none —
    /// and the warn exists in the production half (source pin, the D31
    /// register style).
    #[test]
    fn journal_sidecar_detection_names_the_live_marker() {
        let directory = tempfile::tempdir().expect("temporary database");
        let path = directory
            .path()
            .join("ro-warn.db")
            .to_string_lossy()
            .into_owned();
        assert!(
            journal_sidecar(&path).is_none(),
            "a clean path has no sidecar"
        );
        std::fs::write(format!("{path}-wal"), b"wal-bytes").expect("sidecar");
        assert_eq!(
            journal_sidecar(&path),
            Some(format!("{path}-wal")),
            "the -wal sidecar is detected"
        );

        let source = include_str!("connection.rs");
        let production = source.split("mod tests {").next().unwrap_or(source);
        assert!(
            production.contains("journal sidecar"),
            "the live-database warn must stay in the production half"
        );
    }

    /// expect: "The SQLite connection retains its maintenance lease after the pool manager is gone" [P1]
    #[test]
    fn connection_lease_outlives_manager() {
        use r2d2::ManageConnection;
        let directory = tempfile::tempdir().expect("temporary database");
        let path = directory
            .path()
            .join("lease.db")
            .to_string_lossy()
            .into_owned();
        let lease = database_lease(&path, false).expect("shared lease");
        let manager = SqliteConnectionManager::file(&path)
            .with_lease(lease)
            .with_init(|connection| {
                connection.execute_batch(
                    "PRAGMA key = 'test-passphrase'; CREATE TABLE retained(value INTEGER);",
                )
            });
        let connection = manager.connect().expect("connection");
        drop(manager);
        assert!(
            QuiescedDatabase::acquire(&path).is_err(),
            "a live connection must retain the shared lease independently of its manager"
        );
        connection
            .execute("INSERT INTO retained VALUES (7)", [])
            .expect("last write");
        drop(connection);
        let exclusive = QuiescedDatabase::acquire(&path).expect("connection closed");
        let database = exclusive.open("test-passphrase").expect("database");
        let pool = database.sqlite_pool().expect("pool");
        let value: i64 = pool
            .get()
            .expect("connection")
            .query_row("SELECT value FROM retained", [], |row| row.get(0))
            .expect("retained write");
        assert_eq!(value, 7);
    }

    /// expect: "A maintenance sweep cannot open a database while a cooperating consumer is active" [P1]
    #[test]
    fn quiesced_open_refuses_an_active_consumer() {
        let directory = tempfile::tempdir().expect("temporary database");
        let path = directory
            .path()
            .join("quiesced.db")
            .to_string_lossy()
            .into_owned();
        let database = open_database(&path, "test-passphrase").expect("database");
        let pool = database.sqlite_pool().expect("pool");
        let connection = pool.get().expect("connection");

        let error = match open_database_quiesced(&path, "test-passphrase") {
            Ok(_) => panic!("an active consumer must block the exclusive maintenance lease"),
            Err(error) => error,
        };
        assert!(
            matches!(error, DatabaseError::MaintenanceLease { .. }),
            "unexpected error: {error:?}"
        );

        drop(connection);
        drop(pool);
        drop(database);

        let quiesced = open_database_quiesced(&path, "test-passphrase").expect("quiesced open");
        let pool = quiesced.sqlite_pool().expect("quiesced pool");
        let value: i64 = pool
            .get()
            .expect("connection")
            .query_row("SELECT 1", [], |row| row.get(0))
            .expect("query through the quiesced pool");
        assert_eq!(value, 1);
    }

    /// expect: "An editor or MCP process cannot rotate a database retained by another participating process" [P1]
    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "Isolated subprocess lock probe; child is killed and reaped on a five-second deadline"
    )]
    fn maintenance_lease_coordinates_processes() {
        const CHILD_PATH: &str = "HKASK_TEST_MAINTENANCE_LEASE_PATH";
        const CHILD_EXPECTED: &str = "HKASK_TEST_MAINTENANCE_LEASE_EXPECTED";
        if let Ok(path) = std::env::var(CHILD_PATH) {
            assert!(std::path::Path::new(&path).starts_with(std::env::temp_dir()));
            let result = QuiescedDatabase::acquire(&path);
            let blocked = std::env::var(CHILD_EXPECTED).expect("child expectation") == "blocked";
            assert_eq!(result.is_err(), blocked);
            return;
        }
        let directory = tempfile::tempdir().expect("temporary database");
        let path = directory
            .path()
            .join("shared.db")
            .to_string_lossy()
            .into_owned();
        let database = open_database(&path, "test-passphrase").expect("database");
        let pool = database.sqlite_pool().expect("pool");
        let probe = |expected: &str| {
            let mut child =
                std::process::Command::new(std::env::current_exe().expect("test binary"))
                    .args([
                        "--exact",
                        "core::connection::tests::maintenance_lease_coordinates_processes",
                        "--nocapture",
                    ])
                    .env(CHILD_PATH, &path)
                    .env(CHILD_EXPECTED, expected)
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .expect("spawn lock probe");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if child.try_wait().expect("probe status").is_some() {
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    child.kill().expect("kill timed-out probe");
                    child.wait().expect("reap probe");
                    panic!("maintenance lease probe exceeded deadline");
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let output = child.wait_with_output().expect("probe output");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "the named probe must actually run"
            );
        };
        drop(database);
        probe("blocked");
        drop(pool);
        probe("available");
    }

    fn temp_db_path(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!(
            "hkask-storage-test-{}-{}",
            std::process::id(),
            name
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir.join("test.db").to_string_lossy().to_string()
    }

    /// Native KDF round-trip: open, write, reopen with the same passphrase,
    /// read back. No salt file is ever created.
    #[test]
    fn native_kdf_round_trip_preserves_data_and_creates_no_salt() {
        let db_path = temp_db_path("native-roundtrip");
        let salt_path = format!("{db_path}.salt");
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(&salt_path);

        {
            let db = open_database(&db_path, "test_passphrase").unwrap();
            let pool = db.sqlite_pool().unwrap();
            let conn = pool.get().unwrap();
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS roundtrip (id INTEGER PRIMARY KEY, v TEXT);
                 INSERT OR REPLACE INTO roundtrip (id, v) VALUES (1, 'hello');",
            )
            .unwrap();
        }
        assert!(
            !std::path::Path::new(&salt_path).exists(),
            "the native KDF must never create a salt file"
        );

        {
            let db = open_database(&db_path, "test_passphrase").unwrap();
            let pool = db.sqlite_pool().unwrap();
            let conn = pool.get().unwrap();
            let v: String = conn
                .query_row("SELECT v FROM roundtrip WHERE id = 1", [], |r| r.get(0))
                .unwrap();
            assert_eq!(
                v, "hello",
                "data must survive close/reopen under the native KDF"
            );
        }

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(format!("{db_path}-wal"));
        let _ = std::fs::remove_file(format!("{db_path}-shm"));
    }

    /// A wrong passphrase must return PassphraseMismatch and PRESERVE the DB
    /// file — a passphrase mistake never destroys the database.
    #[test]
    fn wrong_passphrase_returns_mismatch_and_preserves_db() {
        let db_path = temp_db_path("wrong-pass");
        let _ = std::fs::remove_file(&db_path);

        {
            let db = open_database(&db_path, "correct_passphrase").unwrap();
            drop(db);
        }
        assert!(std::path::Path::new(&db_path).exists());

        let err = match open_database(&db_path, "wrong_passphrase!!") {
            Err(e) => e,
            Ok(db) => {
                drop(db);
                panic!("wrong passphrase must not open the DB");
            }
        };
        assert!(
            matches!(err, DatabaseError::PassphraseMismatch(_)),
            "wrong passphrase must be PassphraseMismatch, got: {err:?}"
        );
        assert!(
            std::path::Path::new(&db_path).exists(),
            "a wrong passphrase must never delete the DB"
        );

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(format!("{db_path}-wal"));
        let _ = std::fs::remove_file(format!("{db_path}-shm"));
    }

    /// expect: "Read-only open never creates a missing database or its parent." [P1]
    #[test]
    fn read_only_open_rejects_missing_path_without_creation() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let parent = directory.path().join("absent-parent");
        let path = parent.join("missing.db");
        let path_str = path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF-8 test path"))?;
        assert!(Database::open_read_only(path_str, "test_passphrase").is_err());
        assert!(!parent.exists());
        Ok(())
    }

    /// CO2-30 pin: a garbage non-DB file classifies as `Corrupted`, never a
    /// misleading `PassphraseMismatch` credential error.
    #[test]
    fn garbage_non_db_file_classifies_as_corrupted_not_passphrase_mismatch() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("garbage.db");
        std::fs::write(&path, b"not a database at all\n")?;
        let path_str = path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF-8 test path"))?;
        let err = match Database::open(path_str, "any_passphrase").and_then(|db| db.sqlite_pool()) {
            Ok(_) => panic!("garbage file must not open"),
            Err(e) => e,
        };
        assert!(
            matches!(err, DatabaseError::Corrupted(_)),
            "garbage file must classify as Corrupted, got: {err:?}"
        );
        Ok(())
    }

    /// The probe's `SQLITE_CORRUPT` is structural-damage evidence and must
    /// classify as `Corrupted` even when the file shape alone would look like
    /// a valid encrypted database (the incident's page-aligned case).
    #[test]
    fn corrupt_probe_error_classifies_as_corrupted() {
        let error = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some("database disk image is malformed".to_string()),
        );
        let classified = classify_open_probe_failure("/nonexistent/page-aligned.db", Some(&error));
        assert!(
            matches!(classified, DatabaseError::Corrupted(_)),
            "SQLITE_CORRUPT must classify as Corrupted, got: {classified:?}"
        );
    }

    /// `SQLITE_NOTADB` stays ambiguous at the codec, so a page-aligned opaque
    /// file still classifies as a wrong passphrase — the existing contract.
    #[test]
    fn notadb_probe_error_on_valid_shape_classifies_as_passphrase_mismatch() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("encrypted-shape.db");
        std::fs::write(&path, vec![0u8; 4096])?;
        let path_str = path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF-8 test path"))?;
        let error = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_NOTADB),
            Some("file is not a database".to_string()),
        );
        let classified = classify_open_probe_failure(path_str, Some(&error));
        assert!(
            matches!(classified, DatabaseError::PassphraseMismatch(_)),
            "SQLITE_NOTADB on a valid encrypted shape must stay PassphraseMismatch, got: {classified:?}"
        );
        Ok(())
    }

    /// An operational probe failure (I/O, resource) is not passphrase
    /// evidence and must not be reported as a credential failure.
    #[test]
    fn operational_probe_error_is_not_a_credential_verdict() {
        let error = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
            Some("disk I/O error".to_string()),
        );
        let classified = classify_open_probe_failure("/nonexistent/io.db", Some(&error));
        assert!(
            matches!(classified, DatabaseError::SqlCipher(_)),
            "SQLITE_IOERR must surface as SqlCipher, got: {classified:?}"
        );
    }

    /// r2d2's default error handler logs the manager error's `Display`, so
    /// the pool error must carry the database path — a pathless
    /// `disk I/O error` is what made the 2026-12-06 incident's 42 log lines
    /// unattributable.
    #[test]
    fn pool_connection_error_names_its_database_path() {
        use r2d2::ManageConnection as _;

        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("attributed.db");
        let manager = SqliteConnectionManager::file(&path).with_init(|_| {
            Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
                Some("disk I/O error".to_string()),
            ))
        });
        let error = match manager.connect() {
            Ok(_) => panic!("init failure must surface"),
            Err(error) => error,
        };
        let message = error.to_string();
        assert!(
            message.contains(&*path.to_string_lossy()) && message.contains("disk I/O error"),
            "pool error must name its database path, got: {message}"
        );
    }

    /// End-to-end regression for the 2026-12-06 incident class: a database
    /// that decrypts cleanly (valid page HMACs) but is structurally corrupt
    /// must classify as `Corrupted`, never as a passphrase mismatch.
    #[test]
    fn structurally_corrupt_encrypted_db_classifies_as_corrupted() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("structurally-corrupt.db");
        let path_str = path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF-8 test path"))?
            .to_string();
        {
            let db = open_database(&path_str, "correct-pass")?;
            let pool = db.sqlite_pool()?;
            let conn = pool.get()?;
            conn.execute_batch("CREATE TABLE t(x);")?;
            conn.execute_batch(
                "PRAGMA writable_schema=ON; \
                 UPDATE sqlite_master SET sql='CREATE TABLE t(x' WHERE name='t';",
            )?;
        }
        let err = match Database::open(&path_str, "correct-pass").and_then(|db| db.sqlite_pool()) {
            Ok(_) => panic!("structurally corrupt DB must not open"),
            Err(e) => e,
        };
        assert!(
            matches!(err, DatabaseError::Corrupted(_)),
            "structural corruption must classify as Corrupted, got: {err:?}"
        );
        assert!(
            path.exists(),
            "a corrupt DB must be preserved for manual recovery"
        );
        Ok(())
    }

    #[test]
    fn open_database_memory_path_bypasses_file_pool() {
        let db = open_database(":memory:", "test_passphrase").unwrap();
        drop(db);
    }

    #[test]
    fn registry_open_memory_path_bypasses_file_pool() {
        let registry = DatabaseRegistry::new();
        let db = open_database_with_registry(&registry, ":memory:", "test_passphrase").unwrap();
        assert_eq!(db.path, ":memory:");
        let pool = db.sqlite_pool().unwrap();
        pool.get()
            .unwrap()
            .execute_batch("CREATE TABLE memory_probe (id INTEGER);")
            .unwrap();
    }

    #[test]
    fn lease_retry_absorbs_a_transient_shared_holder() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let lock_path = dir.path().join("retry.maintenance-lock");
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .expect("open lock file");
        holder.try_lock_shared().expect("take shared lease");
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(holder);
        });
        let contender = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .expect("reopen lock file");
        // Deadline exceeds the holder's remaining lease; the retry must absorb the race.
        try_lock_with_retry(&contender, true, std::time::Duration::from_secs(5))
            .expect("exclusive lease should succeed once the shared holder releases");
        releaser.join().expect("releaser thread");
    }

    #[test]
    fn lease_retry_gives_up_after_the_deadline() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let lock_path = dir.path().join("held.maintenance-lock");
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .expect("open lock file");
        _held.try_lock_shared().expect("take shared lease");
        let contender = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .expect("reopen lock file");
        let started = std::time::Instant::now();
        let error = try_lock_with_retry(&contender, true, std::time::Duration::from_millis(100))
            .expect_err("a held shared lease must block the deadline");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
    }

    /// Regression: the periodic maintenance checkpoint must not truncate the
    /// database. `incremental_vacuum` shrank the file while another process
    /// held a stale page-1 image, producing a WAL/DB page-count mismatch that
    /// made new-page allocation fail with SQLITE_CORRUPT (2026-12-06).
    #[test]
    fn checkpoint_does_not_truncate_free_pages() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("checkpoint-truncate.db");
        let path_str = path.to_string_lossy().into_owned();
        // `auto_vacuum` cannot be changed once WAL mode is active, so set
        // it on a fresh rollback-journal database first. The mode persists
        // in the header across the later WAL open.
        {
            let conn = rusqlite::Connection::open(&path)?;
            conn.execute_batch("PRAGMA key = 'test_passphrase'; PRAGMA auto_vacuum=INCREMENTAL;")?;
        }
        let db = Database::open(&path_str, "test_passphrase")?;
        {
            let pool = db.sqlite_pool()?;
            let conn = pool.get()?;
            conn.execute_batch("CREATE TABLE t(payload TEXT);")?;
            let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
            assert_eq!(auto_vacuum, 2, "test requires incremental auto_vacuum");
            conn.execute_batch("BEGIN;")?;
            for i in 0..5000 {
                conn.execute("INSERT INTO t(payload) VALUES (?1)", [format!("{i:01000}")])?;
            }
            conn.execute_batch("COMMIT; DELETE FROM t WHERE rowid > 100;")?;
        }
        let page_count = |db: &Database| -> anyhow::Result<i64> {
            let pool = db.sqlite_pool()?;
            let conn = pool.get()?;
            Ok(conn.query_row("PRAGMA page_count", [], |row| row.get(0))?)
        };
        let before = page_count(&db)?;
        db.checkpoint()?;
        let after = page_count(&db)?;
        assert_eq!(
            before, after,
            "checkpoint must not truncate free pages (before={before}, after={after})"
        );
        Ok(())
    }

    /// CORP-2: the live read-only opener sees WAL-resident writes and
    /// refuses every write at the storage boundary.
    #[test]
    fn read_only_live_sees_wal_writes_and_refuses_writes() {
        let db_path = temp_db_path("read-only-live");
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(format!("{db_path}-wal"));
        let _ = std::fs::remove_file(format!("{db_path}-shm"));

        let writer = Database::open(&db_path, "test_passphrase").expect("writer");
        let pool = writer.sqlite_pool().expect("writer pool");
        pool.get()
            .expect("writer connection")
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS live_probe (v TEXT);\
                 INSERT INTO live_probe VALUES ('wal-visible');",
            )
            .expect("seed through the WAL-mode writer");

        let reader = Database::open_read_only_live(&db_path, "test_passphrase").expect("reader");
        let reader_pool = reader.sqlite_pool().expect("reader pool");
        let connection = reader_pool.get().expect("reader connection");
        let value: String = connection
            .query_row("SELECT v FROM live_probe", [], |row| row.get(0))
            .expect("the live read sees the WAL-resident row");
        assert_eq!(value, "wal-visible");
        assert!(
            connection
                .execute_batch("INSERT INTO live_probe VALUES ('refused')")
                .is_err(),
            "query_only must refuse writes"
        );

        drop(connection);
        drop(reader_pool);
        drop(reader);
        drop(pool);
        drop(writer);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(format!("{db_path}-wal"));
        let _ = std::fs::remove_file(format!("{db_path}-shm"));
    }

    #[test]
    fn read_only_live_refuses_a_missing_file() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let missing = dir.path().join("missing.db");
        assert!(
            Database::open_read_only_live(&missing.to_string_lossy(), "test_passphrase").is_err(),
            "a read-only live open must never create the database"
        );
        assert!(!missing.exists());
    }

    /// STO-6: a NUL-containing passphrase is refused before any SQL is
    /// built, and the error never echoes the secret.
    #[test]
    fn nul_passphrase_is_refused_without_echo() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("nul.db");
        let secret = "abcdefgh\0suffix";
        let error = match Database::open(path.to_string_lossy().as_ref(), secret) {
            Ok(_) => panic!("a NUL passphrase must be refused"),
            Err(error) => error,
        };
        let text = error.to_string();
        assert!(!text.contains("abcdefgh"), "{text}");
        assert!(!text.contains("suffix"), "{text}");
        assert!(!path.exists(), "the database must not be created");
    }

    /// STO-1: a new database and its parent directory are owner-only.
    #[cfg(unix)]
    #[test]
    fn new_database_and_directory_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temporary directory");
        let db_dir = dir.path().join("nested");
        let db_path = db_dir.join("private.db");
        let database = Database::open(db_path.to_string_lossy().as_ref(), "test_passphrase")
            .expect("database");
        database.sqlite_pool().expect("pool");

        let file_mode = std::fs::metadata(&db_path)
            .expect("db metadata")
            .permissions()
            .mode()
            & 0o777;
        let dir_mode = std::fs::metadata(&db_dir)
            .expect("dir metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file_mode, 0o600, "database file must be owner-only");
        assert_eq!(dir_mode, 0o700, "database directory must be owner-only");
    }

    /// Characterization pin (RA-SN-1 / Wave 5a): a saturated pool times out
    /// within its configured deadline and serves immediately once the holder
    /// drops.
    #[test]
    fn pool_characterization_checkout_timeout_and_recovery_after_release() {
        let pool = r2d2::Pool::builder()
            .max_size(1)
            .connection_timeout(std::time::Duration::from_millis(60))
            .build(SqliteConnectionManager::memory())
            .expect("memory pool");
        assert_eq!(pool.max_size(), 1);

        let held = pool.get().expect("first checkout");
        let started = std::time::Instant::now();
        let err = pool
            .get()
            .err()
            .expect("second checkout must time out while sole slot is held");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "timeout took too long: {:?}",
            started.elapsed()
        );
        assert!(
            err.to_string().to_lowercase().contains("timed out"),
            "unexpected timeout error: {err}"
        );

        drop(held);
        let recovered = pool
            .get()
            .expect("pool must serve immediately once holder drops");
        let one: i64 = recovered
            .query_row("SELECT 1", [], |row| row.get(0))
            .expect("query");
        assert_eq!(one, 1);
    }

    /// Characterization pin (RA-SN-1 / Wave 5a): concurrent checkouts on a
    /// bounded file-backed WAL pool never deadlock or leak slots.
    #[test]
    fn pool_characterization_concurrent_bounded_checkouts_never_lose_slots() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("concurrent-pool.db");
        let pool = r2d2::Pool::builder()
            .max_size(2)
            .connection_timeout(std::time::Duration::from_secs(10))
            .build(SqliteConnectionManager::file(&path).with_init(crate::init_wal_pragmas))
            .expect("file pool");
        assert_eq!(pool.max_size(), 2);
        {
            let conn = pool.get().expect("setup conn");
            conn.execute_batch("CREATE TABLE hits (id INTEGER PRIMARY KEY, worker INTEGER);")
                .expect("schema");
        }

        std::thread::scope(|scope| {
            for worker in 0..4_i64 {
                let pool = pool.clone();
                scope.spawn(move || {
                    for _ in 0..10 {
                        let conn = pool.get().expect("concurrent checkout");
                        conn.execute("INSERT INTO hits (worker) VALUES (?1)", [worker])
                            .expect("insert");
                    }
                });
            }
        });

        let conn = pool.get().expect("verify conn");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM hits", [], |row| row.get(0))
            .expect("count");
        assert_eq!(count, 40);
    }

    /// Characterization pin (RA-SN-1 / Wave 5a): default `build()` fails fast
    /// when the target path cannot be opened.
    #[test]
    fn pool_characterization_eager_build_fails_fast_on_unwritable_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing_parent = dir.path().join("does-not-exist").join("nested.db");
        let err = crate::SqliteDriver::file_pool(&missing_parent.to_string_lossy())
            .err()
            .expect("eager file_pool build must fail on missing parent directory");
        assert!(!err.to_string().is_empty());
    }

    /// STO-2: an existing zero-length file is refused by every open mode
    /// and is never initialized into a fresh database.
    #[test]
    fn empty_existing_file_is_refused_by_every_open_mode() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("empty.db");
        std::fs::write(&path, b"").expect("empty file");
        let path_str = path.to_string_lossy().into_owned();

        assert!(Database::open(&path_str, "test_passphrase").is_err());
        assert!(Database::open_existing(&path_str, "test_passphrase").is_err());
        assert!(Database::open_read_only(&path_str, "test_passphrase").is_err());
        assert!(Database::open_read_only_live(&path_str, "test_passphrase").is_err());
        assert_eq!(
            std::fs::metadata(&path).expect("metadata").len(),
            0,
            "the empty file must not be initialized"
        );
    }
}
