use std::collections::BTreeMap;

use nostr::event::{EventBuilder, FinalizeEvent, Kind, Tag};
use nostr::key::{Keys, SecretKey};
use nostr::types::Timestamp;

use super::*;
use crate::{
    KIND_PULL_REQUEST, KIND_PULL_REQUEST_UPDATE, KIND_REPO_ANNOUNCEMENT, KIND_REPO_STATE,
    KIND_STATUS_APPLIED, KIND_STATUS_CLOSED, KIND_STATUS_DRAFT, KIND_STATUS_OPEN,
};

fn keys(last_byte: u8) -> Keys {
    let mut secret = [0u8; 32];
    secret[31] = last_byte;
    Keys::new(SecretKey::from_slice(&secret).expect("fixed test key is a valid scalar"))
}

fn tag<const N: usize>(values: [&str; N]) -> Vec<String> {
    values.into_iter().map(str::to_string).collect()
}

fn signed(key: &Keys, kind: u16, at: u64, tags: Vec<Vec<String>>) -> Event {
    let tags = tags
        .into_iter()
        .map(|values| Tag::parse(values).expect("test tags are nonempty"))
        .collect::<Vec<_>>();
    let event = EventBuilder::new(Kind::from(kind), "")
        .tags(tags)
        .custom_created_at(Timestamp::from_secs(at))
        .finalize(key)
        .expect("test event signs");
    event.verify().expect("test event id and signature verify");
    let json = event.try_as_json().expect("test event serializes");
    Event::from_json(&json).expect("signed test event verifies through hkask-nostr-core")
}

fn address(owner: &Keys, identifier: &str) -> String {
    format!("30617:{}:{identifier}", owner.public_key().to_hex())
}

fn repository(owner: &Keys) -> Repository {
    Repository::new(*owner.public_key().as_bytes(), "project").expect("repository id is valid")
}

fn state(key: &Keys, at: u64, mut tags: Vec<Vec<String>>) -> Event {
    tags.insert(0, tag(["d", "project"]));
    signed(key, KIND_REPO_STATE, at, tags)
}

#[test]
fn apply_separates_unrelated_events_from_malformed_links() {
    let owner = keys(1);
    let mut repo = repository(&owner);
    let other = address(&owner, "other");
    let target = address(&owner, "project");
    let root_id = hex::encode([1u8; 32]);
    let cases = vec![
        (
            "unrelated announcement",
            KIND_REPO_ANNOUNCEMENT,
            vec![tag(["d", "other"])],
            false,
        ),
        (
            "unrelated state",
            KIND_REPO_STATE,
            vec![tag(["d", "other"])],
            false,
        ),
        (
            "unrelated PR",
            KIND_PULL_REQUEST,
            vec![tag(["a", &other])],
            false,
        ),
        (
            "unrelated update",
            KIND_PULL_REQUEST_UPDATE,
            vec![tag(["a", &other]), tag(["E", &root_id])],
            false,
        ),
        ("unrelated kind", 1, vec![tag(["a", "invalid"])], false),
        (
            "empty identifier",
            KIND_REPO_ANNOUNCEMENT,
            vec![tag(["d", ""])],
            true,
        ),
        (
            "duplicate identifiers",
            KIND_REPO_STATE,
            vec![tag(["d", "project"]), tag(["d", "other"])],
            true,
        ),
        ("missing target", KIND_PULL_REQUEST, vec![], true),
        (
            "malformed target",
            KIND_PULL_REQUEST_UPDATE,
            vec![tag(["a", "invalid"])],
            true,
        ),
        (
            "duplicate targets",
            KIND_PULL_REQUEST,
            vec![tag(["a", &target]), tag(["a", &other])],
            true,
        ),
    ];

    for (index, (name, kind, tags, fails)) in cases.into_iter().enumerate() {
        let event = signed(&owner, kind, 100 + index as u64, tags);
        let result = repo.apply(&event);
        assert_eq!(result.is_err(), fails, "{name}: {result:?}");
        if fails {
            assert!(matches!(
                result,
                Err(GitNostrError::MalformedRepositoryLink(_))
            ));
        }
    }

    assert_eq!(repo.announcement(), None);
    assert!(repo.refs().is_empty());
    assert!(repo.pull_requests().is_empty());
    assert!(Repository::new(*owner.public_key().as_bytes(), "").is_err());
}

