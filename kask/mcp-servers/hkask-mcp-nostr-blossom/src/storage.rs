//! Content-addressed blob storage on disk + SQLite reference-counted
//! metadata index (`blobs` + `owners`).
//!
//! Blobs live at `<store_dir>/blobs/<aa>/<sha256>` and are always written via a
//! staging temp file under `<store_dir>/tmp/` before atomic rename.

use std::collections::hash_map::RandomState;
use std::fs::{File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlobRecord {
    pub sha256: String,
    pub mime_type: String,
    pub size: u64,
    pub uploaded_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitOutcome {
    pub record: BlobRecord,
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StorageStats {
    pub blob_count: u64,
    pub total_bytes: u64,
}

#[derive(Debug)]
pub enum DeleteOutcome {
    NotFound,
    NotOwner,
    /// Removed this author's ownership ref; other owners still retain the blob.
    RefRemoved {
        remaining_owners: u64,
    },
    /// Removed the last owner and unlinked the blob file.
    BlobDeleted,
    /// Removed the last owner, but the file could not be unlinked (or the
    /// metadata finalize failed). A tombstone remains and startup retries the
    /// cleanup; this is never reported as a completed delete.
    BlobDeletePending {
        reason: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("{context}: {source}")]
    Io {
        context: &'static str,
        #[source]
        source: std::io::Error,
    },
    #[error("{context}: {source}")]
    Db {
        context: &'static str,
        #[source]
        source: rusqlite::Error,
    },
    #[error(
        "local Blossom quota exceeded ({current_bytes} + {incoming_bytes} > {max_bytes} bytes)"
    )]
    QuotaExceeded {
        current_bytes: u64,
        incoming_bytes: u64,
        max_bytes: u64,
    },
}

impl StorageError {
    fn io(context: &'static str) -> impl FnOnce(std::io::Error) -> Self {
        move |source| Self::Io { context, source }
    }

    fn db(context: &'static str) -> impl FnOnce(rusqlite::Error) -> Self {
        move |source| Self::Db { context, source }
    }
}

pub struct BlobStore {
    root: PathBuf,
    conn: Mutex<Connection>,
}

/// Cross-process mutation lock for one store directory. Advisory and
/// cooperative: every mutating path in this module takes it before changing
/// blobs, owners, or tombstones, so an upload cannot interleave with a
/// last-owner delete's tombstone/unlink/finalize sequence.
struct StoreLock {
    file: File,
}

impl StoreLock {
    fn acquire(root: &Path) -> Result<Self, StorageError> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("store.lock"))
            .map_err(StorageError::io("failed to open store lock"))?;
        file.lock()
            .map_err(StorageError::io("failed to lock store"))?;
        Ok(Self { file })
    }

    #[cfg(test)]
    fn try_acquire(root: &Path) -> Result<Self, StorageError> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("store.lock"))
            .map_err(StorageError::io("failed to open store lock"))?;
        file.try_lock().map_err(|error| {
            StorageError::io("failed to lock store")(std::io::Error::other(error))
        })?;
        Ok(Self { file })
    }
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// Per-process random key and counter for staging names. `RandomState` is
/// seeded from the OS RNG, so two processes sharing one store do not generate
/// the same sequence; the counter and nanosecond clock keep names distinct
/// within this process.
static STAGING_RANDOM: LazyLock<RandomState> = LazyLock::new(RandomState::new);
static STAGING_COUNTER: AtomicU64 = AtomicU64::new(0);

impl std::fmt::Debug for BlobStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlobStore")
            .field("root", &self.root)
            .finish()
    }
}

