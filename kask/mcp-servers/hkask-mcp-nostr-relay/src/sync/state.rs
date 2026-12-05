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
    /// Limit for the next backfill query. A full page whose oldest timestamp
    /// equals the cursor has not escaped that timestamp's boundary set, so the
    /// next query asks for enough events to get past it. Zero means "use the
    /// caller's normal per-sync limit".
    #[serde(default)]
    pub(super) next_page_limit: usize,
}

/// The observed shape of one backfill page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BackfillPage {
    pub(super) count: usize,
    pub(super) oldest: Option<u64>,
    pub(super) requested_limit: usize,
    /// False when a relay answered with events newer than the `until` cursor,
    /// which means it did not honor the page boundary.
    pub(super) filter_respected: bool,
}

impl AuthorSyncState {
    /// Advance this author's cursor after one backfill page.
    ///
    /// A short (or empty) page means the relay has no older events, but only
    /// when every configured relay was queried and the relay honored the
    /// requested boundary. A full page resumes at the oldest returned
    /// timestamp (inclusive), never one second earlier: stepping back could
    /// skip unfetched events that share that timestamp. Re-fetching a boundary
    /// page is idempotent; skipping is not.
    ///
    /// When a full page contains only events at the current cursor, the next
    /// query must be allowed to return more than the normal page limit or it
    /// would fetch the same boundary set forever. `next_page_limit` grows for
    /// that case and resets once the cursor reaches an older timestamp.
    pub(super) fn advance_backfill(
        &mut self,
        previous_cursor: Option<u64>,
        page: BackfillPage,
        max_events_per_sync: usize,
        all_relays_connected: bool,
    ) {
        let page_respects_cursor = page.filter_respected;
        if page.count < page.requested_limit {
            if page_respects_cursor {
                if let Some(oldest) = page.oldest {
                    self.clamp_oldest(oldest);
                }
                if all_relays_connected {
                    self.complete = true;
                    self.next_page_limit = 0;
                }
            }
            return;
        }

        self.complete = false;
        if page_respects_cursor {
            if let Some(oldest) = page.oldest {
                self.clamp_oldest(oldest);
            }
        }
        let reached_older_timestamp = page_respects_cursor
            && match (previous_cursor, page.oldest) {
                (None, Some(_)) => true,
                (Some(cursor), Some(oldest)) => oldest < cursor,
                _ => false,
            };
        self.next_page_limit = if reached_older_timestamp {
            max_events_per_sync
        } else {
            page.requested_limit
                .saturating_mul(2)
                .max(page.requested_limit.saturating_add(1))
        };
    }

    /// The cursor only ever moves backward. A relay that replays recent valid
    /// events must not be able to move the backfill frontier past older history.
    fn clamp_oldest(&mut self, oldest: u64) {
        self.oldest_fetched = Some(match self.oldest_fetched {
            Some(existing) => existing.min(oldest),
            None => oldest,
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_same_timestamp_page_expands_the_next_limit_without_moving_forward() {
        let mut state = AuthorSyncState {
            oldest_fetched: Some(100),
            complete: false,
            next_page_limit: 2,
        };
        state.advance_backfill(
            Some(100),
            BackfillPage {
                count: 2,
                oldest: Some(100),
                requested_limit: 2,
                filter_respected: true,
            },
            2,
            true,
        );
        assert_eq!(state.oldest_fetched, Some(100));
        assert_eq!(state.next_page_limit, 4);
        assert!(!state.complete);
    }

    #[test]
    fn replayed_newer_events_cannot_move_the_cursor_or_complete_backfill() {
        let mut state = AuthorSyncState {
            oldest_fetched: Some(100),
            complete: false,
            next_page_limit: 2,
        };
        state.advance_backfill(
            Some(100),
            BackfillPage {
                count: 1,
                oldest: Some(200),
                requested_limit: 2,
                filter_respected: false,
            },
            2,
            true,
        );
        assert_eq!(state.oldest_fetched, Some(100));
        assert!(!state.complete);
    }

    #[test]
    fn short_page_completes_only_when_every_relay_was_queried() {
        let page = BackfillPage {
            count: 1,
            oldest: Some(100),
            requested_limit: 2,
            filter_respected: true,
        };
        let mut partial = AuthorSyncState::default();
        partial.advance_backfill(None, page, 2, false);
        assert_eq!(partial.oldest_fetched, Some(100));
        assert!(!partial.complete);

        let mut complete = AuthorSyncState::default();
        complete.advance_backfill(None, page, 2, true);
        assert_eq!(complete.oldest_fetched, Some(100));
        assert!(complete.complete);
        assert_eq!(complete.next_page_limit, 0);
    }
}