#[test]
fn refs_resolve_owner_state() {
    let owner = keys(1);
    let other = keys(2);
    let mut repo = repository(&owner);
    let commit = "a".repeat(40);
    let next = "b".repeat(64);
    assert!(repo.refs().is_empty());

    let older = state(
        &owner,
        10,
        vec![
            tag(["refs/heads/main", &commit]),
            tag(["refs/tags/v1", &next]),
            tag(["HEAD", "ref: refs/heads/main"]),
            tag(["refs/stage/main/head", &next]),
        ],
    );
    let newer = {
        let mut nonce = 0u64;
        loop {
            let candidate = state(
                &owner,
                10,
                vec![
                    tag(["refs/heads/main", &next]),
                    tag(["x-tie", &nonce.to_string()]),
                ],
            );
            if candidate.id() < older.id() {
                break candidate;
            }
            nonce += 1;
            assert!(nonce < 128, "failed to construct a lower-id tie fixture");
        }
    };
    assert!(newer.id() < older.id());

    repo.apply(&older).expect("initial owner state applies");
    let initial = BTreeMap::from([
        (
            "refs/heads/main".to_string(),
            Ref {
                commit: commit.clone(),
                event_id: *older.id(),
            },
        ),
        (
            "refs/tags/v1".to_string(),
            Ref {
                commit: next.clone(),
                event_id: *older.id(),
            },
        ),
    ]);
    assert_eq!(repo.refs(), initial);

    let mut detached = repo.refs();
    detached.remove("refs/tags/v1");
    assert_eq!(repo.refs(), initial);

    repo.apply(&state(&other, 30, vec![tag(["refs/heads/main", &next])]))
        .expect("non-owner state is unrelated");
    assert_eq!(repo.refs(), initial);

    repo.apply(&newer).expect("lower id wins the timestamp tie");
    repo.apply(&older).expect("older tie loser is idempotent");
    let replaced = BTreeMap::from([(
        "refs/heads/main".to_string(),
        Ref {
            commit: next.clone(),
            event_id: *newer.id(),
        },
    )]);
    assert_eq!(repo.refs(), replaced);

    let invalid_commit = state(&owner, 40, vec![tag(["refs/heads/main", "invalid"])]);
    assert!(matches!(
        repo.apply(&invalid_commit),
        Err(GitNostrError::InvalidCommitId(_))
    ));
    assert_eq!(repo.refs(), replaced);

    let duplicate = state(
        &owner,
        41,
        vec![
            tag(["refs/heads/main", &commit]),
            tag(["refs/heads/main", &next]),
        ],
    );
    assert!(matches!(
        repo.apply(&duplicate),
        Err(GitNostrError::InvalidRef(_))
    ));
    assert_eq!(repo.refs(), replaced);

    let empty_name = state(&owner, 42, vec![tag(["refs/heads/", &commit])]);
    assert!(matches!(
        repo.apply(&empty_name),
        Err(GitNostrError::InvalidRef(_))
    ));
    assert_eq!(repo.refs(), replaced);

    let missing_commit = state(&owner, 43, vec![tag(["refs/heads/main"])]);
    assert!(matches!(
        repo.apply(&missing_commit),
        Err(GitNostrError::InvalidCommitId(_))
    ));
    assert_eq!(repo.refs(), replaced);

    repo.apply(&state(&owner, 50, vec![]))
        .expect("empty newer state clears refs");
    assert!(repo.refs().is_empty());
}

