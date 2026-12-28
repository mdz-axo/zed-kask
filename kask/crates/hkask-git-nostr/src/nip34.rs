//! NIP-34 event builders and Private-vs-Public leak prevention.

use hkask_types::net_guard::is_public_host;
use url::Url;

use crate::{
    ConnectionVisibility, ContributionInput, ContributionKind, GitNostrConfig, GitNostrError,
    KIND_PATCH, KIND_PULL_REQUEST, KIND_PULL_REQUEST_UPDATE, KIND_REPO_ANNOUNCEMENT,
    KIND_REPO_STATE, MAX_PATCH_BYTES, MAX_PULL_REQUEST_AGGREGATE_BYTES,
    MAX_PULL_REQUEST_BODY_BYTES, MAX_PULL_REQUEST_BRANCH_BYTES, MAX_PULL_REQUEST_CLONE_URL_BYTES,
    MAX_PULL_REQUEST_CLONE_URLS, MAX_PULL_REQUEST_SUBJECT_BYTES, RepoAnnouncementInput,
    RepoStateInput, UnsignedNip34Event,
};

pub(crate) fn build_announcement(
    spec: RepoAnnouncementInput,
    cfg: &GitNostrConfig,
) -> Result<UnsignedNip34Event, GitNostrError> {
    let repo_id = validate_repo_id(&spec.repo_id)?;
    if spec.clone_urls.is_empty() {
        return Err(GitNostrError::MissingField("clone_urls"));
    }

    let target_relays = resolve_target_relays(spec.visibility, &spec.relays_override, cfg)?;

    let mut validated_clones = Vec::with_capacity(spec.clone_urls.len());
    for raw in &spec.clone_urls {
        validated_clones.push(validate_clone_url(raw, spec.visibility)?);
    }

    let mut validated_webs = Vec::with_capacity(spec.web_urls.len());
    for raw in &spec.web_urls {
        validated_webs.push(validate_web_url(raw, spec.visibility)?);
    }

    let validated_upstream = non_empty_trimmed(spec.upstream_fork.as_deref())
        .map(|upstream| validate_upstream_fork(&upstream, spec.visibility))
        .transpose()?;

    let mut tags = vec![vec!["d".to_string(), repo_id]];
    if let Some(name) = non_empty_trimmed(spec.name.as_deref()) {
        tags.push(vec!["name".to_string(), name]);
    }
    if let Some(desc) = non_empty_trimmed(spec.description.as_deref()) {
        tags.push(vec!["description".to_string(), desc]);
    }
    if !validated_webs.is_empty() {
        let mut tag = Vec::with_capacity(1 + validated_webs.len());
        tag.push("web".to_string());
        tag.extend(validated_webs);
        tags.push(tag);
    }
    {
        let mut tag = Vec::with_capacity(1 + validated_clones.len());
        tag.push("clone".to_string());
        tag.extend(validated_clones);
        tags.push(tag);
    }
    // For Private announcements, omit ephemeral loopback relays from the signed
    // `relays` tag (they remain in `target_relays` for local delivery) so
    // restart-volatile ports are not baked into addressable kind:30617 events.
    let signed_relays: Vec<String> = target_relays
        .iter()
        .filter(|r| {
            if spec.visibility == ConnectionVisibility::Private {
                url::Url::parse(r)
                    .ok()
                    .and_then(|u| u.host().map(hkask_types::net_guard::is_loopback_host))
                    .map(|is_lb| !is_lb)
                    .unwrap_or(true)
            } else {
                true
            }
        })
        .cloned()
        .collect();
    if !signed_relays.is_empty() {
        let mut tag = Vec::with_capacity(1 + signed_relays.len());
        tag.push("relays".to_string());
        tag.extend(signed_relays);
        tags.push(tag);
    }
    if let Some(euc) = non_empty_trimmed(spec.earliest_unique_commit.as_deref()) {
        validate_commit_id(&euc)?;
        tags.push(vec!["r".to_string(), euc, "euc".to_string()]);
    }
    if !spec.maintainers.is_empty() {
        let mut tag = Vec::with_capacity(1 + spec.maintainers.len());
        tag.push("maintainers".to_string());
        for pk in &spec.maintainers {
            tag.push(validate_hex_pubkey(pk)?);
        }
        tags.push(tag);
    }
    if let Some(upstream) = validated_upstream {
        tags.push(vec!["u".to_string(), upstream]);
    }
    for hashtag in &spec.hashtags {
        if let Some(clean) = non_empty_trimmed(Some(hashtag.as_str())) {
            tags.push(vec!["t".to_string(), clean]);
        }
    }

    Ok(UnsignedNip34Event {
        kind: KIND_REPO_ANNOUNCEMENT,
        content: String::new(),
        tags,
        visibility: spec.visibility,
        target_relays,
    })
}

