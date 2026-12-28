//! Reading events from the local relay and the seed relays.
//!
//! One [`Session`] connects to every relay this server reads from, and each
//! [`Session::read`] asks all of them the same question. Three rules:
//!
//! - **Every relay is named.** Each relay's read ends in exactly one
//!   [`ReadOutcome`]. A relay that went silent is `read_timed_out`, not
//!   complete: the relay client ends a timed-out read the same way as a
//!   finished one, so the timer here is this module's own.
//! - **A relay's answer is not trusted to be the answer asked for.** The
//!   relay client verifies each event's id and signature; this module
//!   verifies again and also drops events that do not match the request,
//!   and counts what it dropped.
//! - **Every event names the relays that returned it.** The same event from
//!   the local relay and a public one is one event with two sources: that is
//!   the redundancy the local relay exists for.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use hkask_ipc_wire::nostr_wire::{WireEvent, truncate_chars};
use nostr_sdk::prelude::*;
use serde_json::{Value, json};

use crate::config::Config;
use crate::relays::{
    AddressPolicy, BUILD_ADDRESS_POLICY, LocalRelay, MAX_SEED_RELAYS, PROBE_TIMEOUT, ProbeOutcome,
    classify_failure, read_local_relay, validate_relay_address,
};

/// How long one relay has to finish answering one read.
pub const READ_TIMEOUT: Duration = Duration::from_secs(15);
/// How long one relay has to acknowledge a published event. Without this,
/// `send_event` can wait on the SDK's internal behavior indefinitely.
pub const SEND_TIMEOUT: Duration = Duration::from_secs(30);

/// The most characters of a relay's own refusal text a tool repeats.
pub const MAX_REASON_CHARS: usize = 300;

/// Process-wide bound on concurrent outbound relay sessions. Per-call relay
/// caps alone let concurrent tool calls multiply sockets; this is the
/// bulkhead across calls.
const MAX_CONCURRENT_OUTBOUND_SESSIONS: usize = 8;
static OUTBOUND_SESSIONS: OnceLock<Arc<Semaphore>> = OnceLock::new();

async fn acquire_session_permit() -> Option<OwnedSemaphorePermit> {
    OUTBOUND_SESSIONS
        .get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_OUTBOUND_SESSIONS)))
        .clone()
        .acquire_owned()
        .await
        .ok()
}

/// The kinds this server does not read: direct messages and their wrappers.
/// The local relay refuses to archive the same four (operator rulings
/// 2026-11-12).
pub const WITHHELD_KINDS: [u16; 4] = [4, 13, 14, 1059];

/// Which relay a read went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The relay server on this machine.
    Local,
    /// A relay from `kask.nostr.seed_relays`.
    Seed,
    /// An opt-in NIP-65 outbox write relay resolved from an author's `kind: 10002`.
    Outbox,
    /// A NIP-50 search relay resolved from the operator's `kind: 10007` list.
    Search,
    /// A caller-specified scoped relay (local and seed relays not contacted).
    Scoped,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Seed => "seed",
            Self::Outbox => "outbox",
            Self::Search => "search",
            Self::Scoped => "scoped",
        }
    }
}

/// How one relay's read ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadOutcome {
    /// The relay sent its stored events and said it had no more.
    Complete,
    /// The relay did not finish within [`READ_TIMEOUT`]. What arrived is
    /// kept; more may exist.
    TimedOut,
    /// The connection ended before the relay said it had no more.
    Disconnected,
    /// The relay sent more events than were asked for; reading stopped.
    OverLimit,
    /// The relay refused or closed the request, in its own words.
    Closed { reason: String },
    /// No connection was established.
    NotConnected(ProbeOutcome),
}