#[test]
fn announcement_exposes_metadata_and_uses_owner_tie_order() {
    let owner = keys(1);
    let other = keys(2);
    let maintainer = keys(4);
    let mut repo = repository(&owner);
    let maintainer_hex = maintainer.public_key().to_hex();
    let euc = "c".repeat(40);
    let upstream = address(&other, "upstream");
    let first = signed(
        &owner,
        KIND_REPO_ANNOUNCEMENT,
        10,
        vec![
            tag(["d", "project"]),
            tag(["name", "Project"]),
            tag(["description", "A test repository"]),
            tag([
                "clone",
                "https://git.example/project",
                "ssh://git.example/project",
            ]),
            tag(["relays", "wss://relay.one", "wss://relay.two"]),
            tag(["r", &euc, "euc"]),
            tag(["maintainers", &maintainer_hex, "not-a-public-key"]),
            tag(["u", &upstream]),
        ],
    );
    repo.apply(&first).expect("owner announcement applies");

    let expected = RepositoryAnnouncement {
        event_id: *first.id(),
        created_at: 10,
        identifier: "project".to_string(),
        name: Some("Project".to_string()),
        description: Some("A test repository".to_string()),
        clone_urls: vec![
            "https://git.example/project".to_string(),
            "ssh://git.example/project".to_string(),
        ],
        web_urls: Vec::new(),
        relays: vec!["wss://relay.one".to_string(), "wss://relay.two".to_string()],
        earliest_unique_commit: Some(euc),
        maintainers: vec![*maintainer.public_key().as_bytes()],
        upstream: Some(upstream),
    };
    assert_eq!(repo.announcement(), Some(expected.clone()));

    let mut detached = repo.announcement().expect("announcement remains available");
    detached.clone_urls[0] = "modified".to_string();
    detached.relays[0] = "modified".to_string();
    detached.maintainers.clear();
    assert_eq!(repo.announcement(), Some(expected));

    let second = {
        let mut nonce = 0u64;
        loop {
            let candidate = signed(
                &owner,
                KIND_REPO_ANNOUNCEMENT,
                10,
                vec![
                    tag(["d", "project"]),
                    tag(["name", "Second"]),
                    tag(["x-tie", &nonce.to_string()]),
                ],
            );
            if candidate.id() < first.id() {
                break candidate;
            }
            nonce += 1;
            assert!(nonce < 128, "failed to construct a lower-id tie fixture");
        }
    };
    repo.apply(&second)
        .expect("lower id wins the announcement tie");
    repo.apply(&first)
        .expect("tie loser does not replace the winner");
    repo.apply(&signed(
        &other,
        KIND_REPO_ANNOUNCEMENT,
        100,
        vec![tag(["d", "project"]), tag(["name", "Intruder"])],
    ))
    .expect("non-owner announcement is ignored");
    assert_eq!(repo.announcement().map(|a| a.event_id), Some(*second.id()));
    assert_eq!(
        repo.announcement().and_then(|a| a.name),
        Some("Second".to_string())
    );

    let malformed = signed(
        &owner,
        KIND_REPO_ANNOUNCEMENT,
        101,
        vec![tag(["d", "project"]), tag(["d", "other"])],
    );
    assert!(repo.apply(&malformed).is_err());
    assert_eq!(repo.announcement().map(|a| a.event_id), Some(*second.id()));
}

