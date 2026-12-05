//! Fill the archive from public relays.
//!
//! `LocalRelay::sync_with` cannot do this: it fetches into a client that has
//! no handle on the relay's store, so nothing is saved. A client that does
//! share the store saves everything it receives and skips the admission
//! rule. So sync here is three explicit steps: fetch into a client with no
//! handle on the store, admit each event through the one [`Gate`], and store
//! the admitted ones with `LocalRelay::add_event`, which verifies the event's
//! id and signature first.

use std::collections::BTreeMap;
use std::future::Future;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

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
/// Overlap window subtracted from an author's newest archived timestamp during
/// incremental sync, absorbing minor clock skew and delayed relay propagation.
pub const SYNC_OVERLAP_SECS: u64 = 300;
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

/// Per-author shape of the events one fetch returned.
#[derive(Debug, Clone, Copy)]
struct PageStat {
    count: usize,
    oldest: Option<u64>,
    filter_respected: bool,
}

impl Default for PageStat {
    fn default() -> Self {
        Self {
            count: 0,
            oldest: None,
            filter_respected: true,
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
    /// True when any author's page hit the per-sync limit; older events may
    /// remain on the relays.
    pub truncated: bool,
    /// Allowlisted authors whose backfill is complete, synced incrementally
    /// using a `since` cursor derived from their newest already-archived event
    /// (minus [`SYNC_OVERLAP_SECS`]).
    pub incremental_authors: usize,
    /// Allowlisted authors still backfilling (including those with no archived
    /// events yet), synced by paging backward with `until`.
    pub backfill_authors: usize,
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

fn is_public_sync_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => hkask_types::net_guard::is_public_ipv4(v4),
        IpAddr::V6(v6) => {
            hkask_types::net_guard::is_public_ipv6(v6) && !hkask_types::net_guard::is_nat64_ipv6(v6)
        }
    }
}

/// Pre-connect DNS SSRF refusal reason for outbound `wss://` sync relays.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SyncDnsError {
    #[error("refused: relay URL has no host")]
    MissingHost,
    #[error("refused: DNS returned no addresses for {host}")]
    NoAddresses { host: String },
    #[error("refused: {host} resolved to non-public address {ip}")]
    NonPublicAddress { host: String, ip: IpAddr },
    #[error("refused: DNS lookup timed out for {host}")]
    Timeout { host: String },
    #[error("refused: DNS lookup failed for {host}: {source}")]
    LookupFailed {
        host: String,
        #[source]
        source: std::io::Error,
    },
}

/// Verify that a DNS lookup returned at least one address and that every
/// resolved address is publicly routable (closing the literal-host-only gap
/// in `config::validate_sync_relay` for static/cached private-IP DNS records).
pub(crate) fn check_resolved_ips(host: &str, ips: &[IpAddr]) -> Result<(), SyncDnsError> {
    if ips.is_empty() {
        return Err(SyncDnsError::NoAddresses {
            host: host.to_string(),
        });
    }
    for &ip in ips {
        if !is_public_sync_ip(ip) {
            return Err(SyncDnsError::NonPublicAddress {
                host: host.to_string(),
                ip,
            });
        }
    }
    Ok(())
}

async fn check_public_dns_with<F, Fut>(
    url: &RelayUrl,
    timeout: Duration,
    resolve: F,
) -> Result<(), SyncDnsError>
where
    F: FnOnce(String, u16) -> Fut,
    Fut: Future<Output = std::io::Result<Vec<IpAddr>>>,
{
    if url.scheme() != RelayUrlScheme::Wss {
        return Ok(());
    }
    let Some(host) = url.host() else {
        return Err(SyncDnsError::MissingHost);
    };
    match host {
        url::Host::Ipv4(v4) => check_resolved_ips(&v4.to_string(), &[IpAddr::V4(v4)]),
        url::Host::Ipv6(v6) => check_resolved_ips(&v6.to_string(), &[IpAddr::V6(v6)]),
        url::Host::Domain(domain) => {
            let ips = tokio::time::timeout(timeout, resolve(domain.to_string(), 0))
                .await
                .map_err(|_| SyncDnsError::Timeout {
                    host: domain.to_string(),
                })?
                .map_err(|source| SyncDnsError::LookupFailed {
                    host: domain.to_string(),
                    source,
                })?;
            check_resolved_ips(domain, &ips)
        }
    }
}

