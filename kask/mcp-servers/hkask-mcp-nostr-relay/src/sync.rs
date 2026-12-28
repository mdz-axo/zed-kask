//! Fill the archive from public relays.
//!
//! `LocalRelay::sync_with` cannot do this: it fetches into a client that has
//! no handle on the relay's store, so nothing is saved. A client that does
//! share the store saves everything it receives and skips the admission
//! rule. So sync here is three explicit steps: fetch into a client with no
//! handle on the store, admit each event through the one [`Gate`], and store
//! the admitted ones with `LocalRelay::add_event`, which verifies the event's
//! id and signature first.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use futures::future::join_all;
use hkask_mcp_server::nostr_transport::GuardedWebsocketTransport;
use nostr_lmdb::NostrLmdb;
use nostr_sdk::prelude::*;
use serde::Serialize;

mod state;

use state::BackfillPage;
pub use state::{AuthorSyncState, SyncState, state_path};

use crate::admission::{Gate, PATH_SYNC};

/// How long to wait for the relays to connect.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait for the stored events.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(30);
/// The most events one sync asks for per author filter.
pub const MAX_EVENTS_PER_SYNC: usize = 5_000;
/// Upper bound for the optional NIP-45 COUNT used to distinguish a genuine
/// short page from a relay's server-side result cap.
const COUNT_TIMEOUT: Duration = Duration::from_secs(5);
/// Overlap window subtracted from an author's newest archived timestamp during
/// incremental sync, absorbing minor clock skew and delayed relay propagation.
pub const SYNC_OVERLAP_SECS: u64 = 300;
/// Hard bound on incremental follow-up rounds. A relay that keeps returning
/// full pages must not keep a sync running forever.
const MAX_INCREMENTAL_FOLLOWUP_ROUNDS: u32 = 100;
/// Wall-clock budget for the incremental follow-up phase.
const MAX_INCREMENTAL_FOLLOWUP_BUDGET: Duration = Duration::from_secs(600);
/// How one author is synced this run.
#[derive(Debug, Clone, Copy)]
enum AuthorSyncMode {
    /// Backfill complete: fetch only events newer than the newest archived
    /// event (minus [`SYNC_OVERLAP_SECS`]).
    Incremental,
    /// Backfill incomplete: fetch the page at or before `cursor` (or the
    /// newest page when `cursor` is `None`) with `page_limit`.
    Backfill {
        cursor: Option<u64>,
        page_limit: usize,
    },
}

impl AuthorSyncMode {
    fn filter_for(
        self,
        author: PublicKey,
        since: Option<u64>,
        max_events_per_sync: usize,
    ) -> Filter {
        match self {
            AuthorSyncMode::Incremental => {
                let ts = since.unwrap_or(0);
                Filter::new()
                    .author(author)
                    .since(Timestamp::from(ts.saturating_sub(SYNC_OVERLAP_SECS)))
                    .limit(max_events_per_sync)
            }
            AuthorSyncMode::Backfill { cursor, page_limit } => {
                let filter = Filter::new().author(author).limit(page_limit);
                match cursor {
                    Some(ts) => filter.until(Timestamp::from(ts)),
                    None => filter,
                }
            }
        }
    }
}

/// Per-author shape of the events one fetch returned.
#[derive(Debug, Clone, Copy)]
struct PageStat {
    count: usize,
    oldest: Option<u64>,
    filter_respected: bool,
    total: Option<usize>,
}

/// Accumulates one sync run's fetched events, per-relay page shapes, and
/// per-relay newest-event timestamps. Follow-up incremental pages feed the
/// same accumulator so the cursor and report see the whole run.
struct SyncAccumulator<'a> {
    gate: &'a Gate,
    modes: &'a BTreeMap<String, BTreeMap<PublicKey, AuthorSyncMode>>,
    events: BTreeSet<Event>,
    event_relays: BTreeMap<EventId, BTreeSet<String>>,
    pages: BTreeMap<String, BTreeMap<PublicKey, PageStat>>,
    fetched_relays: BTreeSet<String>,
    max_seen: BTreeMap<(String, PublicKey), u64>,
    report: &'a mut SyncReport,
}