impl BlobStore {
    pub fn open(root: PathBuf) -> Result<Self, StorageError> {
        std::fs::create_dir_all(root.join("blobs"))
            .map_err(StorageError::io("failed to create blobs dir"))?;
        std::fs::create_dir_all(root.join("tmp"))
            .map_err(StorageError::io("failed to create tmp dir"))?;
        let db_path = root.join("index.db");
        let conn =
            Connection::open(&db_path).map_err(StorageError::db("failed to open index.db"))?;
        conn.execute_batch(hkask_storage::WAL_PRAGMA_BATCH)
            .map_err(StorageError::db("failed to initialize Blossom pragmas"))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS blobs (
                 sha256 TEXT PRIMARY KEY,
                 mime_type TEXT NOT NULL,
                 size INTEGER NOT NULL,
                 uploaded_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS owners (
                 sha256 TEXT NOT NULL REFERENCES blobs(sha256) ON DELETE CASCADE,
                 pubkey_hex TEXT NOT NULL,
                 PRIMARY KEY (sha256, pubkey_hex)
             );
             CREATE INDEX IF NOT EXISTS idx_owners_pubkey ON owners(pubkey_hex);
             CREATE TABLE IF NOT EXISTS pending_deletions (
                 sha256 TEXT PRIMARY KEY REFERENCES blobs(sha256) ON DELETE CASCADE,
                 requested_at INTEGER NOT NULL
             );",
        )
        .map_err(StorageError::db("failed to initialize Blossom schema"))?;
        let store = Self {
            root,
            conn: Mutex::new(conn),
        };
        // Retry tombstones from a prior process. Failure stays visible in the
        // log and in `pending_deletions`; it is not reported as a successful
        // delete.
        if let Err(error) = store.retry_pending_deletions() {
            tracing::warn!(
                target: "hkask.mcp.blossom",
                %error,
                "startup could not finish all pending blob deletions"
            );
        }
        Ok(store)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn blob_path(&self, sha256: &str) -> PathBuf {
        let prefix = &sha256[..2];
        self.root.join("blobs").join(prefix).join(sha256)
    }

    /// Create a uniquely named staging file under `<root>/tmp/` for one
    /// upload, returning its path and the exclusively owned open file.
    ///
    /// The name carries the pid, a per-process random key, a counter, and the
    /// nanosecond clock, and is opened with `create_new(true)`, so two
    /// processes sharing one store can never stage to the same path (the old
    /// per-process nonce made every process use `upload-1.part`, and
    /// `File::create` truncated the other writer's bytes). A name collision is
    /// retried rather than truncating.
    pub fn create_staged_file(&self) -> Result<(PathBuf, std::fs::File), StorageError> {
        const MAX_ATTEMPTS: usize = 16;
        for _ in 0..MAX_ATTEMPTS {
            let mut hasher = STAGING_RANDOM.build_hasher();
            hasher.write_u64(std::process::id() as u64);
            hasher.write_u64(STAGING_COUNTER.fetch_add(1, Ordering::Relaxed));
            hasher.write_u128(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0),
            );
            let name = format!(
                "upload-{}-{:016x}.part",
                std::process::id(),
                hasher.finish()
            );
            let path = self.root.join("tmp").join(name);
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => return Ok((path, file)),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(StorageError::io("failed to create staged upload")(err));
                }
            }
        }
        Err(StorageError::Io {
            context: "failed to create a unique staged upload",
            source: std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "staging name collisions exhausted",
            ),
        })
    }

    pub fn stats(&self) -> Result<StorageStats, StorageError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let (count, total): (i64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(size), 0) FROM blobs b
                                 WHERE NOT EXISTS (
                                     SELECT 1 FROM pending_deletions p WHERE p.sha256 = b.sha256
                                 )",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(StorageError::db("stats query failed"))?;
        Ok(StorageStats {
            blob_count: count.max(0) as u64,
            total_bytes: total.max(0) as u64,
        })
    }

    pub fn get_blob(&self, sha256: &str) -> Result<Option<BlobRecord>, StorageError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        conn.query_row(
            "SELECT sha256, mime_type, size, uploaded_at FROM blobs b
             WHERE b.sha256 = ?1
               AND NOT EXISTS (
                   SELECT 1 FROM pending_deletions p WHERE p.sha256 = b.sha256
               )",
            params![sha256],
            |row| {
                Ok(BlobRecord {
                    sha256: row.get(0)?,
                    mime_type: row.get(1)?,
                    size: row.get::<_, i64>(2)?.max(0) as u64,
                    uploaded_at: row.get::<_, i64>(3)?.max(0) as u64,
                })
            },
        )
        .optional()
        .map_err(StorageError::db("get_blob failed"))
    }

    pub fn list_by_owner(
        &self,
        pubkey_hex: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BlobRecord>, StorageError> {
        self.list_by_owner_in_range(pubkey_hex, None, None, limit)
    }

    pub fn list_by_owner_in_range(
        &self,
        pubkey_hex: Option<&str>,
        since: Option<u64>,
        until: Option<u64>,
        limit: usize,
    ) -> Result<Vec<BlobRecord>, StorageError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let since_i64 = since.map(|v| v.min(i64::MAX as u64) as i64);
        let until_i64 = until.map(|v| v.min(i64::MAX as u64) as i64);
        let mut out = Vec::new();
        if let Some(pk) = pubkey_hex {
            let mut stmt = conn
                .prepare(
                    "SELECT b.sha256, b.mime_type, b.size, b.uploaded_at
                     FROM blobs b
                     INNER JOIN owners o ON o.sha256 = b.sha256
                     WHERE o.pubkey_hex = ?1
                       AND (?2 IS NULL OR b.uploaded_at >= ?2)
                       AND (?3 IS NULL OR b.uploaded_at <= ?3)
                       AND NOT EXISTS (
                           SELECT 1 FROM pending_deletions p WHERE p.sha256 = b.sha256
                       )
                     ORDER BY b.uploaded_at DESC, b.sha256 ASC
                     LIMIT ?4",
                )
                .map_err(StorageError::db("list_by_owner prepare failed"))?;
            let rows = stmt
                .query_map(params![pk, since_i64, until_i64, limit as i64], |row| {
                    Ok(BlobRecord {
                        sha256: row.get(0)?,
                        mime_type: row.get(1)?,
                        size: row.get::<_, i64>(2)?.max(0) as u64,
                        uploaded_at: row.get::<_, i64>(3)?.max(0) as u64,
                    })
                })
                .map_err(StorageError::db("list_by_owner query failed"))?;
            for row in rows {
                out.push(row.map_err(StorageError::db("row decode failed"))?);
            }
        } else {
            let mut stmt = conn
                .prepare(
                    "SELECT sha256, mime_type, size, uploaded_at
                     FROM blobs b
                     WHERE (?1 IS NULL OR uploaded_at >= ?1)
                       AND (?2 IS NULL OR uploaded_at <= ?2)
                       AND NOT EXISTS (
                           SELECT 1 FROM pending_deletions p WHERE p.sha256 = b.sha256
                       )
                     ORDER BY uploaded_at DESC, sha256 ASC
                     LIMIT ?3",
                )
                .map_err(StorageError::db("list_all prepare failed"))?;
            let rows = stmt
                .query_map(params![since_i64, until_i64, limit as i64], |row| {
                    Ok(BlobRecord {
                        sha256: row.get(0)?,
                        mime_type: row.get(1)?,
                        size: row.get::<_, i64>(2)?.max(0) as u64,
                        uploaded_at: row.get::<_, i64>(3)?.max(0) as u64,
                    })
                })
                .map_err(StorageError::db("list_all query failed"))?;
            for row in rows {
                out.push(row.map_err(StorageError::db("row decode failed"))?);
            }
        }
        Ok(out)
    }

    /// Check whether admitting `incoming_bytes` for `sha256` (if not already
    /// stored) fits within `max_bytes` (`0` = unlimited).
    pub fn check_quota(
        &self,
        sha256: Option<&str>,
        incoming_bytes: u64,
        max_bytes: u64,
    ) -> Result<(), StorageError> {
        if max_bytes == 0 {
            return Ok(());
        }
        if let Some(hash) = sha256
            && self.get_blob(hash)?.is_some()
        {
            // Already stored on disk; adding an owner ref uses zero extra blob bytes.
            return Ok(());
        }
        let stats = self.stats()?;
        if stats.total_bytes.saturating_add(incoming_bytes) > max_bytes {
            return Err(StorageError::QuotaExceeded {
                current_bytes: stats.total_bytes,
                incoming_bytes,
                max_bytes,
            });
        }
        Ok(())
    }

    /// Commit a verified staged temp file into `<root>/blobs/<aa>/<sha256>`
    /// and record `(sha256, pubkey_hex)` ownership.
    pub fn commit_blob(
        &self,
        temp_file: &Path,
        sha256: &str,
        mime_type: &str,
        size: u64,
        pubkey_hex: &str,
        max_bytes: u64,
    ) -> Result<BlobRecord, StorageError> {
        self.commit_blob_with_outcome(temp_file, sha256, mime_type, size, pubkey_hex, max_bytes)
            .map(|outcome| outcome.record)
    }

    /// Like [`Self::commit_blob`], also reporting whether the blob was newly
    /// created (`created: true`) or already existed (`created: false`).
    pub fn commit_blob_with_outcome(
        &self,
        temp_file: &Path,
        sha256: &str,
        mime_type: &str,
        size: u64,
        pubkey_hex: &str,
        max_bytes: u64,
    ) -> Result<CommitOutcome, StorageError> {
        let _store_lock = StoreLock::acquire(&self.root)?;
        // A tombstoned blob is logically gone. Finish its cleanup before a
        // same-hash upload can reuse the path, otherwise the pending unlink
        // could delete the newly uploaded bytes.
        if self.pending_deletion_exists(sha256)? {
            self.retry_pending_deletion(sha256)?;
        }
        let dest = self.blob_path(sha256);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(StorageError::io("failed to create blob prefix dir"))?;
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = conn
            .unchecked_transaction()
            .map_err(StorageError::db("failed to begin blob commit transaction"))?;
        let existing: Option<BlobRecord> = tx
            .query_row(
                "SELECT sha256, mime_type, size, uploaded_at FROM blobs WHERE sha256 = ?1",
                params![sha256],
                |row| {
                    Ok(BlobRecord {
                        sha256: row.get(0)?,
                        mime_type: row.get(1)?,
                        size: row.get::<_, i64>(2)?.max(0) as u64,
                        uploaded_at: row.get::<_, i64>(3)?.max(0) as u64,
                    })
                },
            )
            .optional()
            .map_err(StorageError::db("lookup failed"))?;

        let mut moved_new_file = false;
        let record = if let Some(rec) = existing {
            let _ = std::fs::remove_file(temp_file);
            rec
        } else {
            if max_bytes > 0 {
                let total: i64 = tx
                    .query_row("SELECT COALESCE(SUM(size), 0) FROM blobs", [], |r| r.get(0))
                    .map_err(StorageError::db("quota query failed"))?;
                let current_bytes = total.max(0) as u64;
                if current_bytes.saturating_add(size) > max_bytes {
                    let _ = std::fs::remove_file(temp_file);
                    return Err(StorageError::QuotaExceeded {
                        current_bytes,
                        incoming_bytes: size,
                        max_bytes,
                    });
                }
            }
            std::fs::rename(temp_file, &dest)
                .map_err(StorageError::io("failed to move staged blob into place"))?;
            moved_new_file = true;
            if let Err(err) = tx.execute(
                "INSERT INTO blobs (sha256, mime_type, size, uploaded_at) VALUES (?1, ?2, ?3, ?4)",
                params![sha256, mime_type, size as i64, now as i64],
            ) {
                let _ = std::fs::remove_file(&dest);
                return Err(StorageError::db("failed to insert blob row")(err));
            }
            BlobRecord {
                sha256: sha256.to_string(),
                mime_type: mime_type.to_string(),
                size,
                uploaded_at: now,
            }
        };

        if let Err(err) = tx.execute(
            "INSERT OR IGNORE INTO owners (sha256, pubkey_hex) VALUES (?1, ?2)",
            params![sha256, pubkey_hex],
        ) {
            if moved_new_file {
                let _ = std::fs::remove_file(&dest);
            }
            return Err(StorageError::db("failed to record blob owner")(err));
        }

        if let Err(err) = tx.commit() {
            if moved_new_file {
                let _ = std::fs::remove_file(&dest);
            }
            return Err(StorageError::db("failed to commit blob transaction")(err));
        }

        Ok(CommitOutcome {
            record,
            created: moved_new_file,
        })
    }

    /// Remove `pubkey_hex`'s ownership of `sha256`.
    ///
    /// The last owner transitions the blob into a durable tombstone first.
    /// The file is then unlinked and the metadata finalized. An unlink or
    /// finalize failure is reported as `BlobDeletePending`; the tombstone is
    /// retried at startup and excluded from reads/stats until cleanup finishes.
    pub fn delete_owner(
        &self,
        sha256: &str,
        pubkey_hex: &str,
    ) -> Result<DeleteOutcome, StorageError> {
        let _store_lock = StoreLock::acquire(&self.root)?;
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = conn
            .unchecked_transaction()
            .map_err(StorageError::db("failed to begin delete transaction"))?;
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM blobs WHERE sha256 = ?1)",
                params![sha256],
                |row| row.get(0),
            )
            .map_err(StorageError::db("exists query failed"))?;
        if !exists {
            return Ok(DeleteOutcome::NotFound);
        }
        let deleted_refs = tx
            .execute(
                "DELETE FROM owners WHERE sha256 = ?1 AND pubkey_hex = ?2",
                params![sha256, pubkey_hex],
            )
            .map_err(StorageError::db("delete owner failed"))?;
        if deleted_refs == 0 {
            return Ok(DeleteOutcome::NotOwner);
        }
        let remaining: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM owners WHERE sha256 = ?1",
                params![sha256],
                |row| row.get(0),
            )
            .map_err(StorageError::db("remaining owners query failed"))?;
        if remaining == 0 {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            tx.execute(
                "INSERT OR IGNORE INTO pending_deletions (sha256, requested_at) VALUES (?1, ?2)",
                params![sha256, now as i64],
            )
            .map_err(StorageError::db("failed to record deletion tombstone"))?;
            tx.commit()
                .map_err(StorageError::db("failed to commit blob deletion"))?;
            drop(conn);

            match self.retry_pending_deletion(sha256) {
                Ok(()) => Ok(DeleteOutcome::BlobDeleted),
                Err(error) => {
                    let reason = error.to_string();
                    tracing::warn!(
                        target: "hkask.mcp.blossom",
                        sha256,
                        %reason,
                        "blob file deletion is pending"
                    );
                    Ok(DeleteOutcome::BlobDeletePending { reason })
                }
            }
        } else {
            tx.commit()
                .map_err(StorageError::db("failed to commit owner removal"))?;
            Ok(DeleteOutcome::RefRemoved {
                remaining_owners: remaining as u64,
            })
        }
    }

    /// Number of blobs whose file cleanup is still pending.
    pub fn pending_deletion_count(&self) -> Result<u64, StorageError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM pending_deletions", [], |row| {
                row.get(0)
            })
            .map_err(StorageError::db("pending deletion count failed"))?;
        Ok(count.max(0) as u64)
    }

    fn pending_deletion_exists(&self, sha256: &str) -> Result<bool, StorageError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pending_deletions WHERE sha256 = ?1)",
            params![sha256],
            |row| row.get(0),
        )
        .map_err(StorageError::db("pending deletion lookup failed"))
    }

    fn pending_deletion_hashes(&self) -> Result<Vec<String>, StorageError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stmt = conn
            .prepare("SELECT sha256 FROM pending_deletions ORDER BY requested_at, sha256")
            .map_err(StorageError::db("pending deletion list prepare failed"))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(StorageError::db("pending deletion list failed"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::db("pending deletion row decode failed"))
    }

    /// Retry every tombstone. The first failure is returned after all entries
    /// have been attempted; successful entries are finalized and removed.
    pub fn retry_pending_deletions(&self) -> Result<(), StorageError> {
        let _store_lock = StoreLock::acquire(&self.root)?;
        let mut first_error = None;
        for sha256 in self.pending_deletion_hashes()? {
            if let Err(error) = self.retry_pending_deletion(&sha256) {
                tracing::warn!(
                    target: "hkask.mcp.blossom",
                    sha256 = %sha256,
                    %error,
                    "pending blob deletion still blocked"
                );
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn retry_pending_deletion(&self, sha256: &str) -> Result<(), StorageError> {
        let path = self.blob_path(sha256);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(StorageError::io("failed to unlink tombstoned blob")(error));
            }
        }
        self.finalize_deletion(sha256)
    }

    fn finalize_deletion(&self, sha256: &str) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = conn
            .unchecked_transaction()
            .map_err(StorageError::db("failed to begin deletion finalize"))?;
        tx.execute("DELETE FROM blobs WHERE sha256 = ?1", params![sha256])
            .map_err(StorageError::db("failed to finalize blob row deletion"))?;
        tx.commit()
            .map_err(StorageError::db("failed to commit deletion finalize"))
    }
}