async fn resolve_system_dns(host: String, port: u16) -> std::io::Result<Vec<IpAddr>> {
    let addrs = tokio::net::lookup_host((host.as_str(), port)).await?;
    Ok(addrs.map(|addr| addr.ip()).collect())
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

    // No `.database(...)`: this client must not write to the archive.
    let client = Client::default();
    let mut added = 0usize;
    for url in relays {
        if let Err(reason) = check_public_dns_with(url, timeouts.connect, resolve_system_dns).await
        {
            report.relays.insert(url.to_string(), reason.to_string());
            continue;
        }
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

    // Build per-author filters. An author whose backfill is complete syncs
    // incrementally from their newest archived event (minus
    // SYNC_OVERLAP_SECS). An author whose backfill is incomplete pages
    // backward with `until` from the persisted oldest-fetched cursor, so a
    // truncated first sync resumes instead of skipping older history.
    // The filter limits what is transferred. It is not the control: a relay
    // can answer with anything, so every event goes through the gate below.
    let state_file = state_path(store_path);
    let mut sync_state = SyncState::load(&state_file);
    let mut modes: BTreeMap<PublicKey, AuthorSyncMode> = BTreeMap::new();
    let mut filters = Vec::with_capacity(gate.authors().len());
    for &author in gate.authors() {
        let newest = store
            .query(Filter::new().author(author).limit(1))
            .await
            .ok()
            .and_then(|events| events.first().map(|event| event.created_at.as_secs()));
        let entry = sync_state.authors.entry(author.to_hex()).or_default();
        let page_limit = entry.next_page_limit.max(options.max_events_per_sync);
        let mode = if entry.complete {
            match newest {
                Some(_) => {
                    report.incremental_authors += 1;
                    AuthorSyncMode::Incremental
                }
                None => {
                    // Backfill completed but the archive holds nothing (e.g.
                    // every event was deleted). Re-run a full backfill.
                    report.backfill_authors += 1;
                    AuthorSyncMode::Backfill {
                        cursor: None,
                        page_limit,
                    }
                }
            }
        } else {
            report.backfill_authors += 1;
            AuthorSyncMode::Backfill {
                cursor: entry.oldest_fetched,
                page_limit,
            }
        };
        let filter = match mode {
            AuthorSyncMode::Incremental => {
                let ts = newest.unwrap_or(0);
                Filter::new()
                    .author(author)
                    .since(Timestamp::from(ts.saturating_sub(SYNC_OVERLAP_SECS)))
                    .limit(options.max_events_per_sync)
            }
            AuthorSyncMode::Backfill { cursor, page_limit } => {
                let filter = Filter::new().author(author).limit(page_limit);
                match cursor {
                    Some(ts) => filter.until(Timestamp::from(ts)),
                    None => filter,
                }
            }
        };
        modes.insert(author, mode);
        filters.push(filter);
    }
    // Ask only the relays that connected. A fetch addressed to the whole
    // pool also waits on the ones that did not, for the full fetch limit
    // (observed live: one relay of three answered at once and the sync
    // still took 40 seconds). A short page only proves end-of-history when
    // every configured relay was queried; an unreachable relay may hold
    // older events, so the cursor must not be marked complete.
    let all_relays_connected = added == relays.len()
        && connected.success.len() == relays.len()
        && connected.failed.is_empty();
    let targets: Vec<(RelayUrl, Vec<Filter>)> = connected
        .success
        .keys()
        .map(|url| (url.clone(), filters.clone()))
        .collect();
    let fetched = client.fetch_events(targets).timeout(timeouts.fetch).await;
    client.shutdown().await;
    let events = fetched.map_err(|error| SyncError::Fetch(error.to_string()))?;

    report.fetched = events.len();

    // Per-author page shape, used to advance backfill cursors. Only
    // allowlisted authors count: a relay can answer with anything, and a
    // stranger's events must not make an author's page look full.
    let mut pages: BTreeMap<PublicKey, PageStat> = BTreeMap::new();
    for event in &events {
        if !gate.authors().contains(&event.pubkey) {
            continue;
        }
        let page = pages.entry(event.pubkey).or_default();
        let ts = event.created_at.as_secs();
        if let Some(AuthorSyncMode::Backfill {
            cursor: Some(until),
            ..
        }) = modes.get(&event.pubkey)
        {
            if ts > *until {
                // The relay ignored the page boundary. Its newer events are
                // still admitted below, but they are not evidence that the
                // older history was exhausted.
                page.filter_respected = false;
                continue;
            }
        }
        page.count += 1;
        page.oldest = Some(page.oldest.map_or(ts, |oldest| oldest.min(ts)));
    }
    report.truncated = pages
        .values()
        .any(|page| page.count >= options.max_events_per_sync);

    // Advance persisted backfill state for authors that paged this run.
    for (&author, mode) in &modes {
        let AuthorSyncMode::Backfill { cursor, page_limit } = *mode else {
            continue;
        };
        let entry = sync_state.authors.entry(author.to_hex()).or_default();
        let page = pages.get(&author).copied().unwrap_or_default();
        entry.advance_backfill(
            cursor,
            BackfillPage {
                count: page.count,
                oldest: page.oldest,
                requested_limit: page_limit,
                filter_respected: page.filter_respected,
            },
            options.max_events_per_sync,
            all_relays_connected,
        );
    }
    for event in events {
        if gate.admit(PATH_SYNC, &event).is_err() {
            report.refused += 1;
            continue;
        }
        report.admitted += 1;
        match relay.add_event(event).await {
            Ok(status) if status.is_success() => report.stored += 1,
            Ok(_) => report.not_stored += 1,
            Err(_) => report.invalid += 1,
        }
    }

    // Persist only after the page's events are stored: a crash mid-store must
    // leave the cursor on this page so the next run re-fetches it (storing is
    // idempotent), not skip ahead to older history.
    if let Err(err) = sync_state.save(&state_file) {
        tracing::warn!(path = %state_file.display(), %err, "failed to persist sync state");
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, Ipv6Addr};

    use super::*;

    #[test]
    fn resolved_public_ips_pass_and_any_non_public_ip_fails_closed() {
        let public_v4 = IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34));
        let public_v6 = IpAddr::V6("2606:2800:220:1::1".parse().expect("v6"));
        assert!(check_resolved_ips("relay.example", &[public_v4, public_v6]).is_ok());

        assert!(
            check_resolved_ips("relay.example", &[]).is_err(),
            "empty DNS answer must fail closed"
        );

        let non_public: [IpAddr; 7] = [
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            IpAddr::V6("fe80::1".parse().expect("link-local v6")),
            IpAddr::V6("64:ff9b::5db8:d822".parse().expect("nat64 v6")),
        ];
        for bad in non_public {
            let err = check_resolved_ips("rebind.example", &[public_v4, bad])
                .expect_err("mixed public + non-public DNS answer must be refused")
                .to_string();
            assert!(
                err.contains("non-public") && err.contains(&bad.to_string()),
                "{err}"
            );
        }
    }

    #[tokio::test]
    async fn wss_domain_resolving_to_private_ip_is_refused_before_connect() {
        let url = RelayUrl::parse("wss://rebind.example").expect("valid wss url");
        let err = check_public_dns_with(&url, Duration::from_secs(1), |_host, _port| async {
            Ok(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)])
        })
        .await
        .expect_err("private DNS resolution must be refused")
        .to_string();
        assert!(
            err.contains("non-public") && err.contains("127.0.0.1"),
            "{err}"
        );

        let ok = check_public_dns_with(&url, Duration::from_secs(1), |_host, _port| async {
            Ok(vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))])
        })
        .await;
        assert!(ok.is_ok(), "{ok:?}");
    }
}