impl ReadOutcome {
    /// The state name a tool reports.
    pub fn state(&self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::TimedOut => "read_timed_out",
            Self::Disconnected => "disconnected",
            Self::OverLimit => "over_limit",
            Self::Closed { .. } => "closed",
            Self::NotConnected(outcome) => outcome.state(),
        }
    }

    fn reason(&self) -> Option<&str> {
        match self {
            Self::Closed { reason } => Some(reason),
            Self::NotConnected(outcome) => outcome.reason(),
            Self::Complete | Self::TimedOut | Self::Disconnected | Self::OverLimit => None,
        }
    }
}

struct Slot {
    role: Role,
    url: RelayUrl,
    link: Result<Relay, ProbeOutcome>,
}

impl Slot {
    async fn connect(role: Role, url: RelayUrl, policy: AddressPolicy) -> Self {
        let relay = Relay::builder(url.clone())
            .websocket_transport(policy.transport())
            .build();
        let link = match relay.try_connect().timeout(PROBE_TIMEOUT).await {
            Ok(()) => Ok(relay),
            Err(error) => {
                relay.shutdown();
                Err(classify_failure(&error))
            }
        };
        Self { role, url, link }
    }
}

/// Connections to every relay this server reads from, for one tool call.
pub struct Session {
    slots: Vec<Slot>,
    refused: Vec<Value>,
    local: LocalRelay,
    seeds_not_read: usize,
    _outbound_permit: Option<OwnedSemaphorePermit>,
}

/// What one read of every relay found.
pub struct Reading {
    /// The events, newest first, each with the relays that returned it.
    pub events: Vec<(Event, Vec<String>)>,
    /// One report per relay asked.
    pub relays: Vec<Value>,
    /// Relays that gave a usable answer: finished, or cut short with at
    /// least one event.
    pub served: usize,
    /// Whether every relay asked finished its answer.
    pub complete: bool,
    /// The most events any one relay returned. At the number asked for, that
    /// relay may hold more.
    pub largest_answer: usize,
}

enum Ended {
    Stream,
    OverLimit,
    Error(String),
}

impl Session {
    /// Connect to the local relay, if it is announced, and to the first
    /// [`MAX_SEED_RELAYS`] seed relays `policy` admits.
    pub async fn open(config: &Config, policy: AddressPolicy) -> Self {
        // Acquire the cross-call bulkhead before any outbound socket is
        // opened. Acquiring it after `join_all` let every concurrent caller
        // connect first and only then account for the session.
        let outbound_permit = acquire_session_permit().await;
        let local = read_local_relay(config.local_relay_announcement.as_deref());
        let mut targets: Vec<(Role, RelayUrl)> = Vec::new();
        if let LocalRelay::Announced(url) = &local {
            targets.push((Role::Local, url.clone()));
        }
        let mut refused = Vec::new();
        for (index, entry) in config.seed_relays.iter().take(MAX_SEED_RELAYS).enumerate() {
            match validate_relay_address(entry, policy) {
                Ok(url) => {
                    if !targets.iter().any(|(_, seen)| seen == &url) {
                        targets.push((Role::Seed, url));
                    }
                }
                // By position and reason, never by its text.
                Err(error) => refused.push(json!({
                    "position": index + 1,
                    "role": Role::Seed.name(),
                    "state": "refused",
                    "reason": error.to_string(),
                })),
            }
        }
        let slots = futures::future::join_all(
            targets
                .into_iter()
                .map(|(role, url)| Slot::connect(role, url, policy)),
        )
        .await;
        Self {
            slots,
            refused,
            local,
            seeds_not_read: config.seed_relays.len().saturating_sub(MAX_SEED_RELAYS),
            _outbound_permit: outbound_permit,
        }
    }