#[test]
fn pull_requests_ignore_nonstandard_grants() {
    let owner = keys(1);
    let author = keys(2);
    let delegate = keys(3);
    let maintainer = keys(4);
    let mut repo = repository(&owner);
    let address = address(&owner, "project");
    let author_hex = author.public_key().to_hex();
    let root = signed(
        &author,
        KIND_PULL_REQUEST,
        10,
        vec![
            tag(["a", &address]),
            tag(["branch-name", "topic"]),
            tag(["c", &"a".repeat(40)]),
            tag(["clone", "https://git.example/original"]),
        ],
    );
    let root_hex = hex::encode(root.id());
    let update = |key: &Keys, digit: &str, at: u64| {
        signed(
            key,
            KIND_PULL_REQUEST_UPDATE,
            at,
            vec![
                tag(["a", &address]),
                tag(["E", &root_hex]),
                tag(["P", &author_hex]),
                tag(["branch-name", "other"]),
                tag(["c", &digit.repeat(40)]),
                tag(["clone", "https://git.example/update"]),
            ],
        )
    };

    repo.apply(&update(&delegate, "b", 25))
        .expect("unauthorized out-of-order update is stored without creating a PR");
    repo.apply(&update(&maintainer, "d", 25))
        .expect("maintainer update is stored before authorization is known");
    let author_update = update(&author, "c", 20);
    let owner_update = update(&owner, "e", 20);
    repo.apply(&author_update).expect("author update applies");
    repo.apply(&owner_update).expect("owner update applies");
    let maintainer_status = signed(
        &maintainer,
        KIND_STATUS_DRAFT,
        30,
        vec![tag(["e", &root_hex, "", "root"])],
    );
    repo.apply(&maintainer_status)
        .expect("out-of-order maintainer status is stored");
    repo.apply(&signed(
        &delegate,
        KIND_STATUS_CLOSED,
        35,
        vec![tag(["e", &root_hex, "", "root"])],
    ))
    .expect("unauthorized status is stored without creating a PR");
    assert!(repo.pull_requests().is_empty());

    repo.apply(&root).expect("original PR root applies");
    let want_revision = *std::cmp::min(author_update.id(), owner_update.id());
    let want_commit = if author_update.id() < owner_update.id() {
        "c".repeat(40)
    } else {
        "e".repeat(40)
    };
    let requests = repo.pull_requests();
    let before = requests.get(root.id()).expect("root creates the PR");
    assert_eq!(before.author, *author.public_key().as_bytes());
    assert_eq!(before.created_at, 10);
    assert_eq!(before.branch_name, Some("topic".to_string()));
    let revision = before
        .revision
        .as_ref()
        .expect("eligible update supplies a tip");
    assert_eq!(revision.event_id, want_revision);
    assert_eq!(revision.commit, want_commit);
    assert_eq!(revision.created_at, 20);
    assert_eq!(
        before.status,
        Status {
            kind: KIND_STATUS_OPEN,
            event_id: None,
            created_at: 10
        }
    );

    repo.apply(&signed(
        &owner,
        KIND_REPO_ANNOUNCEMENT,
        40,
        vec![
            tag(["d", "project"]),
            tag(["maintainers", &maintainer.public_key().to_hex()]),
            tag(["permissions", "1"]),
            tag([
                "permission",
                &delegate.public_key().to_hex(),
                "update-pr",
                "*",
            ]),
            tag([
                "permission",
                &delegate.public_key().to_hex(),
                "set-status",
                "lifecycle",
            ]),
        ],
    ))
    .expect("announcement activates only standard maintainer status rights");
    let requests = repo.pull_requests();
    let effective = requests.get(root.id()).expect("PR remains available");
    assert_eq!(effective.event_id, *root.id());
    assert_eq!(effective.branch_name, Some("topic".to_string()));
    assert_eq!(
        effective.revision.as_ref().map(|r| r.event_id),
        Some(want_revision)
    );
    assert_eq!(
        effective.status,
        Status {
            kind: KIND_STATUS_DRAFT,
            event_id: Some(*maintainer_status.id()),
            created_at: 30,
        }
    );
    assert!(!repo.can_update_pr(root.id(), delegate.public_key().as_bytes()));
    assert!(!repo.can_update_pr(root.id(), maintainer.public_key().as_bytes()));
    assert!(repo.can_update_pr(root.id(), author.public_key().as_bytes()));
    assert!(repo.can_update_pr(root.id(), owner.public_key().as_bytes()));

    let mut detached = repo.pull_requests();
    let detached_pr = detached.get_mut(root.id()).expect("detached PR exists");
    detached_pr
        .revision
        .as_mut()
        .expect("revision exists")
        .clone_urls[0] = "modified".to_string();
    detached_pr.status.event_id = Some([9u8; 32]);
    let current = repo.pull_requests();
    let current_pr = current.get(root.id()).expect("current PR exists");
    assert_eq!(
        current_pr
            .revision
            .as_ref()
            .expect("revision exists")
            .clone_urls[0],
        "https://git.example/update"
    );
    assert_eq!(current_pr.status.event_id, Some(*maintainer_status.id()));

    let lifecycle_link = || vec![tag(["e", &root_hex, "", "root"])];
    repo.apply(&signed(
        &maintainer,
        KIND_STATUS_CLOSED,
        45,
        lifecycle_link(),
    ))
    .expect("maintainer may close");
    assert!(!repo.can_update_pr(root.id(), author.public_key().as_bytes()));
    assert!(!repo.can_update_pr(root.id(), owner.public_key().as_bytes()));
    repo.apply(&signed(&author, KIND_STATUS_OPEN, 46, lifecycle_link()))
        .expect("author may reopen");
    assert!(repo.can_update_pr(root.id(), author.public_key().as_bytes()));
    repo.apply(&signed(&owner, KIND_STATUS_APPLIED, 47, lifecycle_link()))
        .expect("owner may mark applied");
    assert!(!repo.can_update_pr(root.id(), author.public_key().as_bytes()));
    assert!(!repo.can_update_pr(root.id(), owner.public_key().as_bytes()));
}