#[cfg(test)]
mod staging_tests {
    use super::*;
    use sha2::{Digest as _, Sha256};
    use std::io::Write as _;

    /// Two writers sharing one store must stage to distinct files and commit
    /// their own bytes. Two `BlobStore` handles on one directory stand in for
    /// two processes: with the old per-process nonce both used
    /// `upload-1.part`, and the second `File::create` truncated the first's
    /// staged bytes.
    #[test]
    fn two_writers_stage_to_distinct_files_and_commit_their_own_bytes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store_a = BlobStore::open(dir.path().to_path_buf()).expect("open store A");
        let store_b = BlobStore::open(dir.path().to_path_buf()).expect("open store B");

        let (path_a, mut file_a) = store_a.create_staged_file().expect("writer A stages");
        let (path_b, mut file_b) = store_b.create_staged_file().expect("writer B stages");
        assert_ne!(path_a, path_b, "writers must not share a staging path");

        let bytes_a = b"writer A payload";
        let bytes_b = b"writer B payload, different length";
        file_a.write_all(bytes_a).expect("A writes");
        file_b.write_all(bytes_b).expect("B writes");
        file_a.flush().expect("A flushes");
        file_b.flush().expect("B flushes");
        drop(file_a);
        drop(file_b);

        let sha_a = hex::encode(Sha256::digest(bytes_a));
        let sha_b = hex::encode(Sha256::digest(bytes_b));
        store_a
            .commit_blob(
                &path_a,
                &sha_a,
                "application/octet-stream",
                bytes_a.len() as u64,
                &"a".repeat(64),
                0,
            )
            .expect("A commits");
        store_b
            .commit_blob(
                &path_b,
                &sha_b,
                "application/octet-stream",
                bytes_b.len() as u64,
                &"b".repeat(64),
                0,
            )
            .expect("B commits");