pub(crate) fn build_state(
    spec: RepoStateInput,
    cfg: &GitNostrConfig,
) -> Result<UnsignedNip34Event, GitNostrError> {
    let repo_id = validate_repo_id(&spec.repo_id)?;
    let target_relays = resolve_target_relays(spec.visibility, &spec.relays_override, cfg)?;

    let mut tags = vec![vec!["d".to_string(), repo_id]];
    for (ref_name, commit_id) in &spec.refs {
        let ref_name = ref_name.trim();
        if !(ref_name.starts_with("refs/heads/") || ref_name.starts_with("refs/tags/")) {
            return Err(GitNostrError::InvalidRef(format!(
                "ref `{ref_name}` must start with refs/heads/ or refs/tags/"
            )));
        }
        let commit_id = commit_id.trim();
        validate_commit_id(commit_id)?;
        tags.push(vec![ref_name.to_string(), commit_id.to_string()]);
    }
    if let Some(head_branch) = non_empty_trimmed(spec.head_branch.as_deref()) {
        let head_ref = if head_branch.starts_with("ref: ") {
            head_branch
        } else if head_branch.starts_with("refs/heads/") {
            format!("ref: {head_branch}")
        } else {
            format!("ref: refs/heads/{head_branch}")
        };
        tags.push(vec!["HEAD".to_string(), head_ref]);
    }

    Ok(UnsignedNip34Event {
        kind: KIND_REPO_STATE,
        content: String::new(),
        tags,
        visibility: spec.visibility,
        target_relays,
    })
}

/// Validate the clone URLs and append the `c` (tip) and `clone` tags.
fn push_clone_tags(
    tags: &mut Vec<Vec<String>>,
    clone_urls: &[String],
    tip_commit: &str,
    visibility: ConnectionVisibility,
) -> Result<(), GitNostrError> {
    if clone_urls.is_empty() {
        return Err(GitNostrError::MissingField("clone_urls"));
    }
    let mut validated_clones = Vec::with_capacity(clone_urls.len());
    for raw in clone_urls {
        validated_clones.push(validate_clone_url(raw, visibility)?);
    }
    tags.push(vec!["c".to_string(), tip_commit.trim().to_string()]);
    let mut clone_tag = Vec::with_capacity(1 + validated_clones.len());
    clone_tag.push("clone".to_string());
    clone_tag.extend(validated_clones);
    tags.push(clone_tag);
    Ok(())
}

/// Append the optional `merge-base` tag after validating it.
fn push_merge_base_tag(
    tags: &mut Vec<Vec<String>>,
    merge_base: Option<&str>,
) -> Result<(), GitNostrError> {
    if let Some(base) = non_empty_trimmed(merge_base) {
        validate_commit_id(&base)?;
        tags.push(vec!["merge-base".to_string(), base]);
    }
    Ok(())
}

pub(crate) fn validate_contribution_bounds(kind: &ContributionKind) -> Result<(), GitNostrError> {
    match kind {
        ContributionKind::Patch { patch_body, .. } => {
            if patch_body.trim().is_empty() {
                return Err(GitNostrError::MissingField("patch_body"));
            }
            if patch_body.len() > MAX_PATCH_BYTES {
                return Err(GitNostrError::PatchTooLarge {
                    bytes: patch_body.len(),
                    limit: MAX_PATCH_BYTES,
                });
            }
            Ok(())
        }
        ContributionKind::PullRequest {
            subject,
            body_markdown,
            clone_urls,
            branch_name,
            ..
        } => {
            validate_pr_field(
                "body_markdown",
                body_markdown.len(),
                MAX_PULL_REQUEST_BODY_BYTES,
            )?;
            validate_pr_field(
                "subject",
                subject.trim().len(),
                MAX_PULL_REQUEST_SUBJECT_BYTES,
            )?;
            if let Some(branch) = branch_name {
                validate_pr_field(
                    "branch_name",
                    branch.trim().len(),
                    MAX_PULL_REQUEST_BRANCH_BYTES,
                )?;
            }
            let clone_bytes = validate_clone_bounds(clone_urls)?;
            let aggregate = body_markdown
                .len()
                .saturating_add(subject.trim().len())
                .saturating_add(
                    branch_name
                        .as_deref()
                        .map(str::trim)
                        .unwrap_or_default()
                        .len(),
                )
                .saturating_add(clone_bytes);
            validate_pr_field("aggregate", aggregate, MAX_PULL_REQUEST_AGGREGATE_BYTES)
        }
        ContributionKind::PullRequestUpdate { clone_urls, .. } => {
            let aggregate = validate_clone_bounds(clone_urls)?;
            validate_pr_field("aggregate", aggregate, MAX_PULL_REQUEST_AGGREGATE_BYTES)
        }
    }
}

