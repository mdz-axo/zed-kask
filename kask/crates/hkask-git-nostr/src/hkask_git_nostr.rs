#![forbid(unsafe_code)]
//! NIP-34 Git-on-Nostr control plane for `zed-kask`.
//!
//! Deep module (`DM-1: EXTRACT`, `DM-2: <= 5 public functions`, 1 unified error
//! enum, 1 validated config struct). Decouples `repository_identity` (NIP-34
//! signed Nostr events) from `repository_object_store` (backing Git host) and
//! enforces the Private-vs-Public relay and URL leak gate before any event
//! reaches the editor signer (`kask_bridge::nostr_signing`).
//!
//! Holds no secret keys and depends on no Zed crates (§13.1).
//!
//! **Reference model:** NIP-34 (`git` stuff), public domain, held in
//! `zk-ref-open` as `nostr-nip-34.md`.

mod nip34;
mod repository;
mod url_parse;

pub use nip34::{UpstreamForkCoordinate, classify_upstream_fork_coordinate};
pub use repository::{
    PullRequest, PullRequestRoot, PullRequestTarget, Ref, Repository, RepositoryAnnouncement,
    Revision, Status, pull_request_target, pull_request_update_root,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

// NIP-34 kinds and limits are single-sourced in `hkask-nostr-core`;
// re-exported here so existing callers keep their local names.
pub use hkask_nostr_core::{
    KIND_GIT_SERVICE_LIST, KIND_ISSUE, KIND_PATCH, KIND_PULL_REQUEST, KIND_PULL_REQUEST_UPDATE,
    KIND_REPO_ANNOUNCEMENT, KIND_REPO_STATE, KIND_STATUS_APPLIED, KIND_STATUS_CLOSED,
    KIND_STATUS_DRAFT, KIND_STATUS_OPEN, MAX_PATCH_BYTES,
};

// Local PR publication resource bounds; NIP-34 does not mandate these values.
/// Maximum Markdown body size.
pub const MAX_PULL_REQUEST_BODY_BYTES: usize = 32 * 1024;
/// Maximum subject size after trimming.
pub const MAX_PULL_REQUEST_SUBJECT_BYTES: usize = 256;
/// Maximum optional branch-name size after trimming.
pub const MAX_PULL_REQUEST_BRANCH_BYTES: usize = 256;
/// Maximum size of one clone URL after trimming.
pub const MAX_PULL_REQUEST_CLONE_URL_BYTES: usize = 2_048;
/// Maximum number of clone URLs.
pub const MAX_PULL_REQUEST_CLONE_URLS: usize = 8;
/// Maximum combined size of variable PR fields.
pub const MAX_PULL_REQUEST_AGGREGATE_BYTES: usize = 40 * 1024;

/// Visibility mode for a Git-on-Nostr connection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionVisibility {
    /// Publish NIP-34 events strictly to local/private relays; refuse public broadcast.
    #[default]
    Private,
    /// Publish NIP-34 events to configured public Git relays (and require public URLs).
    Public,
}

