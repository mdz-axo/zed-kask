//! Per-author backfill cursors, persisted between syncs.
//!
//! A sync page can be truncated, so the cursor must survive a restart:
//! without it, a first sync that hit the per-author limit would switch to
//! incremental mode and never fetch the older history.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// File under the relay's store directory holding per-author backfill cursors.
pub const SYNC_STATE_FILE: &str = "sync-state.json";

static SYNC_STATE_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Per-author backfill progress, persisted between syncs so a truncated first
/// sync resumes paging backward instead of silently switching to incremental
/// mode and never fetching the older history.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncState {
    #[serde(default)]
    pub authors: BTreeMap<String, AuthorSyncState>,
}

/// One author's backfill cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorSyncState {
    /// Oldest `created_at` fetched so far. The next backfill page asks for
    /// events at or before this timestamp (`until`).
    #[serde(default)]
    pub oldest_fetched: Option<u64>,
    /// True once a backfill page returned fewer than the per-sync limit (or no
    /// events at all), meaning the relay has no older history.
    #[serde(default)]
    pub complete: bool,
}

impl AuthorSyncState {
    /// Advance this author's cursor after one backfill page.
    ///
    /// A short (or empty) page means the relay has no older events. A full
    /// page resumes from its oldest event; because `until` is inclusive and
    /// timestamps have one-second resolution, a page that only re-returns the
    /// boundary timestamp steps back one second to make progress.
    pub(super) fn advance_backfill(
        &mut self,
        previous_cursor: Option<u64>,
        page_count: usize,
        page_oldest: Option<u64>,
        max_events_per_sync: usize,
    ) {
        if page_count < max_events_per_sync {
            self.complete = true;
            if let Some(oldest) = page_oldest {
                self.oldest_fetched = Some(oldest);
            }
            return;
        }
        let oldest = page_oldest.unwrap_or(0);
        let next_cursor = match previous_cursor {
            Some(cursor) if oldest >= cursor => cursor.checked_sub(1),
            _ => Some(oldest),
        };
        match next_cursor {
            Some(next) => {
                self.oldest_fetched = Some(next);
                self.complete = false;
            }
            None => {
                // Cursor was 0 and the page made no progress: there is no
                // earlier timestamp to ask for.
                self.complete = true;
            }
        }
    }
}

/// Where the per-author backfill state lives for a store directory.
pub fn state_path(store_path: &Path) -> PathBuf {
    store_path.join(SYNC_STATE_FILE)
}

impl SyncState {
    pub(super) fn load(path: &Path) -> Self {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "sync state unreadable; starting fresh");
                return Self::default();
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(state) => state,
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "sync state corrupt; starting fresh");
                Self::default()
            }
        }
    }

    pub(super) fn save(&self, path: &Path) -> std::io::Result<()> {
        let data = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension(format!(
            "json.{}.{}.tmp",
            std::process::id(),
            SYNC_STATE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        if cfg!(windows) {
            // `std::fs::rename` does not replace an existing destination on
            // Windows; copy over it instead (the state file is small, and a
            // torn read is treated as a fresh backfill, never as authority).
            std::fs::copy(&tmp, path)?;
            std::fs::remove_file(&tmp)?;
            Ok(())
        } else {
            std::fs::rename(&tmp, path)
        }
    }
}