#[test]
fn pull_request_revisions_respect_terminal_intervals_and_reopen() {
    let owner = keys(1);
    let author = keys(2);
    let mut repo = repository(&owner);
    let address = address(&owner, "project");
    let root = signed(
        &author,
        KIND_PULL_REQUEST,
        10,
        vec![
            tag(["a", &address]),
            tag(["c", &"a".repeat(40)]),
            tag(["clone", "https://git.example/original"]),
        ],
    );
    repo.apply(&root).expect("root applies");
    let root_hex = hex::encode(root.id());
    let author_hex = author.public_key().to_hex();
    let update = |digit: &str, at: u64| {
        signed(
            &author,
            KIND_PULL_REQUEST_UPDATE,
            at,
            vec![
                tag(["a", &address]),
                tag(["E", &root_hex]),
                tag(["P", &author_hex]),
                tag(["c", &digit.repeat(40)]),
                tag(["clone", "https://git.example/update"]),
            ],
        )
    };
    let current_revision = |repo: &Repository| {
        let requests = repo.pull_requests();
        requests
            .get(root.id())
            .and_then(|pr| pr.revision.as_ref())
            .map(|revision| revision.event_id)
    };
    let lifecycle_link = || vec![tag(["e", &root_hex, "", "root"])];

    let initial = update("b", 20);
    repo.apply(&initial).expect("initial update applies");
    assert_eq!(current_revision(&repo), Some(*initial.id()));

    repo.apply(&signed(&owner, KIND_STATUS_CLOSED, 30, lifecycle_link()))
        .expect("owner closes the PR");
    let during_close = update("c", 40);
    repo.apply(&during_close)
        .expect("update during a closed interval is stored");
    assert!(!repo.can_update_pr(root.id(), author.public_key().as_bytes()));
    assert_eq!(
        current_revision(&repo),
        Some(*initial.id()),
        "an update received while closed must not advance the revision"
    );

    repo.apply(&signed(&author, KIND_STATUS_OPEN, 50, lifecycle_link()))
        .expect("author reopens the PR");
    assert!(repo.can_update_pr(root.id(), author.public_key().as_bytes()));
    assert_eq!(
        current_revision(&repo),
        Some(*initial.id()),
        "reopening must not revive an update received while closed"
    );

    let after_reopen = update("d", 60);
    repo.apply(&after_reopen)
        .expect("new update after reopening applies");
    assert_eq!(current_revision(&repo), Some(*after_reopen.id()));

    repo.apply(&signed(&owner, KIND_STATUS_APPLIED, 70, lifecycle_link()))
        .expect("owner marks the PR applied");
    let after_applied = update("e", 80);
    repo.apply(&after_applied)
        .expect("update after applied status is stored");
    assert!(!repo.can_update_pr(root.id(), author.public_key().as_bytes()));
    assert_eq!(
        current_revision(&repo),
        Some(*after_reopen.id()),
        "an update received after applied status must not advance the revision"
    );
}