        assert_eq!(
            std::fs::read(store_a.blob_path(&sha_a))
                .expect("A blob")
                .as_slice(),
            bytes_a.as_slice()
        );
        assert_eq!(
            std::fs::read(store_b.blob_path(&sha_b))
                .expect("B blob")
                .as_slice(),
            bytes_b.as_slice()
        );
    }
}

#[cfg(test)]
mod deletion_tests {
    use super::*;
    use sha2::{Digest as _, Sha256};
    use std::io::Write as _;

    fn store_with_blob() -> (tempfile::TempDir, BlobStore, String, String) {
        let directory = tempfile::tempdir().expect("tempdir");
        let store = BlobStore::open(directory.path().join("store")).expect("open store");
        let bytes = b"tombstone test payload";
        let sha256 = hex::encode(Sha256::digest(bytes));
        let owner = "a".repeat(64);
        let (staged, mut file) = store.create_staged_file().expect("stage");
        file.write_all(bytes).expect("write staged");
        drop(file);
        store
            .commit_blob(
                &staged,
                &sha256,
                "application/octet-stream",
                bytes.len() as u64,
                &owner,
                0,
            )
            .expect("commit blob");
        (directory, store, sha256, owner)
    }

    #[test]
    fn last_owner_delete_unlinks_file_then_finalizes() {
        let (_directory, store, sha256, owner) = store_with_blob();
        let path = store.blob_path(&sha256);
        assert!(matches!(
            store.delete_owner(&sha256, &owner).expect("delete"),
            DeleteOutcome::BlobDeleted
        ));
        assert!(!path.exists(), "blob file must be gone");
        assert!(store.get_blob(&sha256).expect("get").is_none());
        assert_eq!(store.pending_deletion_count().expect("pending"), 0);
    }

