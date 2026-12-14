//! Read-only NIP-34 state projected onto NIP-100 tracker cards.
//!
//! Only complete signed rows become reducer inputs. The panel's ordinary
//! bounded `WireEvent` display model remains sufficient for every other kind.

use std::collections::{BTreeMap, BTreeSet};

use hkask_git_nostr::{
    KIND_PULL_REQUEST, KIND_PULL_REQUEST_UPDATE, KIND_REPO_ANNOUNCEMENT, KIND_REPO_STATE,
    KIND_STATUS_APPLIED, KIND_STATUS_CLOSED, KIND_STATUS_DRAFT, KIND_STATUS_OPEN, PullRequest,
    Repository, RepositoryCoordinate, pull_request_target, pull_request_update_root,
};
use hkask_ipc_wire::nostr_wire::WireEvent;
use hkask_kanban_nostr::{KIND_KANBAN_CARD, Nip34ContributionKind, Nip34ContributionLink};
use hkask_nostr_core::Event;

use super::short_hex;
use crate::nostr_event_model::Row;

/// The reduced contribution state for one displayed tracker card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackerProjection {
    pub(crate) link: Nip34ContributionLink,
    pub(crate) pull_request: Option<PullRequest>,
    /// A verified update/status for this root was seen, but no verified root formed a PR.
    pub(crate) root_missing: bool,
    pub(crate) verified_events: usize,
}

impl TrackerProjection {
    pub(crate) fn headline(&self) -> String {
        match self.link.kind {
            Nip34ContributionKind::Issue => "tracked NIP-34 issue".to_string(),
            Nip34ContributionKind::Patch => "tracked NIP-34 patch".to_string(),
            Nip34ContributionKind::PullRequest => "tracked NIP-34 pull request".to_string(),
        }
    }

    /// A short, deterministic display line. It names eligibility explicitly so
    /// a newest unauthorized event cannot look like the effective revision.
    pub(crate) fn supporting_line(&self) -> String {
        let target = self
            .link
            .event_id
            .as_deref()
            .map(short_hex)
            .or_else(|| {
                self.link
                    .repository
                    .as_ref()
                    .map(|repository| repository.as_str().to_string())
            })
            .unwrap_or_else(|| "contribution".to_string());
        if self.link.kind != Nip34ContributionKind::PullRequest {
            return format!("{target} · read-only NIP-34 link");
        }
        if let Some(pull_request) = &self.pull_request {
            let status = status_label(pull_request.status.kind);
            return match &pull_request.revision {
                Some(revision) => format!(
                    "{status} · latest eligible revision {} ({})",
                    short_hex(&revision.commit),
                    short_hex(&event_id_hex(&revision.event_id))
                ),
                None => format!("{status} · no eligible revision"),
            };
        }
        if self.root_missing {
            return format!("{target} · awaiting verified root");
        }
        if self.verified_events == 0 {
            return format!("{target} · verified reduction unavailable");
        }
        format!("{target} · read-only NIP-34 link")
    }
}

/// Repositories reduced from the signed events in one displayed event set.
#[derive(Debug, Default)]
pub(crate) struct ContributionTracker {
    repositories: BTreeMap<String, Repository>,
    verified_updates: BTreeMap<[u8; 32], BTreeSet<String>>,
    verified_statuses: BTreeSet<[u8; 32]>,
    verified_events: usize,
}

impl ContributionTracker {
    /// Build the projection from all rows, including rows hidden by a filter.
    pub(crate) fn from_rows(rows: &[Row]) -> Self {
        let events = rows
            .iter()
            .filter_map(Row::verified_event)
            .collect::<Vec<_>>();
        let links = rows
            .iter()
            .filter_map(|row| tracker_link(&row.event))
            .collect::<Vec<_>>();
        Self::build(&events, &links)
    }

