//! Pure reduction of verified NIP-34 events into repository state.

use std::collections::BTreeMap;

use hkask_nostr_core::Event;

use crate::{
    GitNostrError, KIND_PULL_REQUEST, KIND_PULL_REQUEST_UPDATE, KIND_REPO_ANNOUNCEMENT,
    KIND_REPO_STATE, KIND_STATUS_APPLIED, KIND_STATUS_CLOSED, KIND_STATUS_DRAFT, KIND_STATUS_OPEN,
    RepositoryCoordinate,
};

/// Parsed repository announcement metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryAnnouncement {
    pub event_id: [u8; 32],
    pub created_at: u64,
    pub identifier: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub clone_urls: Vec<String>,
    pub web_urls: Vec<String>,
    pub relays: Vec<String>,
    pub earliest_unique_commit: Option<String>,
    pub maintainers: Vec<[u8; 32]>,
    pub upstream: Option<String>,
}

/// A Git branch or tag and the state event that asserted it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub commit: String,
    pub event_id: [u8; 32],
}

/// A proposed pull-request revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub author: [u8; 32],
    pub event_id: [u8; 32],
    pub commit: String,
    pub clone_urls: Vec<String>,
    pub created_at: u64,
}

/// A pull request's lifecycle status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub kind: u16,
    pub event_id: Option<[u8; 32]>,
    pub created_at: u64,
}

/// Reduced pull-request state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub author: [u8; 32],
    pub event_id: [u8; 32],
    pub branch_name: Option<String>,
    pub revision: Option<Revision>,
    pub status: Status,
    pub created_at: u64,
}

/// A validated PR target coordinate and optional relay hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestTarget {
    pub coordinate: RepositoryCoordinate,
    pub relay_hint: Option<String>,
}

/// A validated original-PR event id and optional relay hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestRoot {
    pub event_id: [u8; 32],
    pub relay_hint: Option<String>,
}

#[derive(Debug)]
struct RefState {
    event_id: [u8; 32],
    created_at: u64,
    refs: BTreeMap<String, Ref>,
}

#[derive(Debug, Default)]
struct PullRequestEvents {
    root: Option<Event>,
    updates: BTreeMap<[u8; 32], Event>,
    statuses: BTreeMap<[u8; 32], Event>,
}

/// The announcement, Git refs, and pull requests of one NIP-34 repository.
#[derive(Debug)]
pub struct Repository {
    owner: [u8; 32],
    identifier: String,
    announcement: Option<RepositoryAnnouncement>,
    ref_state: Option<RefState>,
    requests: BTreeMap<[u8; 32], PullRequestEvents>,
}

impl Repository {
    /// Create a reducer for an owner and nonempty repository identifier.
    pub fn new(owner: [u8; 32], identifier: &str) -> Result<Self, GitNostrError> {
        let coordinate = RepositoryCoordinate::new(&hex::encode(owner), identifier)?;
        Ok(Self {
            owner,
            identifier: coordinate.repo_id().to_string(),
            announcement: None,
            ref_state: None,
            requests: BTreeMap::new(),
        })
    }