/// Why one relay's fetch produced no events for the sync. Carried per
/// relay so the other relays' pages still advance their own cursors.
#[derive(Debug, thiserror::Error)]
pub enum RelayFetchError {
    #[error("{0}")]
    Fetch(#[from] nostr_sdk::error::Error),
}

impl SyncAccumulator<'_> {
    fn absorb(
        &mut self,
        url: RelayUrl,
        result: Result<BTreeSet<Event>, RelayFetchError>,
        counts: BTreeMap<PublicKey, usize>,
        round_counts: &mut BTreeMap<(String, PublicKey), usize>,
    ) {
        let relay_key = url.to_string();
        match result {
            Ok(relay_events) => {
                self.fetched_relays.insert(relay_key.clone());
                let relay_pages = self.pages.entry(relay_key.clone()).or_default();
                for event in &relay_events {
                    if !self.gate.authors().contains(&event.pubkey) {
                        continue;
                    }
                    let page = relay_pages.entry(event.pubkey).or_default();
                    let ts = event.created_at.as_secs();
                    if let Some(AuthorSyncMode::Backfill {
                        cursor: Some(until),
                        ..
                    }) = self
                        .modes
                        .get(&relay_key)
                        .and_then(|relay_modes| relay_modes.get(&event.pubkey))
                    {
                        if ts > *until {
                            // The relay ignored the page boundary. Its newer
                            // events are still admitted below, but they are not
                            // evidence that the older history was exhausted.
                            page.filter_respected = false;
                            continue;
                        }
                    }
                    page.count += 1;
                    page.oldest = Some(page.oldest.map_or(ts, |oldest| oldest.min(ts)));
                    *round_counts
                        .entry((relay_key.clone(), event.pubkey))
                        .or_default() += 1;
                    let seen = self
                        .max_seen
                        .entry((relay_key.clone(), event.pubkey))
                        .or_insert(0);
                    *seen = (*seen).max(ts);
                }
                for (author, total) in counts {
                    relay_pages.entry(author).or_default().total = Some(total);
                }
                for event in &relay_events {
                    self.event_relays
                        .entry(event.id)
                        .or_default()
                        .insert(relay_key.clone());
                }
                self.events.extend(relay_events);
            }
            Err(error) => {
                self.report
                    .relays
                    .insert(relay_key, format!("fetch failed: {error}"));
            }
        }
    }
}

impl Default for PageStat {
    fn default() -> Self {
        Self {
            count: 0,
            oldest: None,
            filter_respected: true,
            total: None,
        }
    }
}

/// Knobs for one sync run.
#[derive(Debug, Clone, Copy)]
pub struct SyncOptions {
    pub timeouts: Timeouts,
    /// The most events one author page asks for.
    pub max_events_per_sync: usize,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self {
            timeouts: Timeouts::default(),
            max_events_per_sync: MAX_EVENTS_PER_SYNC,
        }
    }
}

/// Why a sync could not run at all.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("the author allowlist is empty, so there is nothing to sync")]
    NoAuthors,
    #[error("no sync relay is configured")]
    NoRelays,
    #[error("no sync relay could be reached: {0}")]
    NoRelayReachable(String),
    #[error("fetching events failed: {0}")]
    Fetch(String),
}