    fn build(events: &[Event], links: &[Nip34ContributionLink]) -> Self {
        let mut coordinates = BTreeMap::new();
        let mut verified_updates = BTreeMap::new();
        let mut verified_statuses = BTreeSet::new();
        for link in links {
            if let Some(repository) = &link.repository {
                coordinates.insert(repository.as_str().to_string(), repository.clone());
            }
        }
        for event in events {
            match event.kind() {
                KIND_PULL_REQUEST_UPDATE => {
                    if let (Ok(target), Ok(root)) =
                        (pull_request_target(event), pull_request_update_root(event))
                    {
                        verified_updates
                            .entry(root.event_id)
                            .or_insert_with(BTreeSet::new)
                            .insert(target.coordinate.as_str().to_string());
                    }
                }
                KIND_STATUS_OPEN | KIND_STATUS_APPLIED | KIND_STATUS_CLOSED | KIND_STATUS_DRAFT => {
                    for tag in event.tags() {
                        if tag.first().map(String::as_str) == Some("e")
                            && tag.get(3).map(String::as_str) == Some("root")
                            && let Some(id) = tag.get(1).and_then(|value| decode_hex_32(value))
                        {
                            verified_statuses.insert(id);
                        }
                    }
                }
                _ => {}
            }
            match event.kind() {
                KIND_PULL_REQUEST | KIND_PULL_REQUEST_UPDATE => {
                    if let Ok(target) = pull_request_target(event) {
                        coordinates
                            .insert(target.coordinate.as_str().to_string(), target.coordinate);
                    }
                }
                KIND_REPO_ANNOUNCEMENT | KIND_REPO_STATE => {
                    let Some(identifier) = event.tags().iter().find_map(|tag| {
                        (tag.first().map(String::as_str) == Some("d"))
                            .then(|| tag.get(1))
                            .flatten()
                    }) else {
                        continue;
                    };
                    if let Ok(coordinate) =
                        RepositoryCoordinate::new(&hex_encode(event.pubkey()), identifier)
                    {
                        coordinates.insert(coordinate.as_str().to_string(), coordinate);
                    }
                }
                _ => {}
            }
        }

        let mut repositories = BTreeMap::new();
        for (key, coordinate) in coordinates {
            let Some(owner) = decode_hex_32(coordinate.owner_pubkey_hex()) else {
                continue;
            };
            let Ok(mut repository) = Repository::new(owner, coordinate.repo_id()) else {
                continue;
            };
            for event in events {
                // The reducer owns eligibility and malformed-link behavior.
                // A malformed unrelated event must not blank the display.
                let _ = repository.apply(event);
            }
            repositories.insert(key, repository);
        }
        Self {
            repositories,
            verified_updates,
            verified_statuses,
            verified_events: events.len(),
        }
    }

    pub(crate) fn projection(&self, event: &WireEvent) -> Option<TrackerProjection> {
        let link = tracker_link(event)?;
        let mut pull_request = None;
        if link.kind == Nip34ContributionKind::PullRequest
            && let Some(root_id) = link.event_id.as_deref().and_then(decode_hex_32)
        {
            for (coordinate, repository) in &self.repositories {
                if link
                    .repository
                    .as_ref()
                    .is_some_and(|expected| expected.as_str() != coordinate)
                {
                    continue;
                }
                let mut requests = repository.pull_requests();
                if let Some(found) = requests.remove(&root_id) {
                    pull_request = Some(found);
                    break;
                }
            }
        }
        let root_missing = link.kind == Nip34ContributionKind::PullRequest
            && pull_request.is_none()
            && link
                .event_id
                .as_deref()
                .and_then(decode_hex_32)
                .is_some_and(|root_id| {
                    self.verified_statuses.contains(&root_id)
                        || self
                            .verified_updates
                            .get(&root_id)
                            .is_some_and(|coordinates| {
                                link.repository
                                    .as_ref()
                                    .is_none_or(|expected| coordinates.contains(expected.as_str()))
                            })
                });
        Some(TrackerProjection {
            link,
            pull_request,
            root_missing,
            verified_events: self.verified_events,
        })
    }
}

fn tracker_link(event: &WireEvent) -> Option<Nip34ContributionLink> {
    if event.kind != KIND_KANBAN_CARD {
        return None;
    }
    Nip34ContributionLink::from_tags(&event.tags).ok().flatten()
}

fn status_label(kind: u16) -> &'static str {
    match kind {
        KIND_STATUS_OPEN => "open",
        KIND_STATUS_APPLIED => "applied",
        KIND_STATUS_CLOSED => "closed",
        KIND_STATUS_DRAFT => "draft",
        _ => "unknown",
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn event_id_hex(id: &[u8; 32]) -> String {
    hex_encode(id)
}

fn decode_hex_32(raw: &str) -> Option<[u8; 32]> {
    if raw.len() != 64
        || !raw
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (index, slot) in bytes.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&raw[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}