    /// Apply one event whose id and signature were verified by `hkask-nostr-core`.
    pub fn apply(&mut self, event: &Event) -> Result<(), GitNostrError> {
        match event.kind() {
            KIND_REPO_ANNOUNCEMENT | KIND_REPO_STATE => {
                if event.pubkey() != &self.owner {
                    return Ok(());
                }
                let identifier = required_single_tag(event.tags(), "d", "repository identifier")?;
                let identifier =
                    identifier
                        .get(1)
                        .filter(|id| !id.is_empty())
                        .ok_or_else(|| {
                            malformed_link(
                                "event must have exactly one nonempty repository identifier",
                            )
                        })?;
                if identifier != &self.identifier {
                    return Ok(());
                }
                if event.kind() == KIND_REPO_STATE {
                    self.apply_ref_state(event)
                } else {
                    self.apply_announcement(event);
                    Ok(())
                }
            }
            KIND_PULL_REQUEST | KIND_PULL_REQUEST_UPDATE => {
                let target = pull_request_target(event)?;
                if target.coordinate.owner_pubkey_hex() != hex::encode(self.owner)
                    || target.coordinate.repo_id() != self.identifier
                {
                    return Ok(());
                }
                if event.kind() == KIND_PULL_REQUEST {
                    self.requests.entry(*event.id()).or_default().root = Some(event.clone());
                    return Ok(());
                }
                let root = pull_request_update_root(event)?;
                self.requests
                    .entry(root.event_id)
                    .or_default()
                    .updates
                    .insert(*event.id(), event.clone());
                Ok(())
            }
            KIND_STATUS_OPEN | KIND_STATUS_APPLIED | KIND_STATUS_CLOSED | KIND_STATUS_DRAFT => {
                for tag in event.tags() {
                    if tag.first().map(String::as_str) != Some("e")
                        || tag.get(3).map(String::as_str) != Some("root")
                    {
                        continue;
                    }
                    let Some(id) = tag.get(1).and_then(|value| decode_hex_32(value)) else {
                        continue;
                    };
                    self.requests
                        .entry(id)
                        .or_default()
                        .statuses
                        .insert(*event.id(), event.clone());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn apply_announcement(&mut self, event: &Event) {
        if self.announcement.as_ref().is_some_and(|current| {
            !is_newer(
                event.created_at(),
                event.id(),
                current.created_at,
                &current.event_id,
            )
        }) {
            return;
        }
        self.announcement = Some(parse_announcement(event));
    }

    fn apply_ref_state(&mut self, event: &Event) -> Result<(), GitNostrError> {
        if self.ref_state.as_ref().is_some_and(|current| {
            !is_newer(
                event.created_at(),
                event.id(),
                current.created_at,
                &current.event_id,
            )
        }) {
            return Ok(());
        }

        let mut refs = BTreeMap::new();
        for tag in event.tags() {
            let Some(name) = tag.first() else {
                continue;
            };
            if !(name.starts_with("refs/heads/") || name.starts_with("refs/tags/")) {
                continue;
            }
            if name == "refs/heads/" || name == "refs/tags/" {
                return Err(GitNostrError::InvalidRef(name.clone()));
            }
            let commit = tag.get(1).filter(|_| tag.len() == 2).ok_or_else(|| {
                GitNostrError::InvalidCommitId(tag.get(1).cloned().unwrap_or_default())
            })?;
            if !valid_commit(commit) {
                return Err(GitNostrError::InvalidCommitId(commit.clone()));
            }
            let value = Ref {
                commit: commit.clone(),
                event_id: *event.id(),
            };
            if refs.insert(name.clone(), value).is_some() {
                return Err(GitNostrError::InvalidRef(format!(
                    "duplicate repository state ref `{name}`"
                )));
            }
        }
        self.ref_state = Some(RefState {
            event_id: *event.id(),
            created_at: event.created_at(),
            refs,
        });
        Ok(())
    }

    /// Return a detached copy of the effective announcement, if known.
    pub fn announcement(&self) -> Option<RepositoryAnnouncement> {
        self.announcement.clone()
    }

    /// Return the current branches and tags keyed by full Git ref name.
    pub fn refs(&self) -> BTreeMap<String, Ref> {
        self.ref_state
            .as_ref()
            .map(|state| state.refs.clone())
            .unwrap_or_default()
    }

    /// Return known pull requests keyed by their original event ids.
    pub fn pull_requests(&self) -> BTreeMap<[u8; 32], PullRequest> {
        self.requests
            .iter()
            .filter_map(|(id, events)| {
                let root = events.root.as_ref()?;
                let branch_name = first_tag(root.tags(), "branch-name")
                    .and_then(|tag| tag.get(1))
                    .cloned();
                Some((
                    *id,
                    PullRequest {
                        author: *root.pubkey(),
                        event_id: *id,
                        branch_name,
                        revision: self.revision(events, root),
                        status: self.status(events, root),
                        created_at: root.created_at(),
                    },
                ))
            })
            .collect()
    }

    /// Report whether a signer may currently revise a pull request.
    pub fn can_update_pr(&self, id: &[u8; 32], signer: &[u8; 32]) -> bool {
        let Some(events) = self.requests.get(id) else {
            return false;
        };
        let Some(root) = events.root.as_ref() else {
            return false;
        };
        if !self.can_revise(signer, root.pubkey()) {
            return false;
        }
        !matches!(
            self.status(events, root).kind,
            KIND_STATUS_CLOSED | KIND_STATUS_APPLIED
        )
    }

    fn can_revise(&self, signer: &[u8; 32], author: &[u8; 32]) -> bool {
        signer == author || signer == &self.owner
    }

    fn revision(&self, events: &PullRequestEvents, root: &Event) -> Option<Revision> {
        let author = hex::encode(root.pubkey());
        let mut newest: Option<(&Event, Revision)> = None;
        for event in events.updates.values() {
            if !tag_matches(event.tags(), "P", &author)
                || !self.can_revise(event.pubkey(), root.pubkey())
                || matches!(
                    self.status_at(events, root, Some(event)).kind,
                    KIND_STATUS_CLOSED | KIND_STATUS_APPLIED
                )
                || newest.as_ref().is_some_and(|(current, _)| {
                    !is_newer(
                        event.created_at(),
                        event.id(),
                        current.created_at(),
                        current.id(),
                    )
                })
            {
                continue;
            }
            if let Some(candidate) = parse_tip(event) {
                newest = Some((event, candidate));
            }
        }
        newest
            .map(|(_, revision)| revision)
            .or_else(|| parse_tip(root))
    }

    fn status(&self, events: &PullRequestEvents, root: &Event) -> Status {
        self.status_at(events, root, None)
    }

    /// Reduce the latest authorized status, optionally considering only
    /// statuses older than `before` in the same deterministic event order.
    fn status_at(
        &self,
        events: &PullRequestEvents,
        root: &Event,
        before: Option<&Event>,
    ) -> Status {
        let mut latest: Option<&Event> = None;
        for event in events.statuses.values() {
            if !self.can_set_status(event.pubkey(), root.pubkey())
                || before.is_some_and(|update| {
                    !is_newer(
                        update.created_at(),
                        update.id(),
                        event.created_at(),
                        event.id(),
                    )
                })
            {
                continue;
            }
            if latest.is_none_or(|current| {
                is_newer(
                    event.created_at(),
                    event.id(),
                    current.created_at(),
                    current.id(),
                )
            }) {
                latest = Some(event);
            }
        }
        latest.map_or_else(
            || Status {
                kind: KIND_STATUS_OPEN,
                event_id: None,
                created_at: root.created_at(),
            },
            |event| Status {
                kind: event.kind(),
                event_id: Some(*event.id()),
                created_at: event.created_at(),
            },
        )
    }

    fn can_set_status(&self, signer: &[u8; 32], author: &[u8; 32]) -> bool {
        signer == author
            || signer == &self.owner
            || self
                .announcement
                .as_ref()
                .is_some_and(|announcement| announcement.maintainers.contains(signer))
    }
}

/// Parse the repository target of a PR or PR update.
pub fn pull_request_target(event: &Event) -> Result<PullRequestTarget, GitNostrError> {
    if event.kind() != KIND_PULL_REQUEST && event.kind() != KIND_PULL_REQUEST_UPDATE {
        return Err(GitNostrError::UnsupportedKind(event.kind()));
    }
    let tag = required_single_tag(event.tags(), "a", "target repository")?;
    let raw = tag
        .get(1)
        .ok_or_else(|| malformed_link("PR event must identify exactly one target repository"))?;
    let coordinate = RepositoryCoordinate::parse(raw).map_err(|error| {
        malformed_link(format!("invalid PR target repository address: {error}"))
    })?;
    if coordinate.as_str() != raw {
        return Err(malformed_link(
            "PR target must use its canonical coordinate spelling",
        ));
    }
    Ok(PullRequestTarget {
        coordinate,
        relay_hint: tag.get(2).filter(|hint| !hint.is_empty()).cloned(),
    })
}

/// Parse the original PR link of a PR update.
pub fn pull_request_update_root(event: &Event) -> Result<PullRequestRoot, GitNostrError> {
    if event.kind() != KIND_PULL_REQUEST_UPDATE {
        return Err(GitNostrError::UnsupportedKind(event.kind()));
    }
    let tag = required_single_tag(event.tags(), "E", "original PR")?;
    let raw = tag
        .get(1)
        .ok_or_else(|| malformed_link("PR update must identify one original PR"))?;
    let event_id =
        decode_hex_32(raw).ok_or_else(|| malformed_link("invalid original PR event ID"))?;
    Ok(PullRequestRoot {
        event_id,
        relay_hint: tag.get(2).filter(|hint| !hint.is_empty()).cloned(),
    })
}

fn parse_announcement(event: &Event) -> RepositoryAnnouncement {
    let first_value = |name: &str| {
        first_tag(event.tags(), name)
            .and_then(|tag| tag.get(1))
            .cloned()
    };
    let values = |name: &str| {
        first_tag(event.tags(), name)
            .map(|tag| tag.iter().skip(1).cloned().collect())
            .unwrap_or_default()
    };
    let maintainers = first_tag(event.tags(), "maintainers")
        .map(|tag| {
            tag.iter()
                .skip(1)
                .filter_map(|value| decode_hex_32(value))
                .collect()
        })
        .unwrap_or_default();
    let earliest_unique_commit = event
        .tags()
        .iter()
        .find(|tag| {
            tag.first().map(String::as_str) == Some("r")
                && tag.get(2).map(String::as_str) == Some("euc")
        })
        .and_then(|tag| tag.get(1))
        .cloned();
    RepositoryAnnouncement {
        event_id: *event.id(),
        created_at: event.created_at(),
        identifier: first_value("d").unwrap_or_default(),
        name: first_value("name"),
        description: first_value("description"),
        clone_urls: values("clone"),
        web_urls: values("web"),
        relays: values("relays"),
        earliest_unique_commit,
        maintainers,
        upstream: first_value("u"),
    }
}

fn required_single_tag<'a>(
    tags: &'a [Vec<String>],
    name: &str,
    description: &str,
) -> Result<&'a [String], GitNostrError> {
    single_tag(tags, name)
        .ok_or_else(|| malformed_link(format!("event must have exactly one {description} tag")))
}

fn single_tag<'a>(tags: &'a [Vec<String>], name: &str) -> Option<&'a [String]> {
    let mut found = None;
    for tag in tags {
        if tag.first().map(String::as_str) == Some(name) {
            if found.is_some() {
                return None;
            }
            found = Some(tag.as_slice());
        }
    }
    found
}

