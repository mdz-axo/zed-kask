//! NIP-34 event builders, parsers, and Private-vs-Public leak prevention.

use hkask_types::net_guard::is_public_host;
use url::Url;

use crate::{
    ConnectionVisibility, ContributionInput, ContributionKind, GitNostrConfig, GitNostrError,
    KIND_GRASP_LIST, KIND_ISSUE, KIND_PATCH, KIND_PULL_REQUEST, KIND_PULL_REQUEST_UPDATE,
    KIND_REPO_ANNOUNCEMENT, KIND_REPO_STATE, KIND_STATUS_APPLIED, KIND_STATUS_CLOSED,
    KIND_STATUS_DRAFT, KIND_STATUS_OPEN, MAX_PATCH_BYTES, Nip34RawEvent, Nip34Record,
    Nip34StatusKind, RepoAnnouncementInput, RepoStateInput, UnsignedNip34Event,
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
    if let Some(upstream) = non_empty_trimmed(spec.upstream_fork.as_deref()) {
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

pub(crate) fn build_contribution(
    spec: ContributionInput,
    cfg: &GitNostrConfig,
) -> Result<UnsignedNip34Event, GitNostrError> {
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
            if clone_urls.is_empty() {
                return Err(GitNostrError::MissingField("clone_urls"));
            }
            let mut validated_clones = Vec::with_capacity(clone_urls.len());
            for raw in &clone_urls {
                validated_clones.push(validate_clone_url(raw, spec.visibility)?);
            }
            tags.push(vec!["subject".to_string(), subject]);
            tags.push(vec!["c".to_string(), tip_commit.trim().to_string()]);
            let mut clone_tag = Vec::with_capacity(1 + validated_clones.len());
            clone_tag.push("clone".to_string());
            clone_tag.extend(validated_clones);
            tags.push(clone_tag);
            if let Some(branch) = non_empty_trimmed(branch_name.as_deref()) {
                tags.push(vec!["branch-name".to_string(), branch]);
            }
            if let Some(base) = non_empty_trimmed(merge_base.as_deref()) {
                validate_commit_id(&base)?;
                tags.push(vec!["merge-base".to_string(), base]);
            }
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
            if clone_urls.is_empty() {
                return Err(GitNostrError::MissingField("clone_urls"));
            }
            let mut validated_clones = Vec::with_capacity(clone_urls.len());
            for raw in &clone_urls {
                validated_clones.push(validate_clone_url(raw, spec.visibility)?);
            }
            tags.push(vec!["E".to_string(), pr_id]);
            tags.push(vec!["P".to_string(), pr_author]);
            tags.push(vec!["c".to_string(), tip_commit.trim().to_string()]);
            let mut clone_tag = Vec::with_capacity(1 + validated_clones.len());
            clone_tag.push("clone".to_string());
            clone_tag.extend(validated_clones);
            tags.push(clone_tag);
            if let Some(base) = non_empty_trimmed(merge_base.as_deref()) {
                validate_commit_id(&base)?;
                tags.push(vec!["merge-base".to_string(), base]);
            }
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

pub(crate) fn parse_event(raw: &Nip34RawEvent) -> Result<Nip34Record, GitNostrError> {
    match raw.kind {
        KIND_REPO_ANNOUNCEMENT => {
            let repo_id = first_tag_value(&raw.tags, "d")
                .ok_or(GitNostrError::MissingField("d"))?
                .to_string();
            Ok(Nip34Record::RepoAnnouncement {
                repo_id,
                name: first_tag_value(&raw.tags, "name").map(str::to_string),
                description: first_tag_value(&raw.tags, "description").map(str::to_string),
                clone_urls: all_tag_values(&raw.tags, "clone"),
                web_urls: all_tag_values(&raw.tags, "web"),
                relays: all_tag_values(&raw.tags, "relays"),
                earliest_unique_commit: raw.tags.iter().find_map(|tag| {
                    (tag.len() >= 3 && tag[0] == "r" && tag[2] == "euc").then(|| tag[1].clone())
                }),
                maintainers: all_tag_values(&raw.tags, "maintainers"),
            })
        }
        KIND_REPO_STATE => {
            let repo_id = first_tag_value(&raw.tags, "d")
                .ok_or(GitNostrError::MissingField("d"))?
                .to_string();
            let refs = raw
                .tags
                .iter()
                .filter_map(|tag| {
                    if tag.len() >= 2
                        && (tag[0].starts_with("refs/heads/") || tag[0].starts_with("refs/tags/"))
                    {
                        Some((tag[0].clone(), tag[1].clone()))
                    } else {
                        None
                    }
                })
                .collect();
            let head = first_tag_value(&raw.tags, "HEAD").map(str::to_string);
            Ok(Nip34Record::RepoState {
                repo_id,
                refs,
                head,
            })
        }
        KIND_PATCH => Ok(Nip34Record::Patch {
            repo_address: first_tag_value(&raw.tags, "a").map(str::to_string),
            commit_id: first_tag_value(&raw.tags, "commit").map(str::to_string),
            content: raw.content.clone(),
        }),
        KIND_PULL_REQUEST => Ok(Nip34Record::PullRequest {
            repo_address: first_tag_value(&raw.tags, "a").map(str::to_string),
            subject: first_tag_value(&raw.tags, "subject").map(str::to_string),
            tip_commit: first_tag_value(&raw.tags, "c").map(str::to_string),
            clone_urls: all_tag_values(&raw.tags, "clone"),
            body: raw.content.clone(),
        }),
        KIND_PULL_REQUEST_UPDATE => Ok(Nip34Record::PullRequestUpdate {
            repo_address: first_tag_value(&raw.tags, "a").map(str::to_string),
            pr_event_id: first_tag_value(&raw.tags, "E").map(str::to_string),
            tip_commit: first_tag_value(&raw.tags, "c").map(str::to_string),
            clone_urls: all_tag_values(&raw.tags, "clone"),
        }),
        KIND_ISSUE => Ok(Nip34Record::Issue {
            repo_address: first_tag_value(&raw.tags, "a").map(str::to_string),
            subject: first_tag_value(&raw.tags, "subject").map(str::to_string),
            body: raw.content.clone(),
        }),
        KIND_STATUS_OPEN | KIND_STATUS_APPLIED | KIND_STATUS_CLOSED | KIND_STATUS_DRAFT => {
            let status = match raw.kind {
                KIND_STATUS_OPEN => Nip34StatusKind::Open,
                KIND_STATUS_APPLIED => Nip34StatusKind::Applied,
                KIND_STATUS_CLOSED => Nip34StatusKind::Closed,
                _ => Nip34StatusKind::Draft,
            };
            let target_event_id = raw
                .tags
                .iter()
                .find_map(|tag| (tag.len() >= 2 && tag[0] == "e").then(|| tag[1].clone()));
            Ok(Nip34Record::Status {
                status,
                target_event_id,
                note: raw.content.clone(),
            })
        }
        KIND_GRASP_LIST => Ok(Nip34Record::GraspList {
            servers: all_tag_values(&raw.tags, "g"),
        }),
        other => Err(GitNostrError::UnsupportedKind(other)),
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
                // Hard leak gate: a Private connection must NEVER target a configured public relay.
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

fn validate_repo_id(raw: &str) -> Result<String, GitNostrError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.contains('/')
        || trimmed.contains(':')
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(GitNostrError::InvalidRepoId(trimmed.to_string()));
    }
    Ok(trimmed.to_string())
}

fn validate_repo_address(raw: &str) -> Result<String, GitNostrError> {
    let trimmed = raw.trim();
    let parts: Vec<&str> = trimmed.splitn(3, ':').collect();
    if parts.len() != 3 || parts[0] != "30617" {
        return Err(GitNostrError::InvalidRepoId(format!(
            "expected `30617:<64-hex-pubkey>:<repo-id>`, got `{trimmed}`"
        )));
    }
    validate_hex_pubkey(parts[1])?;
    validate_repo_id(parts[2])?;
    Ok(trimmed.to_string())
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

fn validate_hex_pubkey(hex_pk: &str) -> Result<String, GitNostrError> {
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

fn first_tag_value<'a>(tags: &'a [Vec<String>], key: &str) -> Option<&'a str> {
    tags.iter()
        .find_map(|tag| (tag.len() >= 2 && tag[0] == key).then_some(tag[1].as_str()))
}

fn all_tag_values(tags: &[Vec<String>], key: &str) -> Vec<String> {
    tags.iter()
        .filter(|tag| tag.len() >= 2 && tag[0] == key)
        .flat_map(|tag| tag[1..].iter().cloned())
        .collect()
}

fn normalize_url_eq(a: &str, b: &str) -> bool {
    a.trim()
        .trim_end_matches('/')
        .eq_ignore_ascii_case(b.trim().trim_end_matches('/'))
}
