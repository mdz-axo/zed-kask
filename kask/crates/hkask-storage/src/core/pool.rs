//! Bounded synchronous SQLite / SQLCipher connection pool.
//!
//! Replaces `r2d2` + `r2d2_sqlite` (Wave 5 / C6) with a zero-background-thread
//! pool tailored to local SQLite and SQLCipher databases:
//! - Connections are established outside the pool mutex via an RAII slot guard
//!   so SQLCipher's PBKDF2 KDF does not serialize concurrent checkouts or leak
//!   slots on error/panic.
//! - Dropping the last [`SqlitePool`] and [`PooledSqliteConnection`] handle
//!   drops every `rusqlite::Connection` and optional OS maintenance lease
//!   synchronously on that thread — eliminating background reaper races during
//!   passphrase rotation.
//! - Returning a connection that was dropped mid-transaction executes
//!   `ROLLBACK` first (preserving `:memory:` databases and warm SQLCipher
//!   sessions), dropping the connection only if it remains stuck out of
//!   autocommit mode.

use std::fmt;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use thiserror::Error;

/// Default maximum pool size when not explicitly configured.
const DEFAULT_MAX_SIZE: u32 = 8;

/// Default checkout wait deadline when not explicitly configured.
const DEFAULT_CONNECTION_TIMEOUT: Duration = Duration::from_secs(30);

/// Typed error surface for [`SqlitePool`] operations, always naming the
/// database path so failures are attributable in logs and recovery paths.
#[derive(Debug, Error)]
pub enum SqlitePoolError {
    #[error("{path}: {source}")]
    Sqlite {
        path: String,
        #[source]
        source: rusqlite::Error,
    },
    #[error(
        "{path}: timed out after {}s waiting for a pooled connection (max_size={max_size})",
        timeout.as_secs()
    )]
    Timeout {
        path: String,
        timeout: Duration,
        max_size: u32,
    },
    #[error("{path}: SQLite pool state lock poisoned")]
    LockPoisoned { path: String },
}

/// SQLite's connection is dropped before its optional maintenance lease
/// (Rust drops struct fields in declaration order).
pub struct LeasedSqliteConnection {
    connection: rusqlite::Connection,
    _lease: Option<Arc<std::fs::File>>,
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

enum PoolTarget {
    File(String),
    Memory,
}

type InitHook = dyn Fn(&mut rusqlite::Connection) -> rusqlite::Result<()> + Send + Sync;

struct PoolState {
    idle: Vec<LeasedSqliteConnection>,
    /// Total live + currently-establishing connections (`<= max_size`).
    total: usize,
}

struct SqlitePoolInner {
    target: PoolTarget,
    path_label: String,
    flags: rusqlite::OpenFlags,
    init: Option<Box<InitHook>>,
    lease: Option<Arc<std::fs::File>>,
    max_size: u32,
    connection_timeout: Duration,
    state: Mutex<PoolState>,
    available: Condvar,
}

impl SqlitePoolInner {
    fn connect(&self) -> Result<LeasedSqliteConnection, SqlitePoolError> {
        let mut connection = match &self.target {
            PoolTarget::File(path) => rusqlite::Connection::open_with_flags(path, self.flags),
            PoolTarget::Memory => rusqlite::Connection::open_in_memory_with_flags(self.flags),
        }
        .map_err(|source| SqlitePoolError::Sqlite {
            path: self.path_label.clone(),
            source,
        })?;

        if let Some(init) = &self.init {
            init(&mut connection).map_err(|source| SqlitePoolError::Sqlite {
                path: self.path_label.clone(),
                source,
            })?;
        }

        Ok(LeasedSqliteConnection {
            connection,
            _lease: self.lease.clone(),
        })
    }
}

/// Releases a reserved pool slot if `connect()` errors or panics before
/// constructing a [`PooledSqliteConnection`].
struct SlotGuard<'a> {
    inner: &'a SqlitePoolInner,
    armed: bool,
}

impl<'a> SlotGuard<'a> {
    fn new(inner: &'a SqlitePoolInner) -> Self {
        Self { inner, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for SlotGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.total = state.total.saturating_sub(1);
            self.inner.available.notify_one();
        }
    }
}

/// Cloneable handle to a bounded SQLite / SQLCipher connection pool.
#[derive(Clone)]
pub struct SqlitePool {
    inner: Arc<SqlitePoolInner>,
}

