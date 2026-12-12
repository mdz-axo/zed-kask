//! Per-author, per-relay backfill cursors, persisted between syncs.
//!
//! A sync page can be truncated, so the cursor must survive a restart:
//! without it, a first sync that hit the per-author limit would switch to
//! incremental mode and never fetch the older history. Relays have different
//! histories and result caps, so each relay gets its own cursor; a merged
//! cursor would skip one relay's middle history behind another's newer page.

use std::collections::{BTreeMap, BTreeSet};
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

/// One author's aggregate backfill progress plus the per-relay cursors that
/// produce it. The aggregate fields are kept for the tool/reporting surface;
/// `relays` is authoritative.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorSyncState {
    /// Oldest `created_at` fetched across the current relays.
    #[serde(default)]
    pub oldest_fetched: Option<u64>,
    /// True only when every configured relay has completed its own backfill.
    #[serde(default)]
    pub complete: bool,
    /// True when a relay's result cap prevents safe pagination. The cursor
    /// stops instead of skipping events it cannot retrieve.
    #[serde(default)]
    pub stalled: bool,
    /// Largest next-page limit among the current relays' cursors.
    #[serde(default)]
    pub(super) next_page_limit: usize,
    /// Independent cursor per relay URL. Legacy state files have no entries
    /// here and are safely rebuilt by re-fetching (idempotent), never by
    /// applying a merged cursor to a relay it did not come from.
    #[serde(default)]
    pub relays: BTreeMap<String, BackfillCursor>,
}

/// One relay's backfill cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackfillCursor {
    /// Oldest `created_at` fetched so far from this relay. The next backfill
    /// page asks for events at or before this timestamp (`until`).
    #[serde(default)]
    pub oldest_fetched: Option<u64>,
    /// True once this relay returned a page shorter than the requested limit
    /// (or no events at all), meaning it has no older history.
    #[serde(default)]
    pub complete: bool,
    /// True when a server-side result cap makes the remaining boundary
    /// events unreachable; the cursor stops rather than skipping them.
    #[serde(default)]
    pub stalled: bool,
    /// Limit for the next backfill query. A full page whose oldest timestamp
    /// equals the cursor has not escaped that timestamp's boundary set, so the
    /// next query asks for more events, bounded by the caller's configured
    /// per-sync ceiling. Zero means "use the caller's normal per-sync limit".
    #[serde(default)]
    pub(super) next_page_limit: usize,
    /// Newest event timestamp successfully fetched from this relay. The
    /// incremental `since` cursor is per relay: a relay returning from an
    /// outage must not start at another relay's newer archive position.
    #[serde(default)]
    pub last_success_at: Option<u64>,
}

impl BackfillCursor {
    /// Record a successful fetch's newest event timestamp. An empty fetch
    /// leaves the cursor unchanged, so the same window is re-read (safe:
    /// admission is idempotent) rather than skipped.
    pub(super) fn record_success(&mut self, newest_event: Option<u64>) {
        if let Some(ts) = newest_event {
            self.last_success_at = Some(self.last_success_at.map_or(ts, |current| current.max(ts)));
        }
    }
}

/// The observed shape of one relay's backfill page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BackfillPage {
    pub(super) count: usize,
    pub(super) oldest: Option<u64>,
    pub(super) requested_limit: usize,
    /// False when a relay answered with events newer than the `until` cursor,
    /// which means it did not honor the page boundary.
    pub(super) filter_respected: bool,
    /// NIP-45 COUNT of matching events, when the relay answered it. This is
    /// what distinguishes a true short page from a server-side result cap.
    pub(super) total: Option<usize>,
}

impl AuthorSyncState {
    /// Mutable cursor for one relay, created on first use.
    pub(super) fn cursor_for(&mut self, relay: &str) -> &mut BackfillCursor {
        self.relays.entry(relay.to_string()).or_default()
    }