#[test]
fn pull_request_status_ties_use_lowest_event_id() {
    let owner = keys(1);
    let author = keys(2);
    let delegate = keys(3);
    let mut repo = repository(&owner);
    let address = address(&owner, "project");
    let root = signed(
        &author,
        KIND_PULL_REQUEST,
        1,
        vec![
            tag(["a", &address]),
            tag(["c", &"a".repeat(40)]),
            tag(["clone", "https://git.example/original"]),
        ],
    );
    repo.apply(&root).expect("root applies");
    let root_hex = hex::encode(root.id());
    let owner_status = signed(
        &owner,
        KIND_STATUS_CLOSED,
        2,
        vec![tag(["e", &root_hex, "", "root"])],
    );
    let author_status = signed(
        &author,
        KIND_STATUS_DRAFT,
        2,
        vec![tag(["e", &root_hex, "", "root"])],
    );
    let (higher, lower) = if owner_status.id() > author_status.id() {
        (owner_status, author_status)
    } else {
        (author_status, owner_status)
    };
    repo.apply(&higher).expect("higher-id status applies first");
    repo.apply(&lower).expect("lower-id status wins the tie");
    repo.apply(&signed(
        &delegate,
        KIND_STATUS_OPEN,
        3,
        vec![tag(["e", &root_hex, "", "root"])],
    ))
    .expect("unauthorized newer status is ignored");
    let requests = repo.pull_requests();
    let status = &requests.get(root.id()).expect("PR exists").status;
    assert_eq!(status.event_id, Some(*lower.id()));
    assert_eq!(status.kind, lower.kind());
    assert_eq!(status.created_at, 2);
}

#[test]
fn pull_request_target() {
    let owner = keys(1);
    let target = address(&owner, "project");
    let relay = "wss://relay.example";
    for kind in [KIND_PULL_REQUEST, KIND_PULL_REQUEST_UPDATE] {
        let event = signed(&owner, kind, 10, vec![tag(["a", &target, relay])]);
        let parsed = super::pull_request_target(&event).expect("target parses");
        assert_eq!(parsed.coordinate.as_str(), target);
        assert_eq!(parsed.relay_hint, Some(relay.to_string()));
    }
    for hint in [None, Some("")] {
        let event = signed(
            &owner,
            KIND_PULL_REQUEST,
            11,
            vec![match hint {
                Some(hint) => tag(["a", &target, hint]),
                None => tag(["a", &target]),
            }],
        );
        assert_eq!(
            super::pull_request_target(&event)
                .expect("target without an effective hint parses")
                .relay_hint,
            None
        );
    }

    let invalid = vec![
        (KIND_REPO_ANNOUNCEMENT, vec![tag(["a", &target, relay])]),
        (KIND_PULL_REQUEST, vec![]),
        (
            KIND_PULL_REQUEST,
            vec![tag(["a", &target]), tag(["a", &target])],
        ),
        (KIND_PULL_REQUEST, vec![tag(["a", "invalid"])]),
        (KIND_PULL_REQUEST, vec![tag(["a", &format!(" {target} ")])]),
    ];
    for (index, (kind, tags)) in invalid.into_iter().enumerate() {
        let event = signed(&owner, kind, 20 + index as u64, tags);
        assert!(super::pull_request_target(&event).is_err());
    }
}