    #[test]
    fn unlink_failure_leaves_a_retryable_tombstone_not_a_false_success() {
        let (directory, store, sha256, owner) = store_with_blob();
        let path = store.blob_path(&sha256);
        std::fs::remove_file(&path).expect("remove fixture file");
        std::fs::create_dir(&path).expect("directory makes unlink fail deterministically");

        let outcome = store.delete_owner(&sha256, &owner).expect("delete");
        assert!(
            matches!(outcome, DeleteOutcome::BlobDeletePending { .. }),
            "unlink failure must not be reported as deleted: {outcome:?}"
        );
        assert!(path.exists(), "failed unlink must leave the path in place");
        assert_eq!(store.pending_deletion_count().expect("pending"), 1);
        assert!(
            store.get_blob(&sha256).expect("get").is_none(),
            "tombstoned blobs must be invisible to reads"
        );
        assert_eq!(
            store.stats().expect("stats").blob_count,
            0,
            "tombstoned blobs must not consume quota or appear in stats"
        );

        // Startup retry finalizes once the blocking path is gone.
        std::fs::remove_dir(&path).expect("remove blocking directory");
        drop(store);
        let reopened = BlobStore::open(directory.path().join("store")).expect("reopen store");
        assert_eq!(reopened.pending_deletion_count().expect("pending"), 0);
        assert!(reopened.get_blob(&sha256).expect("get").is_none());
    }