fn validate_clone_bounds(clone_urls: &[String]) -> Result<usize, GitNostrError> {
    if clone_urls.len() > MAX_PULL_REQUEST_CLONE_URLS {
        return Err(GitNostrError::TooManyPullRequestCloneUrls {
            count: clone_urls.len(),
            limit: MAX_PULL_REQUEST_CLONE_URLS,
        });
    }
    let mut aggregate = 0usize;
    for url in clone_urls {
        let bytes = url.trim().len();
        validate_pr_field("clone URL", bytes, MAX_PULL_REQUEST_CLONE_URL_BYTES)?;
        aggregate = aggregate.saturating_add(bytes);
    }
    Ok(aggregate)
}

fn validate_pr_field(field: &'static str, bytes: usize, limit: usize) -> Result<(), GitNostrError> {
    if bytes > limit {
        return Err(GitNostrError::PullRequestFieldTooLarge {
            field,
            bytes,
            limit,
        });
    }
    Ok(())
}

pub(crate) fn build_contribution(
    spec: ContributionInput,
    cfg: &GitNostrConfig,
) -> Result<UnsignedNip34Event, GitNostrError> {
    spec.kind.validate_bounds()?;
    let repo_address = validate_repo_address(&spec.repo_address)?;
    let owner_pubkey = validate_hex_pubkey(&spec.repo_owner_pubkey)?;
    let target_relays = resolve_target_relays(spec.visibility, &spec.relays_override, cfg)?;

    let mut tags = vec![
        vec!["a".to_string(), repo_address],
        vec!["p".to_string(), owner_pubkey],
    ];
    if let Some(euc) = non_empty_trimmed(spec.earliest_unique_commit.as_deref()) {
        validate_commit_id(&euc)?;
        tags.push(vec!["r".to_string(), euc]);
    }

    match spec.kind {
        ContributionKind::Patch {
            patch_body,
            commit_id,
            is_root,
            is_root_revision,
            predecessor_event_id,
            predecessor_relay,
        } => {
            if patch_body.trim().is_empty() {
                return Err(GitNostrError::MissingField("patch_body"));
            }
            if patch_body.len() > MAX_PATCH_BYTES {
                return Err(GitNostrError::PatchTooLarge {
                    bytes: patch_body.len(),
                    limit: MAX_PATCH_BYTES,
                });
            }
            if is_root {
                tags.push(vec!["t".to_string(), "root".to_string()]);
            }
            if is_root_revision {
                tags.push(vec!["t".to_string(), "root-revision".to_string()]);
            }
            if let Some(predecessor) = non_empty_trimmed(predecessor_event_id.as_deref()) {
                let predecessor = validate_hex_pubkey(&predecessor).map_err(|_| {
                    GitNostrError::InvalidRepoId(format!(
                        "predecessor_event_id must be 64 hex characters, got `{predecessor}`"
                    ))
                })?;
                let mut tag = vec!["e".to_string(), predecessor];
                if let Some(relay) = non_empty_trimmed(predecessor_relay.as_deref()) {
                    tag.push(relay);
                } else {
                    tag.push(String::new());
                }
                tag.push("reply".to_string());
                tags.push(tag);
            }
            if let Some(cid) = non_empty_trimmed(commit_id.as_deref()) {
                validate_commit_id(&cid)?;
                tags.push(vec!["commit".to_string(), cid]);
            }
            Ok(UnsignedNip34Event {
                kind: KIND_PATCH,
                content: patch_body,
                tags,
                visibility: spec.visibility,
                target_relays,
            })
        }
        ContributionKind::PullRequest {
            subject,
            body_markdown,
            tip_commit,
            clone_urls,
            branch_name,
            merge_base,
        } => {
            let subject = non_empty_trimmed(Some(subject.as_str()))
                .ok_or(GitNostrError::MissingField("subject"))?;
            validate_commit_id(tip_commit.trim())?;
            tags.push(vec!["subject".to_string(), subject]);
            push_clone_tags(&mut tags, &clone_urls, &tip_commit, spec.visibility)?;
            if let Some(branch) = non_empty_trimmed(branch_name.as_deref()) {
                tags.push(vec!["branch-name".to_string(), branch]);
            }
            push_merge_base_tag(&mut tags, merge_base.as_deref())?;
            Ok(UnsignedNip34Event {
                kind: KIND_PULL_REQUEST,
                content: body_markdown,
                tags,
                visibility: spec.visibility,
                target_relays,
            })
        }
        ContributionKind::PullRequestUpdate {
            pr_event_id,
            pr_author_pubkey,
            tip_commit,
            clone_urls,
            merge_base,
        } => {
            let pr_id = validate_hex_pubkey(&pr_event_id)?;
            let pr_author = validate_hex_pubkey(&pr_author_pubkey)?;
            validate_commit_id(tip_commit.trim())?;
            tags.push(vec!["E".to_string(), pr_id]);
            tags.push(vec!["P".to_string(), pr_author]);
            push_clone_tags(&mut tags, &clone_urls, &tip_commit, spec.visibility)?;
            push_merge_base_tag(&mut tags, merge_base.as_deref())?;
            Ok(UnsignedNip34Event {
                kind: KIND_PULL_REQUEST_UPDATE,
                content: String::new(),
                tags,
                visibility: spec.visibility,
                target_relays,
            })
        }
    }
}