/// Unified error enum for `hkask-git-nostr`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum GitNostrError {
    #[error("invalid nostr:// remote URL: {0}")]
    InvalidNostrUrl(String),
    #[error("invalid repository identifier: {0}")]
    InvalidRepoId(String),
    #[error("invalid commit id (expected 40- or 64-char lowercase hex): {0}")]
    InvalidCommitId(String),
    #[error("invalid public key or event id (expected 64-char lowercase hex): {0}")]
    InvalidPubkey(String),
    #[error("invalid Git ref name: {0}")]
    InvalidRef(String),
    #[error("invalid clone or web URL: {0}")]
    InvalidCloneUrl(String),
    #[error("invalid relay URL: {0}")]
    InvalidRelayUrl(String),
    #[error("missing required field: {0}")]
    MissingField(&'static str),
    #[error(
        "patch size ({bytes} bytes) exceeds NIP-34 60 KiB limit ({limit} bytes); use a pull request (kind: 1618) instead"
    )]
    PatchTooLarge { bytes: usize, limit: usize },
    #[error("pull request {field} is {bytes} bytes, over the maximum of {limit} bytes")]
    PullRequestFieldTooLarge {
        field: &'static str,
        bytes: usize,
        limit: usize,
    },
    #[error("pull request clone_urls has {count} entries, over the maximum of {limit}")]
    TooManyPullRequestCloneUrls { count: usize, limit: usize },
    #[error("visibility leak blocked: {reason}")]
    VisibilityLeakBlocked { reason: String },
    #[error("no target relays configured for {0:?} connection")]
    NoTargetRelays(ConnectionVisibility),
    #[error("unsupported NIP-34 event kind: {0}")]
    UnsupportedKind(u16),
    #[error("malformed NIP-34 repository link: {0}")]
    MalformedRepositoryLink(String),
}

/// Validated routing configuration for `hkask-git-nostr`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitNostrConfig {
    /// Loopback URL of the local relay (`ws://127.0.0.1:<port>`), if running.
    pub local_relay_url: Option<String>,
    /// Public `wss://` relays for Public NIP-34 connections.
    pub public_relays: Vec<String>,
    /// Additional private relays for Private NIP-34 connections.
    pub private_relays: Vec<String>,
}

/// Owner component of a named `nostr://` remote URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NostrRemoteOwner {
    Npub { npub: String, pubkey_hex: String },
    Nip05(String),
}

/// Parsed NIP-34 `nostr://` clone URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NostrRemoteRef {
    Address {
        naddr: String,
    },
    Named {
        owner: NostrRemoteOwner,
        relay_hint: Option<String>,
        identifier: String,
    },
}

/// Validated NIP-34 repository coordinate (`30617:<owner-pubkey>:<repo-id>`).
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct RepositoryCoordinate(String);

impl<'de> Deserialize<'de> for RepositoryCoordinate {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

impl RepositoryCoordinate {
    /// Construct a coordinate from a lowercase hex owner pubkey and repository id.
    pub fn new(owner_pubkey_hex: &str, repo_id: &str) -> Result<Self, GitNostrError> {
        let owner = nip34::validate_hex_pubkey(owner_pubkey_hex)?;
        let repo_id = nip34::validate_repo_id(repo_id)?;
        Ok(Self(format!("30617:{owner}:{repo_id}")))
    }

    /// Construct a coordinate from an npub owner and repository id.
    pub fn from_npub(npub: &str, repo_id: &str) -> Result<Self, GitNostrError> {
        let pubkey = hkask_nostr_core::decode_npub(npub)
            .map_err(|_| GitNostrError::InvalidPubkey(npub.to_string()))?;
        Self::new(&hex::encode(pubkey), repo_id)
    }

    /// Parse and validate a full repository coordinate.
    pub fn parse(raw: &str) -> Result<Self, GitNostrError> {
        nip34::validate_repo_address(raw).map(Self)
    }

    /// The repository owner's lowercase hex public key.
    pub fn owner_pubkey_hex(&self) -> &str {
        self.0
            .strip_prefix("30617:")
            .and_then(|rest| rest.split_once(':').map(|(owner, _)| owner))
            .unwrap_or_default()
    }

    /// The repository identifier (`d` tag).
    pub fn repo_id(&self) -> &str {
        self.0
            .strip_prefix("30617:")
            .and_then(|rest| rest.split_once(':').map(|(_, repo_id)| repo_id))
            .unwrap_or_default()
    }