    #[test]
    fn store_lock_excludes_a_second_handle() {
        let directory = tempfile::tempdir().expect("tempdir");
        let first = StoreLock::acquire(directory.path()).expect("first lock");
        assert!(
            StoreLock::try_acquire(directory.path()).is_err(),
            "a second handle must not acquire the store lock"
        );
        drop(first);
        assert!(
            StoreLock::try_acquire(directory.path()).is_ok(),
            "releasing the first lock must admit the next handle"
        );
    }

    #[test]
    fn concurrent_upload_and_last_owner_delete_preserve_successful_upload() {
        let (directory, store_a, sha256, owner_a) = store_with_blob();
        let store_b = BlobStore::open(directory.path().join("store")).expect("open store B");
        let bytes = b"tombstone test payload";
        let (staged_b, mut file) = store_b.create_staged_file().expect("stage B");
        file.write_all(bytes).expect("write B");
        drop(file);
        let owner_b = "b".repeat(64);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));

        let delete_thread = {
            let barrier = barrier.clone();
            let sha256 = sha256.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let result = store_a.delete_owner(&sha256, &owner_a);
                (store_a, result)
            })
        };
        let upload_thread = {
            let sha256 = sha256.clone();
            let owner_b = owner_b.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let result = store_b.commit_blob(
                    &staged_b,
                    &sha256,
                    "application/octet-stream",
                    bytes.len() as u64,
                    &owner_b,
                    0,
                );
                (store_b, result)
            })
        };

        let (_store_a, delete_result) = delete_thread.join().expect("delete thread");
        let (_store_b, upload_result) = upload_thread.join().expect("upload thread");
        assert!(delete_result.is_ok(), "delete failed: {delete_result:?}");
        assert!(upload_result.is_ok(), "upload failed: {upload_result:?}");

        let store = BlobStore::open(directory.path().join("store")).expect("reopen store");
        let owned = store
            .list_by_owner_in_range(Some(&owner_b), None, None, 10)
            .expect("list B's blobs");
        assert!(
            owned.iter().any(|record| record.sha256 == sha256),
            "a successful upload must remain owned and readable"
        );
        assert!(
            store.blob_path(&sha256).exists(),
            "a successful upload's bytes must remain"
        );
    }
}