    /// Recompute the aggregate view after this run's relay pages.
    ///
    /// `all_relays_connected` gates completion even when a relay's prior
    /// cursor says complete: a configured relay that could not be queried this
    /// run must not let the author silently switch to incremental mode.
    pub(super) fn refresh_aggregate(
        &mut self,
        current_relays: &BTreeSet<String>,
        all_relays_connected: bool,
    ) {
        let mut complete = all_relays_connected && !current_relays.is_empty();
        let mut stalled = false;
        let mut oldest = None;
        let mut next_page_limit = 0usize;
        for relay in current_relays {
            match self.relays.get(relay) {
                Some(cursor) => {
                    complete &= cursor.complete;
                    stalled |= cursor.stalled;
                    if let Some(ts) = cursor.oldest_fetched {
                        oldest = Some(oldest.map_or(ts, |current: u64| current.min(ts)));
                    }
                    next_page_limit = next_page_limit.max(cursor.next_page_limit);
                }
                None => complete = false,
            }
        }
        self.complete = complete && !stalled;
        self.stalled = stalled;
        self.oldest_fetched = oldest;
        self.next_page_limit = next_page_limit;
    }
}

impl BackfillCursor {
    /// Advance this relay's cursor after one backfill page.
    ///
    /// A short (or empty) page means the relay has no older events, provided
    /// the relay honored the requested boundary. A full page resumes at the
    /// oldest returned timestamp (inclusive), never one second earlier:
    /// stepping back could skip unfetched events that share that timestamp.
    /// Re-fetching a boundary page is idempotent; skipping is not.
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
    ) {
        let reached_older_timestamp = page.filter_respected
            && match (previous_cursor, page.oldest) {
                (None, Some(_)) => true,
                (Some(cursor), Some(oldest)) => oldest < cursor,
                _ => false,
            };
        if page.filter_respected
            && let Some(total) = page.total
        {
            if page.count >= total {
                if let Some(oldest) = page.oldest {
                    self.clamp_oldest(oldest);
                }
                self.complete = true;
                self.stalled = false;
                self.next_page_limit = 0;
                return;
            }
            // COUNT proves there are more matching events than the relay
            // returned. A page that reaches an older timestamp can make
            // progress; only a page stuck at the same boundary with a limit
            // that already covered the total is an unreachable cap.
            self.complete = false;
            if reached_older_timestamp {
                if let Some(oldest) = page.oldest {
                    self.clamp_oldest(oldest);
                }
            } else if page.requested_limit >= total || page.requested_limit >= max_events_per_sync {
                // Either the request already covered the relay-reported
                // total, or the configured ceiling prevents covering it:
                // the remaining boundary events are unreachable.
                self.stalled = true;
                self.next_page_limit = 0;
                return;
            }
            self.stalled = false;
            // The relay-reported total is not a page bound: clamp to the
            // configured ceiling so a huge COUNT cannot request an author's
            // entire history in one query.
            self.next_page_limit = max_events_per_sync;
            return;
        }
        if page.count < page.requested_limit {
            if page.filter_respected {
                if let Some(oldest) = page.oldest {
                    self.clamp_oldest(oldest);
                }
                self.complete = true;
                self.stalled = false;
                self.next_page_limit = 0;
            }
            return;
        }

        self.complete = false;
        self.stalled = false;
        if page.filter_respected {
            if let Some(oldest) = page.oldest {
                self.clamp_oldest(oldest);
            }
        }
        self.next_page_limit = if reached_older_timestamp {
            max_events_per_sync
        } else if page.requested_limit >= max_events_per_sync {
            // The boundary set is larger than the configured page ceiling.
            // Growing the request is not permitted, so the remaining events
            // are unreachable: stop and surface the stall rather than
            // re-fetching the same page forever.
            self.stalled = true;
            0
        } else {
            // Same-timestamp boundary growth is bounded by the configured
            // page ceiling too; an unbounded doubling removes the page bound.
            page.requested_limit
                .saturating_mul(2)
                .max(page.requested_limit.saturating_add(1))
                .min(max_events_per_sync)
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
    fn full_same_timestamp_page_grows_to_the_ceiling_then_stalls() {
        let mut cursor = BackfillCursor {
            oldest_fetched: Some(100),
            complete: false,
            stalled: false,
            next_page_limit: 2,
            last_success_at: None,
        };
        cursor.advance_backfill(
            Some(100),
            BackfillPage {
                count: 2,
                oldest: Some(100),
                requested_limit: 2,
                filter_respected: true,
                total: None,
            },
            4,
        );
        assert_eq!(cursor.oldest_fetched, Some(100));
        assert_eq!(
            cursor.next_page_limit, 4,
            "same-timestamp growth is clamped to the configured page ceiling"
        );
        assert!(!cursor.stalled);
        assert!(!cursor.complete);

        // At the ceiling the boundary set cannot be escaped: stop and
        // surface the stall instead of re-fetching the same page forever.
        cursor.advance_backfill(
            Some(100),
            BackfillPage {
                count: 4,
                oldest: Some(100),
                requested_limit: 4,
                filter_respected: true,
                total: None,
            },
            4,
        );
        assert_eq!(cursor.next_page_limit, 0);
        assert!(cursor.stalled);
        assert!(!cursor.complete);
    }

    #[test]
    fn replayed_newer_events_cannot_move_the_cursor_or_complete_backfill() {
        let mut cursor = BackfillCursor {
            oldest_fetched: Some(100),
            complete: false,
            stalled: false,
            next_page_limit: 2,
            last_success_at: None,
        };
        cursor.advance_backfill(
            Some(100),
            BackfillPage {
                count: 1,
                oldest: Some(200),
                requested_limit: 2,
                filter_respected: false,
                total: None,
            },
            2,
        );
        assert_eq!(cursor.oldest_fetched, Some(100));
        assert!(!cursor.complete);
    }

    #[test]
    fn short_page_completes_only_after_the_relay_was_queried() {
        let page = BackfillPage {
            count: 1,
            oldest: Some(100),
            requested_limit: 2,
            filter_respected: true,
            total: None,
        };
        let mut cursor = BackfillCursor::default();
        cursor.advance_backfill(None, page, 2);
        assert_eq!(cursor.oldest_fetched, Some(100));
        assert!(cursor.complete);
        assert_eq!(cursor.next_page_limit, 0);
    }

    #[test]
    fn aggregate_completion_requires_every_current_relay() {
        let relays: BTreeSet<String> =
            ["wss://a.example".to_string(), "wss://b.example".to_string()]
                .into_iter()
                .collect();
        let mut author = AuthorSyncState::default();
        author.cursor_for("wss://a.example").complete = true;
        author.cursor_for("wss://b.example").complete = true;
        author.refresh_aggregate(&relays, true);
        assert!(author.complete);

        author.refresh_aggregate(&relays, false);
        assert!(!author.complete);

        author.cursor_for("wss://b.example").complete = false;
        author.refresh_aggregate(&relays, true);
        assert!(!author.complete);
    }

    #[test]
    fn count_exposing_a_relay_cap_stalls_instead_of_skipping_the_boundary() {
        let mut cursor = BackfillCursor {
            oldest_fetched: Some(100),
            complete: false,
            stalled: false,
            next_page_limit: 5,
            last_success_at: None,
        };
        cursor.advance_backfill(
            Some(100),
            BackfillPage {
                count: 2,
                oldest: Some(100),
                requested_limit: 5,
                filter_respected: true,
                total: Some(5),
            },
            2,
        );
        assert!(cursor.stalled);
        assert!(!cursor.complete);
        assert_eq!(cursor.oldest_fetched, Some(100));
    }

    #[test]
    fn count_proving_the_whole_boundary_was_fetched_completes_it() {
        let mut cursor = BackfillCursor::default();
        cursor.advance_backfill(
            None,
            BackfillPage {
                count: 2,
                oldest: Some(100),
                requested_limit: 5,
                filter_respected: true,
                total: Some(2),
            },
            2,
        );
        assert!(cursor.complete);
        assert!(!cursor.stalled);
        assert_eq!(cursor.next_page_limit, 0);
    }
}