/// What one sync did.
#[derive(Debug, Default, Serialize)]
pub struct SyncReport {
    /// Each relay asked, and `connected` or the reason it was not used.
    pub relays: BTreeMap<String, String>,
    /// Events the relays returned.
    pub fetched: usize,
    /// Events the admission rule accepted.
    pub admitted: usize,
    /// Events the admission rule refused.
    pub refused: usize,
    /// Admitted events that were new to the archive.
    pub stored: usize,
    /// Admitted events the archive did not store (already present, replaced
    /// by a newer version, deleted, or expired).
    pub not_stored: usize,
    /// Events that failed id or signature verification.
    pub invalid: usize,
    /// True when any author remains in backfill after this run; older events may
    /// remain on the relays.
    pub truncated: bool,
    /// Allowlisted authors whose backfill is complete, synced incrementally
    /// using a `since` cursor derived from their newest already-archived event
    /// (minus [`SYNC_OVERLAP_SECS`]).
    pub incremental_authors: usize,
    /// Allowlisted authors still backfilling (including those with no archived
    /// events yet), synced by paging backward with `until`.
    pub backfill_authors: usize,
    /// Allowlisted authors whose relay result cap prevents safe backfill
    /// completion. They are never silently treated as fully synced.
    pub stalled_authors: usize,
    /// Allowlisted authors whose archived-newest lookup failed this run.
    /// Their `since` fell back to the persisted cursor, so the archive was
    /// not consulted for them — never read as "no archived events".
    pub unreadable_archive_authors: usize,
    /// `Some(reason)` when the per-author cursor file could not be written;
    /// the next run re-fetches the current page (storing is idempotent).
    pub state_persist_failed: Option<String>,
}

/// How long one sync waits on the network.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// For the relays to connect.
    pub connect: Duration,
    /// For the connected relays to return their stored events.
    pub fetch: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: CONNECT_TIMEOUT,
            fetch: FETCH_TIMEOUT,
        }
    }
}

/// Fetch the allowlisted authors' events from `relays` and store the
/// admitted ones through `relay`.
///
/// `store_path` is the relay's store directory; per-author backfill cursors
/// are persisted in [`SYNC_STATE_FILE`] there so a truncated backfill resumes
/// where it stopped on the next run.
pub async fn run(
    relay: &LocalRelay,
    store: &NostrLmdb,
    gate: &Gate,
    relays: &[RelayUrl],
    store_path: &Path,
) -> Result<SyncReport, SyncError> {
    run_with(relay, store, gate, relays, store_path, Timeouts::default()).await
}

/// [`run`] with explicit timeouts.
pub async fn run_with(
    relay: &LocalRelay,
    store: &NostrLmdb,
    gate: &Gate,
    relays: &[RelayUrl],
    store_path: &Path,
    timeouts: Timeouts,
) -> Result<SyncReport, SyncError> {
    run_with_options(
        relay,
        store,
        gate,
        relays,
        store_path,
        SyncOptions {
            timeouts,
            ..SyncOptions::default()
        },
    )
    .await
}