impl fmt::Debug for SqlitePool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqlitePool")
            .field("path", &self.inner.path_label)
            .field("max_size", &self.inner.max_size)
            .finish()
    }
}

impl SqlitePool {
    /// Start configuring a new [`SqlitePool`].
    pub fn builder() -> SqlitePoolBuilder {
        SqlitePoolBuilder::new()
    }

    /// Build a single-connection in-memory pool (no custom init hook).
    pub fn memory() -> Result<Self, SqlitePoolError> {
        Self::builder().memory().max_size(1).build()
    }

    /// Build a file-backed pool with default flags and `max_size(8)`.
    pub fn file(path: impl AsRef<Path>) -> Result<Self, SqlitePoolError> {
        Self::builder().file(path).build()
    }

    /// Maximum number of concurrent connections allowed by this pool.
    pub fn max_size(&self) -> u32 {
        self.inner.max_size
    }

    /// Acquire a pooled connection, waiting up to `connection_timeout` when
    /// the pool is at capacity.
    pub fn get(&self) -> Result<PooledSqliteConnection, SqlitePoolError> {
        let deadline = Instant::now() + self.inner.connection_timeout;
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| SqlitePoolError::LockPoisoned {
                path: self.inner.path_label.clone(),
            })?;

        loop {
            if let Some(conn) = state.idle.pop() {
                return Ok(PooledSqliteConnection {
                    conn: Some(conn),
                    pool: Arc::clone(&self.inner),
                });
            }

            if state.total < self.inner.max_size as usize {
                state.total += 1;
                drop(state);
                let mut slot = SlotGuard::new(&self.inner);
                let conn = self.inner.connect()?;
                slot.disarm();
                return Ok(PooledSqliteConnection {
                    conn: Some(conn),
                    pool: Arc::clone(&self.inner),
                });
            }

            let now = Instant::now();
            if now >= deadline {
                return Err(SqlitePoolError::Timeout {
                    path: self.inner.path_label.clone(),
                    timeout: self.inner.connection_timeout,
                    max_size: self.inner.max_size,
                });
            }
            let remaining = deadline.saturating_duration_since(now);
            let (guard, wait_res) = self
                .inner
                .available
                .wait_timeout(state, remaining)
                .map_err(|_| SqlitePoolError::LockPoisoned {
                    path: self.inner.path_label.clone(),
                })?;
            state = guard;

            if wait_res.timed_out()
                && state.idle.is_empty()
                && state.total >= self.inner.max_size as usize
                && Instant::now() >= deadline
            {
                return Err(SqlitePoolError::Timeout {
                    path: self.inner.path_label.clone(),
                    timeout: self.inner.connection_timeout,
                    max_size: self.inner.max_size,
                });
            }
        }
    }
}

/// RAII guard for a checked-out SQLite connection. Returns the connection to
/// the pool on drop (rolling back any leaked transaction first).
pub struct PooledSqliteConnection {
    conn: Option<LeasedSqliteConnection>,
    pool: Arc<SqlitePoolInner>,
}

impl fmt::Debug for PooledSqliteConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PooledSqliteConnection")
            .field("path", &self.pool.path_label)
            .finish()
    }
}

impl std::ops::Deref for PooledSqliteConnection {
    type Target = rusqlite::Connection;
    fn deref(&self) -> &Self::Target {
        self.conn
            .as_ref()
            .expect("pooled connection live until Drop")
    }
}

impl std::ops::DerefMut for PooledSqliteConnection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.conn
            .as_mut()
            .expect("pooled connection live until Drop")
    }
}

impl Drop for PooledSqliteConnection {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        if !conn.is_autocommit() {
            let _ = conn.execute_batch("ROLLBACK;");
        }
        if conn.is_autocommit() {
            let mut state = self
                .pool
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.idle.push(conn);
            self.pool.available.notify_one();
        } else {
            // Still out of autocommit after ROLLBACK: drop the broken
            // connection outside the pool lock and free its slot.
            drop(conn);
            let mut state = self
                .pool
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.total = state.total.saturating_sub(1);
            self.pool.available.notify_one();
        }
    }
}

/// Builder for [`SqlitePool`].
pub struct SqlitePoolBuilder {
    target: PoolTarget,
    path_label: String,
    flags: rusqlite::OpenFlags,
    init: Option<Box<InitHook>>,
    lease: Option<Arc<std::fs::File>>,
    max_size: u32,
    connection_timeout: Duration,
}