    /// The full coordinate string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for RepositoryCoordinate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Input for building a NIP-34 `kind: 30617` repository announcement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoAnnouncementInput {
    pub repo_id: String,
    pub visibility: ConnectionVisibility,
    pub name: Option<String>,
    pub description: Option<String>,
    pub clone_urls: Vec<String>,
    pub web_urls: Vec<String>,
    pub relays_override: Vec<String>,
    pub earliest_unique_commit: Option<String>,
    pub maintainers: Vec<String>,
    pub upstream_fork: Option<String>,
    pub hashtags: Vec<String>,
}

/// Input for building a NIP-34 `kind: 30618` repository state event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoStateInput {
    pub repo_id: String,
    pub visibility: ConnectionVisibility,
    pub refs: Vec<(String, String)>,
    pub head_branch: Option<String>,
    pub relays_override: Vec<String>,
}

/// Contribution payload for `build_contribution`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContributionKind {
    Patch {
        patch_body: String,
        commit_id: Option<String>,
        is_root: bool,
        /// Marks a revision root (`t: root-revision`) rather than a series root.
        is_root_revision: bool,
        /// Previous patch event for the `e` reply link, if any.
        predecessor_event_id: Option<String>,
        /// Optional relay hint for the predecessor link.
        predecessor_relay: Option<String>,
    },
    PullRequest {
        subject: String,
        body_markdown: String,
        tip_commit: String,
        clone_urls: Vec<String>,
        branch_name: Option<String>,
        merge_base: Option<String>,
    },
    PullRequestUpdate {
        pr_event_id: String,
        pr_author_pubkey: String,
        tip_commit: String,
        clone_urls: Vec<String>,
        merge_base: Option<String>,
    },
}

impl ContributionKind {
    /// Enforce local publication resource bounds before relay or signing work.
    pub fn validate_bounds(&self) -> Result<(), GitNostrError> {
        nip34::validate_contribution_bounds(self)
    }
}

/// Input for building a NIP-34 patch (`1617`), PR (`1618`), or PR update (`1619`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContributionInput {
    pub repo_address: String,
    pub repo_owner_pubkey: String,
    pub earliest_unique_commit: Option<String>,
    pub visibility: ConnectionVisibility,
    pub relays_override: Vec<String>,
    pub kind: ContributionKind,
}

/// Unsigned NIP-34 event ready for editor-gated signing (`kask_bridge::nostr_signing`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsignedNip34Event {
    pub kind: u16,
    pub content: String,
    pub tags: Vec<Vec<String>>,
    pub visibility: ConnectionVisibility,
    pub target_relays: Vec<String>,
}

/// 1. Parse a NIP-34 `nostr://` clone URL (`naddr`, `owner/id`, or `owner/relay-hint/id`).
pub fn parse_nostr_remote(url: &str) -> Result<NostrRemoteRef, GitNostrError> {
    url_parse::parse_nostr_remote_url(url)
}

/// Normalize a GitHub HTTPS or SSH remote URL into a credential-free
/// `https://github.com/<owner>/<repo>.git` clone URL for a NIP-34 `kind: 30617`
/// announcement.
pub fn normalize_github_clone_url(remote_url: &str) -> Option<String> {
    url_parse::normalize_github_clone_url(remote_url)
}

/// 2. Build an unsigned NIP-34 `kind: 30617` repository announcement under visibility leak gates.
pub fn build_repo_announcement(
    spec: RepoAnnouncementInput,
    cfg: &GitNostrConfig,
) -> Result<UnsignedNip34Event, GitNostrError> {
    nip34::build_announcement(spec, cfg)
}

/// 3. Build an unsigned NIP-34 `kind: 30618` repository ref-state event under visibility leak gates.
pub fn build_repo_state(
    spec: RepoStateInput,
    cfg: &GitNostrConfig,
) -> Result<UnsignedNip34Event, GitNostrError> {
    nip34::build_state(spec, cfg)
}