/// Private-vs-Public relay routing and leak prevention.
fn resolve_target_relays(
    visibility: ConnectionVisibility,
    override_relays: &[String],
    cfg: &GitNostrConfig,
) -> Result<Vec<String>, GitNostrError> {
    let mut out = Vec::new();
    match visibility {
        ConnectionVisibility::Private => {
            let candidates: Vec<String> = if override_relays.is_empty() {
                let mut defaults = Vec::new();
                if let Some(local) = &cfg.local_relay_url {
                    defaults.push(local.clone());
                }
                defaults.extend(cfg.private_relays.iter().cloned());
                defaults
            } else {
                override_relays.to_vec()
            };

            for raw in candidates {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let parsed = Url::parse(trimmed)
                    .map_err(|err| GitNostrError::InvalidRelayUrl(format!("`{trimmed}`: {err}")))?;
                if !matches!(parsed.scheme(), "ws" | "wss") {
                    return Err(GitNostrError::InvalidRelayUrl(format!(
                        "`{trimmed}` must use ws:// or wss://"
                    )));
                }
                // Hard leak gate: a Private connection must NEVER target a
                // configured public relay. An uncanonicalizable host is
                // refused rather than treated as "not equal": NAT64 local-use
                // and Teredo addresses have no single canonical IPv4 spelling,
                // so `None` cannot prove the candidate is distinct.
                if hkask_types::net_guard::relay_url_key(trimmed).is_none() {
                    return Err(GitNostrError::VisibilityLeakBlocked {
                        reason: format!(
                            "private git-nostr connection requires a canonical relay identity, refused `{trimmed}`"
                        ),
                    });
                }
                if cfg
                    .public_relays
                    .iter()
                    .any(|pub_r| normalize_url_eq(pub_r, trimmed))
                {
                    return Err(GitNostrError::VisibilityLeakBlocked {
                        reason: format!(
                            "private git-nostr connection refused to publish to public relay `{trimmed}`"
                        ),
                    });
                }
                if !out
                    .iter()
                    .any(|existing: &String| normalize_url_eq(existing, trimmed))
                {
                    out.push(trimmed.to_string());
                }
            }
            if out.is_empty() {
                return Err(GitNostrError::NoTargetRelays(visibility));
            }
        }
        ConnectionVisibility::Public => {
            let candidates: Vec<String> = if override_relays.is_empty() {
                cfg.public_relays.clone()
            } else {
                override_relays.to_vec()
            };
            for raw in candidates {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let parsed = Url::parse(trimmed)
                    .map_err(|err| GitNostrError::InvalidRelayUrl(format!("`{trimmed}`: {err}")))?;
                let host = parsed.host().ok_or_else(|| {
                    GitNostrError::InvalidRelayUrl(format!("`{trimmed}` has no host"))
                })?;
                if parsed.scheme() != "wss" || !is_public_host(host) {
                    return Err(GitNostrError::VisibilityLeakBlocked {
                        reason: format!(
                            "public git-nostr connection requires public wss:// relay, refused `{trimmed}`"
                        ),
                    });
                }
                if !out
                    .iter()
                    .any(|existing: &String| normalize_url_eq(existing, trimmed))
                {
                    out.push(trimmed.to_string());
                }
            }
            if out.is_empty() {
                return Err(GitNostrError::NoTargetRelays(visibility));
            }
        }
    }
    Ok(out)
}