#[cfg(test)]
mod prop_tests {
    use super::*;
    use proptest::prelude::*;
    use sha2::{Digest as _, Sha256};
    use std::collections::{BTreeMap, BTreeSet};

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]

        /// Reference-counted blob ownership, content-addressed deduplication,
        /// quota ceiling, and unlink-on-zero-owners conservation across
        /// arbitrary commit/delete sequences.
        #[test]
        fn blob_store_refcount_quota_and_disk_files_conserve(
            quota in 16u64..=128,
            ops in prop::collection::vec(
                (
                    any::<bool>(),      // true = commit, false = delete_owner
                    0u8..4,             // owner bucket
                    0u8..6,             // payload bucket (forces dedup)
                    4u8..=40,           // payload size for bucket
                ),
                1..=20
            ),
        ) {
            let dir = tempfile::tempdir().expect("tempdir");
            let store = BlobStore::open(dir.path().to_path_buf()).expect("open store");
            let owners = [
                "1".repeat(64),
                "2".repeat(64),
                "3".repeat(64),
                "4".repeat(64),
            ];
            // Precompute deterministic payloads per bucket so repeated buckets
            // produce the exact same sha256 (exercising content-addressed dedup).
            let mut bucket_payloads: BTreeMap<u8, (String, Vec<u8>)> = BTreeMap::new();
            // Ground-truth model: sha256 -> (size, set of owners)
            let mut model: BTreeMap<String, (u64, BTreeSet<String>)> = BTreeMap::new();

            for (_step, (is_commit, owner_idx, payload_bucket, raw_len)) in
                ops.into_iter().enumerate()
            {
                let owner = &owners[(owner_idx as usize) % owners.len()];
                let (sha256, bytes) = bucket_payloads
                    .entry(payload_bucket)
                    .or_insert_with(|| {
                        let data: Vec<u8> = (0..raw_len)
                            .map(|i| payload_bucket.wrapping_mul(31).wrapping_add(i))
                            .collect();
                        let digest = hex::encode(Sha256::digest(&data));
                        (digest, data)
                    })
                    .clone();
                let size = bytes.len() as u64;

                if is_commit {
                    let (temp, staged_file) = store.create_staged_file().expect("stage temp");
                    drop(staged_file);
                    std::fs::write(&temp, &bytes).expect("write staged bytes");
                    let already_present = model.contains_key(&sha256);
                    let current_bytes: u64 = model.values().map(|(s, _)| *s).sum();
                    let exceeds_quota = !already_present && current_bytes + size > quota;

                    let res = store.commit_blob_with_outcome(
                        &temp,
                        &sha256,
                        "application/octet-stream",
                        size,
                        owner,
                        quota,
                    );
                    if exceeds_quota {
                        prop_assert!(
                            matches!(res, Err(StorageError::QuotaExceeded { .. })),
                            "expected QuotaExceeded, got {res:?}"
                        );
                    } else {
                        let outcome = res.expect("commit within quota succeeds");
                        prop_assert_eq!(outcome.created, !already_present);
                        model
                            .entry(sha256.clone())
                            .or_insert_with(|| (size, BTreeSet::new()))
                            .1
                            .insert(owner.clone());
                    }
                } else {
                    let res = store
                        .delete_owner(&sha256, owner)
                        .expect("delete_owner succeeds");
                    match model.get_mut(&sha256) {
                        None => prop_assert!(
                            matches!(res, DeleteOutcome::NotFound),
                            "expected NotFound, got {:?}",
                            res
                        ),
                        Some((_, set)) if !set.contains(owner) => {
                            prop_assert!(
                                matches!(res, DeleteOutcome::NotOwner),
                                "expected NotOwner, got {:?}",
                                res
                            );
                        }
                        Some((_, set)) => {
                            set.remove(owner);
                            if set.is_empty() {
                                prop_assert!(
                                    matches!(res, DeleteOutcome::BlobDeleted),
                                    "expected BlobDeleted, got {:?}",
                                    res
                                );
                                model.remove(&sha256);
                            } else {
                                let expected_remaining = set.len() as u64;
                                prop_assert!(
                                    matches!(
                                        res,
                                        DeleteOutcome::RefRemoved { remaining_owners }
                                            if remaining_owners == expected_remaining
                                    ),
                                    "expected RefRemoved({}), got {:?}",
                                    expected_remaining,
                                    res
                                );
                            }
                        }
                    }
                }

                // Storage stats & disk presence must match ground truth after every step.
                let stats = store.stats().expect("stats");
                let expected_bytes: u64 = model.values().map(|(s, _)| *s).sum();
                prop_assert_eq!(stats.blob_count, model.len() as u64);
                prop_assert_eq!(stats.total_bytes, expected_bytes);
                prop_assert!(stats.total_bytes <= quota);
                for sha in model.keys() {
                    prop_assert!(store.blob_path(sha).exists());
                }
            }
        }
    }
}