/// 4. Build an unsigned NIP-34 patch (`1617`), PR (`1618`), or PR update (`1619`).
pub fn build_contribution(
    spec: ContributionInput,
    cfg: &GitNostrConfig,
) -> Result<UnsignedNip34Event, GitNostrError> {
    nip34::build_contribution(spec, cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    const SAMPLE_PUBKEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn sample_cfg() -> GitNostrConfig {
        GitNostrConfig {
            local_relay_url: Some("ws://127.0.0.1:7447".to_string()),
            public_relays: vec!["wss://relay.ngit.dev".to_string()],
            private_relays: vec!["wss://private.tailnet.ts.net".to_string()],
        }
    }

    #[test]
    fn parses_nip34_nostr_remote_urls() {
        let bare_domain = parse_nostr_remote("nostr://purplekarrot.net/git-nostr")
            .expect("bare NIP-05 domain parses");
        assert_eq!(
            bare_domain,
            NostrRemoteRef::Named {
                owner: NostrRemoteOwner::Nip05("purplekarrot.net".to_string()),
                relay_hint: None,
                identifier: "git-nostr".to_string(),
            }
        );

        let with_relay =
            parse_nostr_remote("nostr://danconwaydev.com/ws%3A%2F%2Flocalhost%3A7334/my%20repo")
                .expect("percent-encoded relay hint and id parse");
        assert_eq!(
            with_relay,
            NostrRemoteRef::Named {
                owner: NostrRemoteOwner::Nip05("danconwaydev.com".to_string()),
                relay_hint: Some("ws://localhost:7334".to_string()),
                identifier: "my repo".to_string(),
            }
        );

        let host_relay = parse_nostr_remote("nostr://alice@example.com/relay.ngit.dev/project")
            .expect("bare relay host normalizes to wss://");
        assert_eq!(
            host_relay,
            NostrRemoteRef::Named {
                owner: NostrRemoteOwner::Nip05("alice@example.com".to_string()),
                relay_hint: Some("wss://relay.ngit.dev".to_string()),
                identifier: "project".to_string(),
            }
        );

        assert!(parse_nostr_remote("https://github.com/org/repo").is_err());
    }

    #[test]
    fn normalizes_github_clone_urls_and_rejects_credentials_or_invalid_segments() {
        assert_eq!(
            normalize_github_clone_url("git@github.com:zed-industries/zed.git"),
            Some("https://github.com/zed-industries/zed.git".to_string())
        );
        assert_eq!(
            normalize_github_clone_url("git@GITHUB.COM:Owner/Repo"),
            Some("https://github.com/Owner/Repo.git".to_string())
        );
        assert_eq!(
            normalize_github_clone_url("ssh://git@github.com:22/owner/repo"),
            Some("https://github.com/owner/repo.git".to_string())
        );
        assert_eq!(
            normalize_github_clone_url("HTTPS://GitHub.com/owner/repo/"),
            Some("https://github.com/owner/repo.git".to_string())
        );
        assert_eq!(
            normalize_github_clone_url("https://user:pass@github.com/owner/repo.git"),
            None
        );
        assert_eq!(
            normalize_github_clone_url("https://github.com/owner/my repo"),
            None
        );
        assert_eq!(
            normalize_github_clone_url("nostr://purplekarrot.net/git-nostr"),
            None
        );
    }

    #[test]
    fn private_announcement_stays_on_private_relays_and_blocks_public_leak() {
        let cfg = sample_cfg();
        let private_ok = build_repo_announcement(
            RepoAnnouncementInput {
                repo_id: "my-local-repo".to_string(),
                visibility: ConnectionVisibility::Private,
                name: Some("My Local Repo".to_string()),
                description: None,
                clone_urls: vec!["http://127.0.0.1:8080/npub1abc/my-local-repo.git".to_string()],
                web_urls: vec![],
                relays_override: vec![],
                earliest_unique_commit: Some(SAMPLE_COMMIT.to_string()),
                maintainers: vec![],
                upstream_fork: None,
                hashtags: vec![],
            },
            &cfg,
        )
        .expect("private announcement builds with loopback clone URL");
        assert_eq!(private_ok.kind, KIND_REPO_ANNOUNCEMENT);
        assert_eq!(
            private_ok.target_relays,
            vec!["ws://127.0.0.1:7447", "wss://private.tailnet.ts.net"]
        );

        let leak = build_repo_announcement(
            RepoAnnouncementInput {
                repo_id: "my-local-repo".to_string(),
                visibility: ConnectionVisibility::Private,
                name: None,
                description: None,
                clone_urls: vec!["http://127.0.0.1:8080/repo.git".to_string()],
                web_urls: vec![],
                relays_override: vec!["wss://relay.ngit.dev".to_string()],
                earliest_unique_commit: None,
                maintainers: vec![],
                upstream_fork: None,
                hashtags: vec![],
            },
            &cfg,
        );
        assert!(
            matches!(leak, Err(GitNostrError::VisibilityLeakBlocked { .. })),
            "private connection must refuse publishing to configured public relay"
        );

        // Canonical-spelling variants of the same public relay must not
        // evade the gate (trailing root dot + explicit default port).
        let canonical_spelling_leak = build_repo_announcement(
            RepoAnnouncementInput {
                repo_id: "my-local-repo".to_string(),
                visibility: ConnectionVisibility::Private,
                name: None,
                description: None,
                clone_urls: vec!["http://127.0.0.1:8080/repo.git".to_string()],
                web_urls: vec![],
                relays_override: vec!["wss://relay.ngit.dev.:443".to_string()],
                earliest_unique_commit: None,
                maintainers: vec![],
                upstream_fork: None,
                hashtags: vec![],
            },
            &cfg,
        );
        assert!(
            matches!(
                canonical_spelling_leak,
                Err(GitNostrError::VisibilityLeakBlocked { .. })
            ),
            "a trailing-dot/default-port spelling of a public relay must still be blocked"
        );
    }

    #[test]
    fn private_announcement_refuses_ambiguous_tunneled_relay_identities() {
        let cfg = sample_cfg();
        for relay in [
            "ws://[64:ff9b:1::5db8:d822]",
            "ws://[2001:0:4136:e378:8000:63bf:3fff:fdd2]",
        ] {
            let result = build_repo_announcement(
                RepoAnnouncementInput {
                    repo_id: "my-local-repo".to_string(),
                    visibility: ConnectionVisibility::Private,
                    name: None,
                    description: None,
                    clone_urls: vec!["http://127.0.0.1:8080/repo.git".to_string()],
                    web_urls: vec![],
                    relays_override: vec![relay.to_string()],
                    earliest_unique_commit: None,
                    maintainers: vec![],
                    upstream_fork: None,
                    hashtags: vec![],
                },
                &cfg,
            );
            assert!(
                matches!(result, Err(GitNostrError::VisibilityLeakBlocked { .. })),
                "ambiguous relay identity must fail closed: {relay}"
            );
        }
    }

    #[test]
    fn public_announcement_refuses_loopback_clone_urls_and_embedded_credentials() {
        let cfg = sample_cfg();
        let loopback = build_repo_announcement(
            RepoAnnouncementInput {
                repo_id: "pub-repo".to_string(),
                visibility: ConnectionVisibility::Public,
                name: None,
                description: None,
                clone_urls: vec!["http://127.0.0.1:8080/pub-repo.git".to_string()],
                web_urls: vec![],
                relays_override: vec![],
                earliest_unique_commit: None,
                maintainers: vec![],
                upstream_fork: None,
                hashtags: vec![],
            },
            &cfg,
        );
        assert!(matches!(
            loopback,
            Err(GitNostrError::VisibilityLeakBlocked { .. })
        ));

        let with_creds = build_repo_announcement(
            RepoAnnouncementInput {
                repo_id: "pub-repo".to_string(),
                visibility: ConnectionVisibility::Public,
                name: None,
                description: None,
                clone_urls: vec!["https://user:pass@github.com/org/repo.git".to_string()],
                web_urls: vec![],
                relays_override: vec![],
                earliest_unique_commit: None,
                maintainers: vec![],
                upstream_fork: None,
                hashtags: vec![],
            },
            &cfg,
        );
        assert!(matches!(with_creds, Err(GitNostrError::InvalidCloneUrl(_))));
    }

    #[test]
    fn public_announcement_gates_upstream_fork_urls() {
        let cfg = sample_cfg();
        let base = |upstream: Option<String>| RepoAnnouncementInput {
            repo_id: "pub-repo".to_string(),
            visibility: ConnectionVisibility::Public,
            name: None,
            description: None,
            clone_urls: vec!["https://github.com/org/repo.git".to_string()],
            web_urls: vec![],
            relays_override: vec![],
            earliest_unique_commit: None,
            maintainers: vec![],
            upstream_fork: upstream,
            hashtags: vec![],
        };

        let coordinate = format!("30617:{SAMPLE_PUBKEY}:upstream-repo");
        let event = build_repo_announcement(base(Some(coordinate.clone())), &cfg)
            .expect("a public coordinate is a valid upstream fork");
        assert!(event.tags.contains(&vec!["u".to_string(), coordinate]));

        for coordinate in [
            format!("  30617:{SAMPLE_PUBKEY}:upstream:repo\n"),
            format!("30617:{SAMPLE_PUBKEY}:upstream repo"),
        ] {
            let expected = coordinate.trim().to_string();
            let event = build_repo_announcement(base(Some(coordinate)), &cfg)
                .expect("the permissive coordinate form is preserved");
            assert!(event.tags.contains(&vec!["u".to_string(), expected]));
        }

        let url = "https://github.com/org/upstream".to_string();
        let event = build_repo_announcement(base(Some(url.clone())), &cfg)
            .expect("a public https upstream is valid");
        assert!(event.tags.contains(&vec!["u".to_string(), url]));

        for bad in [
            "http://127.0.0.1/upstream".to_string(),
            "https://intranet/upstream".to_string(),
            "file:///tmp/upstream".to_string(),
            "30617:abc:upstream".to_string(),
            format!("30617:{}:upstream", "A".repeat(64)),
            format!("30617:{SAMPLE_PUBKEY}:"),
        ] {
            assert!(
                matches!(
                    build_repo_announcement(base(Some(bad.to_string())), &cfg),
                    Err(GitNostrError::VisibilityLeakBlocked { .. })
                        | Err(GitNostrError::InvalidCloneUrl(_))
                ),
                "{bad} must be refused"
            );
        }
    }

    #[test]
    fn upstream_fork_coordinate_syntax_is_permissive_and_shared() {
        let pubkey = "a".repeat(64);
        for raw in [
            format!("30617:{pubkey}:upstream"),
            format!("  30617:{pubkey}:upstream:repo\n"),
            format!("30617:{pubkey}:upstream repo"),
        ] {
            assert_eq!(
                classify_upstream_fork_coordinate(&raw),
                UpstreamForkCoordinate::Valid,
                "{raw:?}"
            );
        }

        for raw in [
            format!("30617:{pubkey}"),
            format!("30617:{pubkey}:"),
            format!("30617:{}:upstream", "A".repeat(64)),
            format!("30617:{}:upstream", "g".repeat(64)),
            "30617:abc:upstream".to_string(),
        ] {
            assert_eq!(
                classify_upstream_fork_coordinate(&raw),
                UpstreamForkCoordinate::Malformed,
                "{raw:?}"
            );
        }

        for raw in ["https://github.com/org/repo", "30617", ""] {
            assert_eq!(
                classify_upstream_fork_coordinate(raw),
                UpstreamForkCoordinate::NotCoordinate,
                "{raw:?}"
            );
        }
    }

    #[test]
    fn repository_coordinate_validates_owner_and_repo() {
        let npub = "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6";
        let owner = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
        let coordinate = RepositoryCoordinate::from_npub(npub, "zed-kask")
            .expect("published npub forms a repository coordinate");
        assert_eq!(coordinate.owner_pubkey_hex(), owner);
        assert_eq!(coordinate.repo_id(), "zed-kask");
        assert_eq!(coordinate.as_str(), format!("30617:{owner}:zed-kask"));
        assert_eq!(
            RepositoryCoordinate::parse(coordinate.as_str()).expect("coordinate parses"),
            coordinate
        );
        assert!(RepositoryCoordinate::new("not-a-key", "zed-kask").is_err());
        assert!(RepositoryCoordinate::new(SAMPLE_PUBKEY, "").is_err());
        assert!(RepositoryCoordinate::from_npub("not-an-npub", "zed-kask").is_err());
    }

    #[test]
    fn repository_coordinate_deserialization_validates() {
        let coordinate = RepositoryCoordinate::new(SAMPLE_PUBKEY, "zed-kask")
            .expect("valid repository coordinate");
        let serialized = serde_json::to_string(&coordinate).expect("coordinate serializes");
        assert_eq!(
            serde_json::from_str::<RepositoryCoordinate>(&serialized)
                .expect("valid coordinate deserializes"),
            coordinate
        );

        for malformed in [
            "not-a-coordinate".to_string(),
            "30617:not-a-public-key:zed-kask".to_string(),
            format!("30617:{SAMPLE_PUBKEY}:"),
            format!("30617:{SAMPLE_PUBKEY}:bad\nidentifier"),
        ] {
            let serialized = serde_json::to_string(&malformed).expect("string serializes");
            assert!(
                serde_json::from_str::<RepositoryCoordinate>(&serialized).is_err(),
                "malformed coordinate must not deserialize: {malformed:?}"
            );
        }
    }

    #[test]
    fn repository_coordinate_accepts_nip34_identifier_with_space() {
        let coordinate = RepositoryCoordinate::new(SAMPLE_PUBKEY, "my repo")
            .expect("NIP-34 identifiers may contain spaces");
        assert_eq!(coordinate.repo_id(), "my repo");
    }

    #[test]
    fn repo_state_and_contribution_build_expected_events() {
        let cfg = sample_cfg();
        let state = build_repo_state(
            RepoStateInput {
                repo_id: "zed-kask".to_string(),
                visibility: ConnectionVisibility::Public,
                refs: vec![("refs/heads/main".to_string(), SAMPLE_COMMIT.to_string())],
                head_branch: Some("main".to_string()),
                relays_override: vec![],
            },
            &cfg,
        )
        .expect("repo state builds");
        assert_eq!(state.kind, KIND_REPO_STATE);
        assert!(
            state
                .tags
                .contains(&vec!["d".to_string(), "zed-kask".to_string()])
        );
        assert!(state.tags.contains(&vec![
            "refs/heads/main".to_string(),
            SAMPLE_COMMIT.to_string()
        ]));
        assert!(state.tags.contains(&vec![
            "HEAD".to_string(),
            "ref: refs/heads/main".to_string()
        ]));

        let oversized_patch = build_contribution(
            ContributionInput {
                repo_address: format!("30617:{SAMPLE_PUBKEY}:zed-kask"),
                repo_owner_pubkey: SAMPLE_PUBKEY.to_string(),
                earliest_unique_commit: Some(SAMPLE_COMMIT.to_string()),
                visibility: ConnectionVisibility::Public,
                relays_override: vec![],
                kind: ContributionKind::Patch {
                    patch_body: "x".repeat(MAX_PATCH_BYTES + 1),
                    commit_id: Some(SAMPLE_COMMIT.to_string()),
                    is_root: true,
                    is_root_revision: false,
                    predecessor_event_id: None,
                    predecessor_relay: None,
                },
            },
            &cfg,
        );
        assert!(matches!(
            oversized_patch,
            Err(GitNostrError::PatchTooLarge { .. })
        ));
    }

    #[test]
    fn pull_request_bounds_are_enforced_before_relay_resolution() {
        let pr = |subject, body_markdown, clone_urls, branch_name| ContributionKind::PullRequest {
            subject,
            body_markdown,
            tip_commit: SAMPLE_COMMIT.to_string(),
            clone_urls,
            branch_name,
            merge_base: None,
        };
        let input = |kind| ContributionInput {
            repo_address: format!("30617:{SAMPLE_PUBKEY}:zed-kask"),
            repo_owner_pubkey: SAMPLE_PUBKEY.to_string(),
            earliest_unique_commit: None,
            visibility: ConnectionVisibility::Public,
            relays_override: vec![],
            kind,
        };
        let assert_field = |expected, kind| {
            let error = build_contribution(input(kind), &GitNostrConfig::default())
                .expect_err("over-limit field fails before relay resolution");
            match error {
                GitNostrError::PullRequestFieldTooLarge { field, .. } => {
                    assert_eq!(field, expected)
                }
                other => panic!("expected {expected} limit error, got {other:?}"),
            }
        };

        assert_field(
            "body_markdown",
            pr(
                "Test PR".to_string(),
                "x".repeat(MAX_PULL_REQUEST_BODY_BYTES + 1),
                vec!["https://git.example.com/zed-kask.git".to_string()],
                None,
            ),
        );
        assert_field(
            "subject",
            pr(
                "x".repeat(MAX_PULL_REQUEST_SUBJECT_BYTES + 1),
                String::new(),
                vec!["https://git.example.com/zed-kask.git".to_string()],
                None,
            ),
        );
        assert_field(
            "branch_name",
            pr(
                "Test PR".to_string(),
                String::new(),
                vec!["https://git.example.com/zed-kask.git".to_string()],
                Some("x".repeat(MAX_PULL_REQUEST_BRANCH_BYTES + 1)),
            ),
        );
        assert_field(
            "clone URL",
            pr(
                "Test PR".to_string(),
                String::new(),
                vec!["x".repeat(MAX_PULL_REQUEST_CLONE_URL_BYTES + 1)],
                None,
            ),
        );
        assert_field(
            "aggregate",
            pr(
                "x".repeat(MAX_PULL_REQUEST_SUBJECT_BYTES),
                "x".repeat(MAX_PULL_REQUEST_BODY_BYTES),
                vec!["x".repeat(MAX_PULL_REQUEST_CLONE_URL_BYTES); MAX_PULL_REQUEST_CLONE_URLS],
                Some("x".repeat(MAX_PULL_REQUEST_BRANCH_BYTES)),
            ),
        );

        let too_many = |kind| {
            let error = build_contribution(input(kind), &GitNostrConfig::default())
                .expect_err("too many clone URLs fail before relay resolution");
            assert!(matches!(
                error,
                GitNostrError::TooManyPullRequestCloneUrls {
                    count: 9,
                    limit: MAX_PULL_REQUEST_CLONE_URLS
                }
            ));
        };
        too_many(pr(
            "Test PR".to_string(),
            String::new(),
            vec![
                "https://git.example.com/zed-kask.git".to_string();
                MAX_PULL_REQUEST_CLONE_URLS + 1
            ],
            None,
        ));
        too_many(ContributionKind::PullRequestUpdate {
            pr_event_id: "d".repeat(64),
            pr_author_pubkey: SAMPLE_PUBKEY.to_string(),
            tip_commit: SAMPLE_COMMIT.to_string(),
            clone_urls: vec![
                "https://git.example.com/zed-kask.git".to_string();
                MAX_PULL_REQUEST_CLONE_URLS + 1
            ],
            merge_base: None,
        });

        build_contribution(
            input(pr(
                "Test PR".to_string(),
                String::new(),
                vec!["https://git.example.com/zed-kask.git".to_string()],
                None,
            )),
            &sample_cfg(),
        )
        .expect("a PR within the local bounds builds");
    }
}