/// [`run`] with explicit timeouts and per-author page size.
pub async fn run_with_options(
    relay: &LocalRelay,
    store: &NostrLmdb,
    gate: &Gate,
    relays: &[RelayUrl],
    store_path: &Path,
    options: SyncOptions,
) -> Result<SyncReport, SyncError> {
    let timeouts = options.timeouts;
    if gate.authors().is_empty() {
        return Err(SyncError::NoAuthors);
    }
    if relays.is_empty() {
        return Err(SyncError::NoRelays);
    }
    if options.max_events_per_sync == 0 {
        return Err(SyncError::Fetch(
            "max_events_per_sync must be at least one".to_string(),
        ));
    }

    let mut report = SyncReport::default();

    // No `.database(...)`: this client must not write to the archive. The
    // transport resolves once, refuses any non-public answer, and dials only
    // the addresses it validated.
    let client = Client::builder()
        .websocket_transport(GuardedWebsocketTransport::system(false))
        .build();
    let mut added = 0usize;
    for url in relays {
        match client.add_relay(url.clone()).await {
            Ok(_) => added += 1,
            Err(error) => {
                report
                    .relays
                    .insert(url.to_string(), format!("not added: {error}"));
            }
        }
    }
    if added == 0 {
        client.shutdown().await;
        let detail = report
            .relays
            .iter()
            .map(|(url, state)| format!("{url} {state}"))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(SyncError::NoRelayReachable(detail));
    }
    let connected = client.try_connect().timeout(timeouts.connect).await;
    for url in connected.success.keys() {
        report
            .relays
            .insert(url.to_string(), "connected".to_string());
    }
    for (url, reason) in &connected.failed {
        report
            .relays
            .insert(url.to_string(), format!("unreachable: {reason}"));
    }
    if connected.success.is_empty() {
        client.shutdown().await;
        let detail = report
            .relays
            .iter()
            .map(|(url, state)| format!("{url} {state}"))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(SyncError::NoRelayReachable(detail));
    }

    // Ask only the relays that connected. A fetch addressed to the whole pool
    // also waits on the ones that did not, for the full fetch limit (observed
    // live: one relay of three answered at once and the sync still took 40
    // seconds). Each relay gets its own cursor and page shape: a single merged
    // cursor can skip one relay's middle history behind another's newer page.
    let all_relays_connected = added == relays.len()
        && connected.success.len() == relays.len()
        && connected.failed.is_empty();
    let current_relay_keys: BTreeSet<String> = relays.iter().map(ToString::to_string).collect();

    // Build per-author, per-relay filters. An author whose backfill is complete
    // on a relay syncs incrementally there; an incomplete author pages backward
    // with `until` from that relay's persisted cursor. The filter limits what is
    // transferred. It is not the control: a relay can answer with anything, so
    // every event goes through the gate below.
    let state_file = state_path(store_path);
    let mut sync_state = SyncState::load(&state_file);
    let mut modes: BTreeMap<String, BTreeMap<PublicKey, AuthorSyncMode>> = BTreeMap::new();
    let mut filters_by_relay: BTreeMap<String, Vec<Filter>> = connected
        .success
        .keys()
        .map(|url| (url.to_string(), Vec::with_capacity(gate.authors().len())))
        .collect();
    let mut count_filters_by_relay: BTreeMap<String, Vec<(PublicKey, Filter)>> = BTreeMap::new();
    let mut since_by_relay_author: BTreeMap<(String, PublicKey), Option<u64>> = BTreeMap::new();
    for &author in gate.authors() {
        // Only Ok may mean "no archived events": a failed read falls back to
        // the persisted cursor (the resume authority) and is counted, so the
        // report never presents an unreadable archive as an empty one.
        let newest = match store.query(Filter::new().author(author).limit(1)).await {
            Ok(events) => events.first().map(|event| event.created_at.as_secs()),
            Err(error) => {
                tracing::warn!(
                    author = %author,
                    %error,
                    "archive query failed; syncing from the persisted cursor"
                );
                report.unreadable_archive_authors += 1;
                None
            }
        };
        let entry = sync_state.authors.entry(author.to_hex()).or_default();
        let mut author_all_complete = true;
        for url in connected.success.keys() {
            let relay_key = url.to_string();
            let cursor = entry.cursor_for(&relay_key);
            // Zero means "use the configured per-sync limit". A legacy state file
            // may carry a larger value from the former unbounded growth, so
            // clamp at the point of use too — the first post-upgrade sync
            // must not issue the unbounded request the clamp prevents.
            let page_limit = if cursor.next_page_limit == 0 {
                options.max_events_per_sync
            } else {
                cursor.next_page_limit.min(options.max_events_per_sync)
            };
            // Incremental `since` is per relay: a relay returning from an
            // outage must not start at another relay's newer archive
            // position. Legacy state without a per-relay success cursor
            // falls back to the archive-wide newest.
            let since = cursor.last_success_at.or(newest);
            since_by_relay_author.insert((relay_key.clone(), author), since);
            let mode = if cursor.complete {
                match newest {
                    Some(_) => AuthorSyncMode::Incremental,
                    None => {
                        // This relay completed, but the archive holds nothing
                        // (e.g. every event was deleted). Re-run a full backfill.
                        AuthorSyncMode::Backfill {
                            cursor: None,
                            page_limit,
                        }
                    }
                }
            } else {
                AuthorSyncMode::Backfill {
                    cursor: cursor.oldest_fetched,
                    page_limit,
                }
            };
            if !matches!(mode, AuthorSyncMode::Incremental) || cursor.stalled {
                author_all_complete = false;
            }
            modes
                .entry(relay_key.clone())
                .or_default()
                .insert(author, mode);
            if let AuthorSyncMode::Backfill { cursor, .. } = mode {
                let count_filter = Filter::new().author(author);
                let count_filter = match cursor {
                    Some(ts) => count_filter.until(Timestamp::from(ts)),
                    None => count_filter,
                };
                count_filters_by_relay
                    .entry(relay_key.clone())
                    .or_default()
                    .push((author, count_filter));
            }
            filters_by_relay
                .entry(relay_key.clone())
                .or_default()
                .push(mode.filter_for(author, since, options.max_events_per_sync));
        }
        if all_relays_connected && author_all_complete {
            report.incremental_authors += 1;
        } else {
            report.backfill_authors += 1;
        }
    }

    let mut targets: Vec<(RelayUrl, Vec<Filter>)> = connected
        .success
        .keys()
        .filter_map(|url| {
            let filters = filters_by_relay
                .remove(&url.to_string())
                .unwrap_or_default();
            (!filters.is_empty()).then(|| (url.clone(), filters))
        })
        .collect();
    if targets.is_empty() {
        client.shutdown().await;
        for &author in gate.authors() {
            let entry = sync_state.authors.entry(author.to_hex()).or_default();
            entry.refresh_aggregate(&current_relay_keys, all_relays_connected);
        }
        report.stalled_authors = gate
            .authors()
            .iter()
            .filter(|author| {
                sync_state
                    .authors
                    .get(&author.to_hex())
                    .is_some_and(|entry| entry.stalled)
            })
            .count();
        report.truncated = true;
        if let Err(err) = sync_state.save(&state_file) {
            tracing::warn!(path = %state_file.display(), %err, "failed to persist sync state");
            report.state_persist_failed = Some(err.to_string());
        }
        return Ok(report);
    }
    // Fetch each relay separately so its page shape can advance its own
    // cursor. `join_all` keeps the requests concurrent; each `fetch_events`
    // retains its own bounded event buffer. The optional NIP-45 COUNT is the
    // discriminator between a real short page and a relay's result cap.
    let fetch_results = join_all(targets.drain(..).map(|(url, filters)| {
        let client = &client;
        let count_filters = count_filters_by_relay
            .remove(&url.to_string())
            .unwrap_or_default();
        async move {
            let result = client
                .fetch_events(vec![(url.clone(), filters)])
                .timeout(timeouts.fetch)
                .await
                .map_err(RelayFetchError::Fetch);
            let mut counts = BTreeMap::new();
            if result.is_ok()
                && let Ok(Some(relay)) = client.relay(url.clone()).await
            {
                let count_results = join_all(count_filters.into_iter().map(|(author, filter)| {
                    let relay = &relay;
                    async move { (author, relay.count_events(filter, COUNT_TIMEOUT).await.ok()) }
                }))
                .await;
                for (author, count) in count_results {
                    if let Some(count) = count {
                        counts.insert(author, count);
                    }
                }
            }
            (url, result, counts)
        }
    }))
    .await;

    let mut accumulator = SyncAccumulator {
        gate,
        modes: &modes,
        events: BTreeSet::new(),
        event_relays: BTreeMap::new(),
        pages: BTreeMap::new(),
        fetched_relays: BTreeSet::new(),
        max_seen: BTreeMap::new(),
        report: &mut report,
    };
    let mut round_counts: BTreeMap<(String, PublicKey), usize> = BTreeMap::new();
    for (url, result, counts) in fetch_results {
        accumulator.absorb(url, result, counts, &mut round_counts);
    }
    if accumulator.fetched_relays.is_empty() {
        let detail = accumulator
            .report
            .relays
            .iter()
            .map(|(url, state)| format!("{url} {state}"))
            .collect::<Vec<_>>()
            .join("; ");
        client.shutdown().await;
        return Err(SyncError::Fetch(detail));
    }

    // Incremental paging: a full page means older new events may remain.
    // Page backward with `until` until a short page or no progress, so a
    // relay returning more than the per-sync limit cannot lose notes.
    let mut last_round_oldest: BTreeMap<(String, PublicKey), u64> = BTreeMap::new();
    let mut incremental_truncated: BTreeSet<(String, PublicKey)> = BTreeSet::new();
    let mut followup_failed = false;
    let mut followup_rounds = 0u32;
    let followup_started = std::time::Instant::now();
    loop {
        followup_rounds += 1;
        if followup_rounds > MAX_INCREMENTAL_FOLLOWUP_ROUNDS
            || followup_started.elapsed() >= MAX_INCREMENTAL_FOLLOWUP_BUDGET
        {
            tracing::warn!(
                target: "hkask.mcp.nostr_relay",
                rounds = followup_rounds,
                elapsed_secs = followup_started.elapsed().as_secs(),
                "incremental follow-up bound reached; stopping pagination"
            );
            followup_failed = true;
            break;
        }
        let mut followups: Vec<(RelayUrl, Vec<Filter>)> = Vec::new();
        for (url, relay_modes) in &modes {
            let relay_key = url.to_string();
            if !accumulator.fetched_relays.contains(&relay_key) {
                continue;
            }
            let mut filters = Vec::new();
            for (&author, mode) in relay_modes {
                if !matches!(mode, AuthorSyncMode::Incremental) {
                    continue;
                }
                let round_count = round_counts
                    .get(&(relay_key.clone(), author))
                    .copied()
                    .unwrap_or(0);
                if round_count < options.max_events_per_sync {
                    continue;
                }
                let Some(page) = accumulator
                    .pages
                    .get(&relay_key)
                    .and_then(|relay_pages| relay_pages.get(&author))
                else {
                    continue;
                };
                let Some(oldest) = page.oldest else {
                    continue;
                };
                let key = (relay_key.clone(), author);
                if last_round_oldest.get(&key) == Some(&oldest) {
                    incremental_truncated.insert(key);
                    continue;
                }
                last_round_oldest.insert(key.clone(), oldest);
                let since = since_by_relay_author.get(&key).copied().flatten();
                filters.push(
                    Filter::new()
                        .author(author)
                        .since(Timestamp::from(
                            since.unwrap_or(0).saturating_sub(SYNC_OVERLAP_SECS),
                        ))
                        .until(Timestamp::from(oldest))
                        .limit(options.max_events_per_sync),
                );
            }
            if !filters.is_empty() {
                match RelayUrl::parse(&relay_key) {
                    Ok(url) => followups.push((url, filters)),
                    Err(error) => {
                        tracing::warn!(
                            relay = %relay_key,
                            error = %error,
                            "skipping followup sync for unparseable relay key"
                        );
                    }
                }
            }
        }
        if followups.is_empty() {
            break;
        }
        round_counts.clear();
        let followup_results = join_all(followups.into_iter().map(|(url, filters)| {
            let client = &client;
            async move {
                let result = client
                    .fetch_events(vec![(url.clone(), filters)])
                    .timeout(timeouts.fetch)
                    .await
                    .map_err(RelayFetchError::Fetch);
                (url, result, BTreeMap::new())
            }
        }))
        .await;
        for (url, result, counts) in followup_results {
            if result.is_err() {
                followup_failed = true;
            }
            accumulator.absorb(url, result, counts, &mut round_counts);
        }
        if followup_failed {
            break;
        }
    }
    client.shutdown().await;

    let SyncAccumulator {
        events,
        event_relays,
        pages,
        fetched_relays,
        max_seen,
        ..
    } = accumulator;
    report.fetched = events.len();

    // Advance each relay's cursor only from its own page shape, and only when
    // its fetch succeeded. A relay that failed mid-fetch keeps its prior cursor.
    for (relay_key, relay_modes) in &modes {
        if !fetched_relays.contains(relay_key) {
            continue;
        }
        for (&author, mode) in relay_modes {
            let AuthorSyncMode::Backfill { cursor, page_limit } = *mode else {
                continue;
            };
            let entry = sync_state.authors.entry(author.to_hex()).or_default();
            let page = pages
                .get(relay_key)
                .and_then(|relay_pages| relay_pages.get(&author))
                .copied()
                .unwrap_or_default();
            entry.cursor_for(relay_key).advance_backfill(
                cursor,
                BackfillPage {
                    count: page.count,
                    oldest: page.oldest,
                    requested_limit: page_limit,
                    filter_respected: page.filter_respected,
                    total: page.total,
                },
                options.max_events_per_sync,
            );
        }
    }
    for &author in gate.authors() {
        let entry = sync_state.authors.entry(author.to_hex()).or_default();
        entry.refresh_aggregate(&current_relay_keys, all_relays_connected);
    }
    report.stalled_authors = gate
        .authors()
        .iter()
        .filter(|author| {
            sync_state
                .authors
                .get(&author.to_hex())
                .is_some_and(|entry| entry.stalled)
        })
        .count();
    report.truncated = followup_failed
        || !incremental_truncated.is_empty()
        || gate.authors().iter().any(|author| {
            sync_state
                .authors
                .get(&author.to_hex())
                .is_some_and(|entry| !entry.complete)
        });
    let mut admitted_max_by_relay_author: BTreeMap<(String, PublicKey), u64> = BTreeMap::new();
    for event in events {
        if gate.admit(PATH_SYNC, &event).is_err() {
            report.refused += 1;
            continue;
        }
        report.admitted += 1;
        let author = event.pubkey;
        let created_at = event.created_at.as_secs();
        if let Some(relays) = event_relays.get(&event.id) {
            for relay_key in relays {
                admitted_max_by_relay_author
                    .entry((relay_key.clone(), author))
                    .and_modify(|max| *max = (*max).max(created_at))
                    .or_insert(created_at);
            }
        }
        match relay.add_event(event).await {
            Ok(status) if status.is_success() => report.stored += 1,
            Ok(_) => report.not_stored += 1,
            Err(_) => report.invalid += 1,
        }
    }

    // Per-relay success cursors: advance only when incremental paging completed
    // without truncation/failure (GI-210) and clamp to the newest admitted
    // timestamp for that specific relay so a rejected future-dated event on
    // Relay A cannot be advanced by Relay B's admitted event (GI-209).
    if !followup_failed {
        for ((relay_key, author), ts) in &max_seen {
            if incremental_truncated.contains(&(relay_key.clone(), *author)) {
                continue;
            }
            let effective_ts = admitted_max_by_relay_author
                .get(&(relay_key.clone(), *author))
                .copied()
                .map(|admitted| (*ts).min(admitted));
            if let Some(effective_ts) = effective_ts {
                let entry = sync_state.authors.entry(author.to_hex()).or_default();
                entry
                    .cursor_for(relay_key)
                    .record_success(Some(effective_ts));
            }
        }
    }

    // Persist only after the page's events are stored: a crash mid-store must
    // leave the cursor on this page so the next run re-fetches it (storing is
    // idempotent), not skip ahead to older history.
    if let Err(err) = sync_state.save(&state_file) {
        tracing::warn!(path = %state_file.display(), %err, "failed to persist sync state");
        report.state_persist_failed = Some(err.to_string());
    }
    Ok(report)
}