#[test]
fn pull_request_update_root() {
    let owner = keys(1);
    let root_id = [1u8; 32];
    let root_hex = hex::encode(root_id);
    let relay = "wss://relay.example";
    for hint in [Some(relay), None, Some("")] {
        let event = signed(
            &owner,
            KIND_PULL_REQUEST_UPDATE,
            10,
            vec![match hint {
                Some(hint) => tag(["E", &root_hex, hint]),
                None => tag(["E", &root_hex]),
            }],
        );
        let parsed = super::pull_request_update_root(&event).expect("update root parses");
        assert_eq!(parsed.event_id, root_id);
        assert_eq!(
            parsed.relay_hint,
            hint.filter(|hint| !hint.is_empty()).map(str::to_string)
        );
    }

    let invalid = vec![
        (KIND_PULL_REQUEST, vec![tag(["E", &root_hex, relay])]),
        (KIND_PULL_REQUEST_UPDATE, vec![]),
        (
            KIND_PULL_REQUEST_UPDATE,
            vec![tag(["E", &root_hex]), tag(["E", &root_hex])],
        ),
        (KIND_PULL_REQUEST_UPDATE, vec![tag(["E", "invalid"])]),
        (KIND_PULL_REQUEST_UPDATE, vec![tag(["e", &root_hex])]),
        (
            KIND_PULL_REQUEST_UPDATE,
            vec![tag(["E", &"ab".repeat(32).to_uppercase()])],
        ),
    ];
    for (index, (kind, tags)) in invalid.into_iter().enumerate() {
        let event = signed(&owner, kind, 20 + index as u64, tags);
        assert!(super::pull_request_update_root(&event).is_err());
    }
}

#[test]
fn malformed_update_links_and_tips_preserve_existing_pr() {
    let owner = keys(1);
    let author = keys(2);
    let mut repo = repository(&owner);
    let address = address(&owner, "project");
    let root = signed(
        &author,
        KIND_PULL_REQUEST,
        10,
        vec![
            tag(["a", &address]),
            tag(["c", &"a".repeat(40)]),
            tag(["clone", "https://git.example/original"]),
        ],
    );
    repo.apply(&root).expect("root applies");
    let original = repo.pull_requests();
    let root_hex = hex::encode(root.id());
    let author_hex = author.public_key().to_hex();

    for (index, root_tags) in [
        vec![tag(["E", &root_hex]), tag(["E", &root_hex])],
        vec![tag(["E", "invalid"])],
    ]
    .into_iter()
    .enumerate()
    {
        let mut tags = vec![tag(["a", &address])];
        tags.extend(root_tags);
        let update = signed(&owner, KIND_PULL_REQUEST_UPDATE, 20 + index as u64, tags);
        assert!(matches!(
            repo.apply(&update),
            Err(GitNostrError::MalformedRepositoryLink(_))
        ));
        assert_eq!(repo.pull_requests(), original);
    }

    let invalid_tip = signed(
        &owner,
        KIND_PULL_REQUEST_UPDATE,
        30,
        vec![
            tag(["a", &address]),
            tag(["E", &root_hex]),
            tag(["P", &author_hex]),
            tag(["c", "invalid"]),
            tag(["clone", "https://git.example/update"]),
        ],
    );
    repo.apply(&invalid_tip)
        .expect("malformed tip is not a revision");
    assert_eq!(repo.pull_requests(), original);

    let wrong_author_link = signed(
        &owner,
        KIND_PULL_REQUEST_UPDATE,
        31,
        vec![
            tag(["a", &address]),
            tag(["E", &root_hex]),
            tag(["P", &owner.public_key().to_hex()]),
            tag(["c", &"b".repeat(40)]),
            tag(["clone", "https://git.example/update"]),
        ],
    );
    repo.apply(&wrong_author_link)
        .expect("update naming the wrong root author is ineligible");
    assert_eq!(repo.pull_requests(), original);
}