    /// Connect exclusively to caller-specified pre-validated relays without
    /// contacting the local relay or configured seed relays.
    pub async fn open_scoped(urls: &[RelayUrl]) -> Self {
        // The scoped path is the same bulkhead boundary as `open`: take the
        // permit before connecting, not after the sockets already exist.
        let outbound_permit = acquire_session_permit().await;
        let mut unique: Vec<RelayUrl> = Vec::new();
        for url in urls {
            if !unique.iter().any(|seen| seen == url) {
                unique.push(url.clone());
            }
        }
        let slots = futures::future::join_all(
            unique
                .into_iter()
                .map(|url| Slot::connect(Role::Scoped, url, BUILD_ADDRESS_POLICY)),
        )
        .await;
        Self {
            slots,
            refused: Vec::new(),
            local: LocalRelay::NotAnnounced,
            seeds_not_read: 0,
            _outbound_permit: outbound_permit,
        }
    }

    /// Connect to pre-validated relays not already in this session under
    /// `role`, reusing the existing connections without re-handshaking them.
    /// Returns the addresses of the newly added relays in session order.
    pub async fn extend_with_relays(
        &mut self,
        extra_relays: &[RelayUrl],
        role: Role,
    ) -> Vec<String> {
        let mut to_add: Vec<RelayUrl> = Vec::new();
        for url in extra_relays {
            let already_present = self.slots.iter().any(|slot| &slot.url == url)
                || to_add.iter().any(|seen| seen == url);
            if !already_present {
                to_add.push(url.clone());
            }
        }
        if to_add.is_empty() {
            return Vec::new();
        }
        let added_addresses: Vec<String> = to_add.iter().map(ToString::to_string).collect();
        let new_slots = futures::future::join_all(
            to_add
                .into_iter()
                .map(|url| Slot::connect(role, url, BUILD_ADDRESS_POLICY)),
        )
        .await;
        self.slots.extend(new_slots);
        added_addresses
    }

    /// Whether this session includes any opt-in NIP-65 outbox relays.
    pub fn has_outbox_relays(&self) -> bool {
        self.slots.iter().any(|slot| slot.role == Role::Outbox)
    }

    /// Whether this session includes any NIP-50 search relays from `kind: 10007`.
    pub fn has_search_relays(&self) -> bool {
        self.slots.iter().any(|slot| slot.role == Role::Search)
    }

    /// Whether this session is rooted in caller-specified scoped relays
    /// (with optional opt-in NIP-65 outbox relays, never local or seed relays).
    pub fn is_scoped(&self) -> bool {
        self.slots.iter().any(|slot| slot.role == Role::Scoped)
    }

    /// Whether there is any relay to ask at all.
    pub fn has_targets(&self) -> bool {
        !self.slots.is_empty()
    }