fn validate_clone_url(
    raw: &str,
    visibility: ConnectionVisibility,
) -> Result<String, GitNostrError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(GitNostrError::InvalidCloneUrl(
            "clone URL must not be empty".to_string(),
        ));
    }
    // SCP-like SSH remotes (`git@host:owner/repo.git`) are allowed for Private connections only.
    if !trimmed.contains("://") && trimmed.contains('@') && trimmed.contains(':') {
        if visibility == ConnectionVisibility::Public {
            return Err(GitNostrError::VisibilityLeakBlocked {
                reason: format!(
                    "public NIP-34 clone URL must use public https://, refused `{trimmed}`"
                ),
            });
        }
        return Ok(trimmed.to_string());
    }
    let parsed = Url::parse(trimmed)
        .map_err(|err| GitNostrError::InvalidCloneUrl(format!("`{trimmed}`: {err}")))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(GitNostrError::InvalidCloneUrl(
            "clone URL must not carry embedded credentials".to_string(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(GitNostrError::InvalidCloneUrl(
            "clone URL must not carry query strings or fragments".to_string(),
        ));
    }
    match visibility {
        ConnectionVisibility::Public => {
            let host = parsed.host().ok_or_else(|| {
                GitNostrError::InvalidCloneUrl(format!("`{trimmed}` has no host"))
            })?;
            if parsed.scheme() != "https" || !is_public_host(host) {
                return Err(GitNostrError::VisibilityLeakBlocked {
                    reason: format!(
                        "public NIP-34 clone URL cannot expose non-public or non-HTTPS endpoint `{trimmed}`"
                    ),
                });
            }
        }
        ConnectionVisibility::Private => {
            if !matches!(parsed.scheme(), "http" | "https" | "ssh" | "file") {
                return Err(GitNostrError::InvalidCloneUrl(format!(
                    "unsupported scheme `{}` in `{trimmed}`",
                    parsed.scheme()
                )));
            }
        }
    }
    Ok(trimmed.to_string())
}

/// Syntax class of a NIP-34 upstream-fork coordinate.
///
/// This is deliberately permissive about the `d-tag`: it recognizes the
/// `30617:<64-lowercase-hex>:<d-tag>` form used by `u` tags, while local
/// repository IDs keep their stricter `validate_repo_address` policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamForkCoordinate {
    /// The text does not start with `30617:` and may be a URL instead.
    NotCoordinate,
    /// The coordinate's public key and non-empty `d-tag` are well formed.
    Valid,
    /// The text starts with `30617:` but is not a well-formed coordinate.
    Malformed,
}

/// Classify an upstream-fork coordinate without imposing local repository-ID
/// rules on the upstream `d-tag`.
pub fn classify_upstream_fork_coordinate(raw: &str) -> UpstreamForkCoordinate {
    let trimmed = raw.trim();
    let Some(rest) = trimmed.strip_prefix("30617:") else {
        return UpstreamForkCoordinate::NotCoordinate;
    };
    let mut parts = rest.splitn(2, ':');
    let pubkey = parts.next().unwrap_or_default();
    let d_tag = parts.next().unwrap_or_default();
    let valid_pubkey = pubkey.len() == 64
        && pubkey
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if valid_pubkey && !d_tag.is_empty() {
        UpstreamForkCoordinate::Valid
    } else {
        UpstreamForkCoordinate::Malformed
    }
}