impl SqlitePoolBuilder {
    fn new() -> Self {
        Self {
            target: PoolTarget::Memory,
            path_label: ":memory:".to_string(),
            flags: rusqlite::OpenFlags::default(),
            init: None,
            lease: None,
            max_size: DEFAULT_MAX_SIZE,
            connection_timeout: DEFAULT_CONNECTION_TIMEOUT,
        }
    }

    pub fn file(mut self, path: impl AsRef<Path>) -> Self {
        let path_str = path.as_ref().to_string_lossy().into_owned();
        self.target = PoolTarget::File(path_str.clone());
        self.path_label = path_str;
        self
    }

    pub fn memory(mut self) -> Self {
        self.target = PoolTarget::Memory;
        self.path_label = ":memory:".to_string();
        self
    }

    pub fn flags(mut self, flags: rusqlite::OpenFlags) -> Self {
        self.flags = flags;
        self
    }

    pub fn init<F>(mut self, initialize: F) -> Self
    where
        F: Fn(&mut rusqlite::Connection) -> rusqlite::Result<()> + Send + Sync + 'static,
    {
        self.init = Some(Box::new(initialize));
        self
    }

    pub fn max_size(mut self, max_size: u32) -> Self {
        self.max_size = max_size.max(1);
        self
    }

    pub fn connection_timeout(mut self, timeout: Duration) -> Self {
        self.connection_timeout = timeout;
        self
    }

    pub(crate) fn lease(mut self, lease: Arc<std::fs::File>) -> Self {
        self.lease = Some(lease);
        self
    }

    /// Build the pool and eagerly establish 1 connection so bad paths or
    /// PRAGMA/init errors fail immediately at construction time.
    pub fn build(self) -> Result<SqlitePool, SqlitePoolError> {
        let inner = SqlitePoolInner {
            target: self.target,
            path_label: self.path_label,
            flags: self.flags,
            init: self.init,
            lease: self.lease,
            max_size: self.max_size,
            connection_timeout: self.connection_timeout,
            state: Mutex::new(PoolState {
                idle: Vec::with_capacity(self.max_size as usize),
                total: 0,
            }),
            available: Condvar::new(),
        };
        let first = inner.connect()?;
        {
            let mut state = inner
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.idle.push(first);
            state.total = 1;
        }
        Ok(SqlitePool {
            inner: Arc::new(inner),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mid_transaction_drop_rolls_back_and_preserves_in_memory_db() {
        let pool = SqlitePool::memory().expect("memory pool");
        {
            let conn = pool.get().expect("setup");
            conn.execute_batch(
                "CREATE TABLE items (id INTEGER PRIMARY KEY, val TEXT);
                 INSERT INTO items (val) VALUES ('committed');",
            )
            .expect("seed");
        }
        {
            let conn = pool.get().expect("leaked txn");
            conn.execute_batch("BEGIN; INSERT INTO items (val) VALUES ('uncommitted');")
                .expect("begin + insert");
            assert!(!conn.is_autocommit());
            // Drop without COMMIT or ROLLBACK.
        }
        let conn = pool.get().expect("recovered conn");
        assert!(conn.is_autocommit(), "returned connection must be clean");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM items", [], |row| row.get(0))
            .expect("in-memory table must still exist with committed row only");
        assert_eq!(count, 1);
    }

    #[test]
    fn connect_failure_releases_reserved_slot() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_hook = Arc::clone(&attempts);
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("slot-release.db");
        let pool = SqlitePool::builder()
            .file(&path)
            .max_size(2)
            .connection_timeout(Duration::from_millis(200))
            .init(move |_| {
                let n = attempts_hook.fetch_add(1, Ordering::SeqCst);
                // Attempt 0 (build) succeeds; attempt 1 fails; attempt 2 succeeds.
                if n == 1 {
                    Err(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
                        Some("injected transient connect error".to_string()),
                    ))
                } else {
                    Ok(())
                }
            })
            .build()
            .expect("initial build");

        let _held = pool.get().expect("first slot");
        let err = pool
            .get()
            .expect_err("second slot connect failure must surface");
        assert!(err.to_string().contains("injected transient connect error"));

        // Slot must have been released so a retry succeeds immediately.
        let _second = pool
            .get()
            .expect("slot released after connect error must succeed");
    }
}