    /// The local relay as this session found it, for tool output.
    pub fn local_relay_state(&self) -> &'static str {
        match &self.local {
            LocalRelay::NotAnnounced => "not_announced",
            LocalRelay::Announced(_) => "announced",
            LocalRelay::Unusable(_) => "unusable",
        }
    }

    /// Seed relays beyond the bound, which were not looked at.
    pub fn seeds_not_read(&self) -> usize {
        self.seeds_not_read
    }

    /// Every target's address, in the order the session asks them: the
    /// local relay first, then the seed relays.
    pub fn target_addresses(&self) -> Vec<String> {
        self.slots.iter().map(|slot| slot.url.to_string()).collect()
    }

    /// Connected target addresses, in session order. Shown in the editor's
    /// approval of a publish, and checked before requesting a signature so a
    /// completely unreachable target set never prompts or decrypts the key.
    pub fn connected_target_addresses(&self) -> Vec<String> {
        self.slots
            .iter()
            .filter(|slot| slot.link.is_ok())
            .map(|slot| slot.url.to_string())
            .collect()
    }

    /// Connected non-local target addresses (seed, outbox, search, scoped), in
    /// session order.
    pub fn connected_non_local_addresses(&self) -> Vec<String> {
        self.slots
            .iter()
            .filter(|slot| slot.role != Role::Local && slot.link.is_ok())
            .map(|slot| slot.url.to_string())
            .collect()
    }

    /// Connected local loopback relay address, when announced and reachable.
    pub fn connected_local_address(&self) -> Option<String> {
        self.slots
            .iter()
            .find(|slot| slot.role == Role::Local && slot.link.is_ok())
            .map(|slot| slot.url.to_string())
    }

    /// Human-readable summary of targets that failed to connect.
    pub fn unreachable_targets_detail(&self) -> String {
        self.slots
            .iter()
            .filter_map(|slot| {
                let Err(outcome) = &slot.link else {
                    return None;
                };
                let state = outcome.state();
                match outcome.reason() {
                    Some(reason) => Some(format!(
                        "{} {state} ({})",
                        slot.url,
                        truncate_chars(reason, MAX_REASON_CHARS).0
                    )),
                    None => Some(format!("{} {state}", slot.url)),
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Publish a signed event to every target, one report per relay: the
    /// relay's own answer — `OK true` acknowledged, refused in its own
    /// words, or the connection's own state — with the words bounded. The
    /// targets are the local relay and the seed relays, exactly the read
    /// scope; no relay named inside an event is contacted.
    pub async fn send(&self, event: &Event) -> Vec<Value> {
        futures::future::join_all(self.slots.iter().map(|slot| async move {
            let address = slot.url.to_string();
            let role = slot.role.name();
            match &slot.link {
                Ok(relay) => {
                    match tokio::time::timeout(SEND_TIMEOUT, relay.send_event(event)).await {
                        Ok(Ok(output)) => {
                            let mut report = json!({
                                "address": address,
                                "role": role,
                                "state": "accepted",
                            });
                            if let Some(message) = output.status().message() {
                                report["ok_message"] =
                                    json!(truncate_chars(message, MAX_REASON_CHARS).0);
                            }
                            report
                        }
                        Ok(Err(error)) => json!({
                            "address": address,
                            "role": role,
                            "state": "refused",
                            "reason": truncate_chars(&error.to_string(), MAX_REASON_CHARS).0,
                        }),
                        Err(_) => json!({
                            "address": address,
                            "role": role,
                            "state": "send_timed_out",
                            "reason": format!(
                                "relay did not acknowledge within {}s",
                                SEND_TIMEOUT.as_secs()
                            ),
                        }),
                    }
                }
                Err(outcome) => {
                    let mut report = json!({
                        "address": address,
                        "role": role,
                        "state": outcome.state(),
                    });
                    if let Some(reason) = outcome.reason() {
                        report["reason"] = json!(truncate_chars(reason, MAX_REASON_CHARS).0);
                    }
                    report
                }
            }
        }))
        .await
    }

    /// Ask every relay for the events matching `filters`. At most `cap`
    /// events are taken from any one relay.
    pub async fn read(&self, filters: &[Filter], cap: usize) -> Reading {
        let answers =
            futures::future::join_all(self.slots.iter().map(|slot| read_slot(slot, filters, cap)))
                .await;

        let mut merged: BTreeMap<EventId, (Event, Vec<String>)> = BTreeMap::new();
        let mut relays = Vec::new();
        let mut served = 0;
        let mut complete = true;
        let mut largest_answer = 0;
        for (slot, (events, dropped, outcome)) in self.slots.iter().zip(answers) {
            let address = slot.url.to_string();
            largest_answer = largest_answer.max(events.len());
            let usable = match outcome {
                ReadOutcome::Complete | ReadOutcome::OverLimit => true,
                ReadOutcome::TimedOut | ReadOutcome::Disconnected | ReadOutcome::Closed { .. } => {
                    !events.is_empty()
                }
                ReadOutcome::NotConnected(_) => false,
            };
            if usable {
                served += 1;
            }
            if outcome != ReadOutcome::Complete {
                complete = false;
            }
            let mut report = json!({
                "address": address,
                "role": slot.role.name(),
                "state": outcome.state(),
                "events": events.len(),
                "dropped": dropped,
            });
            if let Some(reason) = outcome.reason() {
                // A refusal is the relay's own text: bounded like any other
                // text this server did not write.
                report["reason"] = json!(truncate_chars(reason, MAX_REASON_CHARS).0);
            }
            relays.push(report);
            for event in events {
                merged
                    .entry(event.id)
                    .or_insert_with(|| (event, Vec::new()))
                    .1
                    .push(address.clone());
            }
        }
        relays.extend(self.refused.iter().cloned());

        let mut events: Vec<(Event, Vec<String>)> = merged.into_values().collect();
        events.sort_by(|(a, _), (b, _)| b.created_at.cmp(&a.created_at).then(a.id.cmp(&b.id)));
        Reading {
            events,
            relays,
            served,
            complete,
            largest_answer,
        }
    }
}

/// Every connection is closed when the session ends, on any path out of a
/// tool.
impl Drop for Session {
    fn drop(&mut self) {
        for slot in &self.slots {
            if let Ok(relay) = &slot.link {
                relay.shutdown();
            }
        }
    }
}

/// Clone a filter for client-side verification of relay answers.
///
/// Structural fields (`authors`, `ids`, `kinds`, `since`, `until`, tags) remain
/// strictly enforced, while `search` is cleared because NIP-50 relays perform
/// tokenized full-text matching and accept extensions (`observer:<hex>`,
/// `include:spam`) that literal client-side substring matching would drop.
fn filter_for_client_match(filter: &Filter) -> Filter {
    let mut check = filter.clone();
    check.search = None;
    check
}

/// One relay's answer: the events kept, how many were dropped, and how the
/// read ended. Retries once on an empty timeout while the relay is still
/// connected so transient single-relay stalls do not drop an author's page.
async fn read_slot(
    slot: &Slot,
    filters: &[Filter],
    cap: usize,
) -> (Vec<Event>, usize, ReadOutcome) {
    read_slot_with_timeout(slot, filters, cap, READ_TIMEOUT).await
}

async fn read_slot_with_timeout(
    slot: &Slot,
    filters: &[Filter],
    cap: usize,
    timeout: Duration,
) -> (Vec<Event>, usize, ReadOutcome) {
    let relay = match &slot.link {
        Ok(relay) => relay,
        Err(outcome) => return (Vec::new(), 0, ReadOutcome::NotConnected(outcome.clone())),
    };
    let first = read_slot_once(relay, filters, cap, timeout).await;
    if first.2 == ReadOutcome::TimedOut && first.0.is_empty() && relay.status().is_connected() {
        read_slot_once(relay, filters, cap, timeout).await
    } else {
        first
    }
}

async fn read_slot_once(
    relay: &Relay,
    filters: &[Filter],
    cap: usize,
    timeout: Duration,
) -> (Vec<Event>, usize, ReadOutcome) {
    let mut stream = match relay.stream_events(filters.to_vec()).await {
        Ok(stream) => stream,
        Err(error) => {
            return (
                Vec::new(),
                0,
                ReadOutcome::Closed {
                    reason: error.to_string(),
                },
            );
        }
    };

    let client_filters: Vec<Filter> = filters.iter().map(filter_for_client_match).collect();
    let mut events: Vec<Event> = Vec::new();
    let mut seen_ids: HashSet<EventId> = HashSet::new();
    let mut dropped = 0usize;
    let ended = tokio::time::timeout(timeout, async {
        while let Some(item) = stream.next().await {
            let event = match item {
                Ok(event) => event,
                Err(error) => return Ended::Error(error.to_string()),
            };
            let asked_for = client_filters
                .iter()
                .any(|filter| filter.match_event(&event, MatchEventOptions::new()));
            if !asked_for
                || WITHHELD_KINDS.contains(&event.kind.as_u16())
                || event.verify().is_err()
            {
                dropped += 1;
                continue;
            }
            if !seen_ids.insert(event.id) {
                continue;
            }
            if events.len() == cap {
                return Ended::OverLimit;
            }
            events.push(event);
        }
        Ended::Stream
    })
    .await;
    drop(stream);

    let outcome = match ended {
        Err(_elapsed) => ReadOutcome::TimedOut,
        Ok(Ended::OverLimit) => ReadOutcome::OverLimit,
        Ok(Ended::Error(reason)) => ReadOutcome::Closed { reason },
        // The stream also ends when the connection drops. Only a relay that
        // is still connected said it had no more.
        Ok(Ended::Stream) if relay.status().is_connected() => ReadOutcome::Complete,
        Ok(Ended::Stream) => ReadOutcome::Disconnected,
    };
    (events, dropped, outcome)
}

/// One event in the shape every Nostr tool reports, with its sources.
pub fn wire_event(event: &Event, served_by: &[String]) -> WireEvent {
    let mut wire = WireEvent::bounded(
        event.id.to_hex(),
        event.pubkey.to_hex(),
        event.created_at.as_secs(),
        event.kind.as_u16(),
        &event.content,
        event.tags.iter().map(|tag| tag.as_slice()),
    )
    .with_sig(event.sig.to_string());
    wire.served_by = served_by.to_vec();
    wire
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "test-fixture")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn outbound_session_permit_is_acquired_before_connecting() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind fixture");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let address = listener.local_addr().expect("fixture address");
        let url = RelayUrl::parse(&format!("ws://{address}")).expect("relay URL");
        let attempts = std::sync::Arc::new(AtomicUsize::new(0));
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let accept_attempts = attempts.clone();
        let accept_stop = stop.clone();
        let acceptor = std::thread::spawn(move || {
            while !accept_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((_stream, _)) => {
                        accept_attempts.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        let tasks: Vec<_> = (0..9)
            .map(|_| {
                let url = url.clone();
                tokio::spawn(async move { Session::open_scoped(&[url]).await })
            })
            .collect();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while attempts.load(Ordering::SeqCst) < 8 && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(
            attempts.load(Ordering::SeqCst),
            8,
            "the ninth session must wait for a permit before opening its socket"
        );

        for task in tasks {
            task.abort();
        }
        stop.store(true, Ordering::SeqCst);
        acceptor.join().expect("accept fixture joins");
    }

    #[test]
    fn client_match_keeps_structural_filters_while_allowing_nip50_tokenized_search() {
        let author_hex = "2".repeat(64);
        let other_hex = "4".repeat(64);
        let author = PublicKey::from_hex(&author_hex).expect("author pk");

        let mk_event = |id_ch: &str, pubkey: &str, kind: u16, content: &str| -> Event {
            serde_json::from_value(json!({
                "id": id_ch.repeat(64),
                "pubkey": pubkey,
                "created_at": 1_700_000_000u64,
                "kind": kind,
                "tags": [],
                "content": content,
                "sig": "3".repeat(128),
            }))
            .expect("parses test event")
        };

        let matching = mk_event("1", &author_hex, 1, "ContextVM bridges MCP over Nostr");
        let wrong_kind = mk_event("5", &author_hex, 7, "+");
        let wrong_author = mk_event("6", &other_hex, 1, "ContextVM bridges MCP over Nostr");

        let filter = Filter::new().kind(Kind::TextNote).author(author).search(
            "ContextVM observer:f063ef1d19c85c7b02a52f00a436d4b20e2b16180fe5f35a34b7f7325782d618",
        );

        // Raw match_event would reject because the NIP-50 observer token isn't literal content.
        assert!(!filter.match_event(&matching, MatchEventOptions::new()));

        let check = filter_for_client_match(&filter);
        assert!(check.match_event(&matching, MatchEventOptions::new()));
        assert!(!check.match_event(&wrong_kind, MatchEventOptions::new()));
        assert!(!check.match_event(&wrong_author, MatchEventOptions::new()));
    }
}