/// NC-1: the NIP-34 `u` (upstream fork) tag is URL-bearing too. Public
/// announcements may name a `30617:<64-hex>:<d-tag>` coordinate or a public
/// HTTPS URL; private announcements may additionally use the same
/// http/ssh/file forms as clone URLs. Anything else is refused before it
/// can be signed into a public event.
fn validate_upstream_fork(
    raw: &str,
    visibility: ConnectionVisibility,
) -> Result<String, GitNostrError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(GitNostrError::InvalidCloneUrl(
            "upstream fork must not be empty".to_string(),
        ));
    }
    match classify_upstream_fork_coordinate(trimmed) {
        UpstreamForkCoordinate::Valid => return Ok(trimmed.to_string()),
        UpstreamForkCoordinate::Malformed => {
            return Err(GitNostrError::InvalidCloneUrl(format!(
                "upstream fork coordinate `{trimmed}` must be 30617:<64-lowercase-hex>:<d-tag>"
            )));
        }
        UpstreamForkCoordinate::NotCoordinate => {}
    }
    let parsed = Url::parse(trimmed).map_err(|err| {
        GitNostrError::InvalidCloneUrl(format!("upstream fork `{trimmed}`: {err}"))
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(GitNostrError::InvalidCloneUrl(
            "upstream fork URL must not carry embedded credentials".to_string(),
        ));
    }
    match visibility {
        ConnectionVisibility::Public => {
            let host = parsed.host().ok_or_else(|| {
                GitNostrError::InvalidCloneUrl(format!("upstream fork `{trimmed}` has no host"))
            })?;
            if parsed.scheme() != "https" || !is_public_host(host) {
                return Err(GitNostrError::VisibilityLeakBlocked {
                    reason: format!(
                        "public NIP-34 upstream fork cannot expose non-public or non-HTTPS endpoint `{trimmed}`"
                    ),
                });
            }
        }
        ConnectionVisibility::Private => {
            if !matches!(parsed.scheme(), "http" | "https" | "ssh" | "file") {
                return Err(GitNostrError::InvalidCloneUrl(format!(
                    "unsupported scheme `{}` in upstream fork `{trimmed}`",
                    parsed.scheme()
                )));
            }
        }
    }
    Ok(trimmed.to_string())
}

fn validate_web_url(raw: &str, visibility: ConnectionVisibility) -> Result<String, GitNostrError> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed)
        .map_err(|err| GitNostrError::InvalidCloneUrl(format!("web URL `{trimmed}`: {err}")))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(GitNostrError::InvalidCloneUrl(
            "web URL must not carry embedded credentials".to_string(),
        ));
    }
    if visibility == ConnectionVisibility::Public {
        let host = parsed.host().ok_or_else(|| {
            GitNostrError::InvalidCloneUrl(format!("web URL `{trimmed}` has no host"))
        })?;
        if parsed.scheme() != "https" || !is_public_host(host) {
            return Err(GitNostrError::VisibilityLeakBlocked {
                reason: format!(
                    "public NIP-34 web URL cannot expose non-public endpoint `{trimmed}`"
                ),
            });
        }
    }
    Ok(trimmed.to_string())
}

pub(crate) fn validate_repo_id(raw: &str) -> Result<String, GitNostrError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
        return Err(GitNostrError::InvalidRepoId(trimmed.to_string()));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn validate_repo_address(raw: &str) -> Result<String, GitNostrError> {
    let trimmed = raw.trim();
    let parts: Vec<&str> = trimmed.splitn(3, ':').collect();
    if parts.len() != 3 || parts[0] != "30617" {
        return Err(GitNostrError::InvalidRepoId(format!(
            "expected `30617:<64-hex-pubkey>:<repo-id>`, got `{trimmed}`"
        )));
    }
    let pubkey = validate_hex_pubkey(parts[1])?;
    let repo_id = validate_repo_id(parts[2])?;
    Ok(format!("30617:{pubkey}:{repo_id}"))
}

fn validate_commit_id(hex_id: &str) -> Result<(), GitNostrError> {
    let valid_len = hex_id.len() == 40 || hex_id.len() == 64;
    if !valid_len
        || !hex_id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(GitNostrError::InvalidCommitId(hex_id.to_string()));
    }
    Ok(())
}

pub(crate) fn validate_hex_pubkey(hex_pk: &str) -> Result<String, GitNostrError> {
    let trimmed = hex_pk.trim();
    if trimmed.len() != 64
        || !trimmed
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(GitNostrError::InvalidPubkey(trimmed.to_string()));
    }
    Ok(trimmed.to_string())
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn normalize_url_eq(a: &str, b: &str) -> bool {
    // Canonical relay identity: scheme, host (lowercase, no trailing root
    // dot), effective port, and path. Trim/lowercase-only comparison let a
    // trailing-dot or explicit-default-port spelling evade the private/public
    // collision gate.
    match (
        hkask_types::net_guard::relay_url_key(a),
        hkask_types::net_guard::relay_url_key(b),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}