fn first_tag<'a>(tags: &'a [Vec<String>], name: &str) -> Option<&'a [String]> {
    tags.iter()
        .find(|tag| tag.first().map(String::as_str) == Some(name))
        .map(Vec::as_slice)
}

fn parse_tip(event: &Event) -> Option<Revision> {
    let commit = single_tag(event.tags(), "c")?;
    let clone = single_tag(event.tags(), "clone")?;
    if commit.len() != 2 || !valid_commit(commit.get(1)?) || clone.len() < 2 {
        return None;
    }
    Some(Revision {
        author: *event.pubkey(),
        event_id: *event.id(),
        commit: commit.get(1)?.clone(),
        clone_urls: clone.iter().skip(1).cloned().collect(),
        created_at: event.created_at(),
    })
}

fn tag_matches(tags: &[Vec<String>], name: &str, value: &str) -> bool {
    single_tag(tags, name)
        .and_then(|tag| tag.get(1))
        .is_some_and(|candidate| candidate == value)
}

fn decode_hex_32(raw: &str) -> Option<[u8; 32]> {
    if raw.len() != 64
        || !raw
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    hex::decode(raw).ok()?.try_into().ok()
}

fn valid_commit(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64)
        && commit
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_newer(created_at: u64, id: &[u8; 32], current_at: u64, current_id: &[u8; 32]) -> bool {
    created_at > current_at || (created_at == current_at && id < current_id)
}

fn malformed_link(message: impl Into<String>) -> GitNostrError {
    GitNostrError::MalformedRepositoryLink(message.into())
}

#[cfg(test)]
mod tests;
