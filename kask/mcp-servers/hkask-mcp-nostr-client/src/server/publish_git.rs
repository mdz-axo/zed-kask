use super::*;

/// The shared NIP-34 publish context: visibility parsing, the matching
/// relay session, and the `GitNostrConfig` the four git builders need.
/// One resolution path, so the private/public relay policy cannot drift
/// between announcement, state, issue, and status.
struct GitPublishContext {
    visibility: hkask_git_nostr::ConnectionVisibility,
    visibility_label: String,
    session: Session,
    config: hkask_git_nostr::GitNostrConfig,
}

impl GitPublishContext {
    async fn resolve(
        server: &NostrClientServer,
        raw_visibility: Option<&str>,
    ) -> Result<Self, McpToolError> {
        let visibility_label = raw_visibility
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("private")
            .to_ascii_lowercase();
        let visibility = match visibility_label.as_str() {
            "private" => hkask_git_nostr::ConnectionVisibility::Private,
            "public" => hkask_git_nostr::ConnectionVisibility::Public,
            other => {
                return Err(McpToolError::invalid_argument(format!(
                    "visibility must be `private` or `public`, got `{other}`"
                )));
            }
        };
        let session = if visibility == hkask_git_nostr::ConnectionVisibility::Private {
            server.open_git_private_session().await?
        } else {
            server.open_git_public_session().await?
        };
        let config = if visibility == hkask_git_nostr::ConnectionVisibility::Private {
            let mut known_public = server.config.git_public_relays.clone();
            known_public.extend(server.config.seed_relays.iter().cloned());
            hkask_git_nostr::GitNostrConfig {
                local_relay_url: session.connected_local_address(),
                public_relays: known_public,
                private_relays: session.connected_non_local_addresses(),
            }
        } else {
            hkask_git_nostr::GitNostrConfig {
                local_relay_url: session.connected_local_address(),
                public_relays: session.connected_non_local_addresses(),
                private_relays: Vec::new(),
            }
        };
        Ok(Self {
            visibility,
            visibility_label,
            session,
            config,
        })
    }

    /// The relays a git event may target under this visibility: private
    /// uses every connected target; public is restricted to `wss://`.
    fn target_relays(&self) -> Result<Vec<String>, McpToolError> {
        let relays: Vec<String> =
            if self.visibility == hkask_git_nostr::ConnectionVisibility::Private {
                self.session.connected_target_addresses()
            } else {
                self.session
                    .connected_target_addresses()
                    .into_iter()
                    .filter(|relay| relay.starts_with("wss://"))
                    .collect()
            };
        if relays.is_empty() {
            return Err(McpToolError::failed_precondition(
                "no usable relays connected for requested visibility",
            ));
        }
        Ok(relays)
    }
}

fn validate_git_commit(field: &str, raw: &str) -> Result<String, McpToolError> {
    let commit = raw.trim();
    if !matches!(commit.len(), 40 | 64)
        || !commit
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(McpToolError::invalid_argument(format!(
            "{field}: expected a 40- or 64-character lowercase hex commit id"
        )));
    }
    Ok(commit.to_string())
}

fn optional_git_commit(field: &str, raw: Option<&str>) -> Result<Option<String>, McpToolError> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| validate_git_commit(field, value))
        .transpose()
}

async fn sign_nip34(
    ipc: InferenceIpcClient,
    now_secs: u64,
    kind: u16,
    content: String,
    tags: Vec<Vec<String>>,
    visibility: String,
    relays: Vec<String>,
    visibility_escalation: bool,
) -> Result<serde_json::Value, hkask_types::InferenceError> {
    ipc.sign_nostr_git_nip34(hkask_ipc_wire::nostr_wire::NostrGitNip34Wire {
        kind,
        created_at: now_secs,
        content,
        tags,
        visibility,
        relays,
        visibility_escalation,
    })
    .await
}

async fn publish_git_contribution(
    server: &NostrClientServer,
    raw_visibility: Option<&str>,
    repo_address: &str,
    earliest_unique_commit: Option<String>,
    kind: hkask_git_nostr::ContributionKind,
    label: &'static str,
) -> Result<Value, McpToolError> {
    kind.validate_bounds()
        .map_err(|error| McpToolError::invalid_argument(error.to_string()))?;
    let coordinate = hkask_git_nostr::RepositoryCoordinate::parse(repo_address)
        .map_err(|error| McpToolError::invalid_argument(format!("repo_address: {error}")))?;
    let ctx = GitPublishContext::resolve(server, raw_visibility).await?;
    let unsigned = hkask_git_nostr::build_contribution(
        hkask_git_nostr::ContributionInput {
            repo_address: coordinate.as_str().to_string(),
            repo_owner_pubkey: coordinate.owner_pubkey_hex().to_string(),
            earliest_unique_commit,
            visibility: ctx.visibility,
            relays_override: Vec::new(),
            kind,
        },
        &ctx.config,
    )
    .map_err(|error| McpToolError::invalid_argument(error.to_string()))?;
    server
        .publish_signed_event_in_session(ctx.session, label, |ipc, now_secs, _| {
            sign_nip34(
                ipc,
                now_secs,
                unsigned.kind,
                unsigned.content,
                unsigned.tags,
                ctx.visibility_label,
                unsigned.target_relays,
                false,
            )
        })
        .await
}

#[tool_router(router = publish_git_router, vis = "pub(super)")]
impl NostrClientServer {
    #[tool(
        description = "Publish a NIP-34 kind 30617 Git repository announcement. Defaults to visibility='private' (publishes strictly to the local loopback relay, never public seed relays). Public announcements enforce public https:// clone/web URLs and always require explicit native editor approval (never bypassed by kask.nostr.autopublish)."
    )]
    pub async fn nostr_publish_git_announcement(
        &self,
        Parameters(request): Parameters<PublishGitAnnouncementRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_publish_git_announcement", async {
            let ctx = GitPublishContext::resolve(self, request.visibility.as_deref()).await?;
            let unsigned = hkask_git_nostr::build_repo_announcement(
                hkask_git_nostr::RepoAnnouncementInput {
                    repo_id: request.repo_id,
                    visibility: ctx.visibility,
                    name: request.name,
                    description: request.description,
                    clone_urls: request.clone_urls,
                    web_urls: request.web_urls,
                    relays_override: Vec::new(),
                    earliest_unique_commit: request.earliest_unique_commit,
                    maintainers: request.maintainers,
                    upstream_fork: request.upstream_fork,
                    hashtags: request.hashtags,
                },
                &ctx.config,
            )
            .map_err(|err| McpToolError::invalid_argument(err.to_string()))?;

            let escalation = request.visibility_escalation;
            self.publish_signed_event_in_session(
                ctx.session,
                "git announcement",
                |ipc, now_secs, _| {
                    sign_nip34(
                        ipc,
                        now_secs,
                        unsigned.kind,
                        unsigned.content,
                        unsigned.tags,
                        ctx.visibility_label,
                        unsigned.target_relays,
                        escalation,
                    )
                },
            )
            .await
        })
        .await
    }

    #[tool(
        description = "Publish a NIP-34 kind 30618 Git repository ref-state event (branch/tag commit tips and HEAD). Defaults to visibility='private' (local loopback relay only, never public seed relays). Signed inside the editor process via SignNostrGitNip34."
    )]
    pub async fn nostr_publish_git_state(
        &self,
        Parameters(request): Parameters<PublishGitStateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_publish_git_state", async {
            let ctx = GitPublishContext::resolve(self, request.visibility.as_deref()).await?;
            let refs: Vec<(String, String)> =
                request.refs.into_iter().map(|[r, c]| (r, c)).collect();
            let unsigned = hkask_git_nostr::build_repo_state(
                hkask_git_nostr::RepoStateInput {
                    repo_id: request.repo_id,
                    visibility: ctx.visibility,
                    refs,
                    head_branch: request.head_branch,
                    relays_override: Vec::new(),
                },
                &ctx.config,
            )
            .map_err(|err| McpToolError::invalid_argument(err.to_string()))?;

            let escalation = request.visibility_escalation;
            self.publish_signed_event_in_session(ctx.session, "git state", |ipc, now_secs, _| {
                sign_nip34(
                    ipc,
                    now_secs,
                    unsigned.kind,
                    unsigned.content,
                    unsigned.tags,
                    ctx.visibility_label,
                    unsigned.target_relays,
                    escalation,
                )
            })
            .await
        })
        .await
    }

    #[tool(
        description = "Publish a NIP-34 kind 1621 Git issue referencing a repository coordinate (30617:<pubkey-hex>:<repo-id>). Defaults to visibility='private' (local loopback relay only). Signed inside the editor via SignNostrGitNip34."
    )]
    pub async fn nostr_publish_git_issue(
        &self,
        Parameters(request): Parameters<PublishGitIssueRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_publish_git_issue", async {
            let repo_address = validate_address_coordinate(&request.repo_address)
                .map_err(|e| McpToolError::invalid_argument(format!("repo_address: {e}")))?;
            if !repo_address.starts_with("30617:") {
                return Err(McpToolError::invalid_argument(
                    "repo_address must be a kind 30617 coordinate (`30617:<64-hex>:<repo-id>`)",
                ));
            }
            let content = request.content.trim().to_string();
            if content.is_empty() || content.len() > 32 * 1024 {
                return Err(McpToolError::invalid_argument(
                    "content must be non-empty and at most 32 KiB",
                ));
            }
            let ctx = GitPublishContext::resolve(self, request.visibility.as_deref()).await?;
            let target_relays = ctx.target_relays()?;
            let repo_owner = repo_address
                .split(':')
                .nth(1)
                .unwrap_or_default()
                .to_string();
            let mut tags = vec![
                vec!["a".to_string(), repo_address],
                vec!["p".to_string(), repo_owner],
            ];
            if let Some(subject) = request
                .subject
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                tags.push(vec!["subject".to_string(), subject.to_string()]);
            }
            for label in request.labels {
                let trimmed = label.trim();
                if !trimmed.is_empty() {
                    tags.push(vec!["t".to_string(), trimmed.to_string()]);
                }
            }
            self.publish_signed_event_in_session(ctx.session, "git issue", |ipc, now_secs, _| {
                sign_nip34(
                    ipc,
                    now_secs,
                    hkask_git_nostr::KIND_ISSUE,
                    content,
                    tags,
                    ctx.visibility_label,
                    target_relays,
                    false,
                )
            })
            .await
        })
        .await
    }

    #[tool(
        description = "Publish a NIP-34 kind 1617 Git patch (maximum 60 KiB) to a validated 30617 repository coordinate. Validates the patch, commit id, owner, and optional earliest unique commit before signing. Contacts the network through the configured private/local or public Git relays; the signed event and relay messages are untrusted third-party data. The editor signs via SignNostrGitNip34 after the operator's approval; this server holds no key. The receipt carries the signed event, per-relay outcomes, and read-back."
    )]
    pub async fn nostr_publish_git_patch(
        &self,
        Parameters(request): Parameters<PublishGitPatchRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_publish_git_patch", async {
            publish_git_contribution(
                self,
                request.visibility.as_deref(),
                &request.repo_address,
                request.earliest_unique_commit,
                hkask_git_nostr::ContributionKind::Patch {
                    patch_body: request.patch_body,
                    commit_id: request.commit_id,
                    is_root: request.is_root,
                    is_root_revision: request.is_root_revision,
                    predecessor_event_id: request.predecessor_event_id,
                    predecessor_relay: request.predecessor_relay,
                },
                "git patch",
            )
            .await
        })
        .await
    }

    #[tool(
        description = "Publish a NIP-34 kind 1618 Git pull request with subject, Markdown body, tip commit, clone URLs, optional branch and merge base. Local bounds are a 32 KiB body, 256-byte subject and branch, one to eight clone URLs of at most 2 KiB each, and 40 KiB aggregate variable fields. Validates bounds, the 30617 coordinate, owner, commits, URLs, and optional earliest unique commit before relay or signing work. Contacts the network through the configured private/local or public Git relays; the editor signs via SignNostrGitNip34 after the operator's approval. The receipt carries the signed event, per-relay outcomes, and read-back."
    )]
    pub async fn nostr_publish_git_pull_request(
        &self,
        Parameters(request): Parameters<PublishGitPullRequestRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_publish_git_pull_request", async {
            publish_git_contribution(
                self,
                request.visibility.as_deref(),
                &request.repo_address,
                request.earliest_unique_commit,
                hkask_git_nostr::ContributionKind::PullRequest {
                    subject: request.subject,
                    body_markdown: request.body_markdown,
                    tip_commit: request.tip_commit,
                    clone_urls: request.clone_urls,
                    branch_name: request.branch_name,
                    merge_base: request.merge_base,
                },
                "git pull request",
            )
            .await
        })
        .await
    }

    #[tool(
        description = "Publish a NIP-34 kind 1619 pull-request update naming the original PR event and author, its new tip commit, clone URLs, and optional merge base. Allows one to eight clone URLs of at most 2 KiB each, within the 40 KiB aggregate bound. Validates bounds, the 30617 coordinate, root id and author, commits, URLs, and optional earliest unique commit before relay or signing work. Contacts the network through the configured private/local or public Git relays; the editor signs via SignNostrGitNip34 after the operator's approval. The receipt carries the signed event, per-relay outcomes, and read-back."
    )]
    pub async fn nostr_publish_git_pull_request_update(
        &self,
        Parameters(request): Parameters<PublishGitPullRequestUpdateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_publish_git_pull_request_update", async {
            let pr_event_id = identifiers::parse_event_id(&request.pr_event_id)
                .map_err(|error| refused("pr_event_id", error))?
                .to_hex();
            let pr_author_pubkey = identifiers::parse_public_key(&request.pr_author_pubkey)
                .map_err(|error| refused("pr_author_pubkey", error))?
                .to_hex();
            publish_git_contribution(
                self,
                request.visibility.as_deref(),
                &request.repo_address,
                request.earliest_unique_commit,
                hkask_git_nostr::ContributionKind::PullRequestUpdate {
                    pr_event_id,
                    pr_author_pubkey,
                    tip_commit: request.tip_commit,
                    clone_urls: request.clone_urls,
                    merge_base: request.merge_base,
                },
                "git pull request update",
            )
            .await
        })
        .await
    }

    #[tool(
        description = "Publish a NIP-34 status event (kind 1630=open, 1631=applied, 1632=closed, 1633=draft) targeting a patch, PR, or issue event. Optionally carries an accepted revision, root author, repository EUC, and applied-only merge-commit or applied-as-commits provenance with corresponding e/p/r tags. Validates every id and provenance combination before signing. Contacts the network through the configured private/local or public Git relays. Defaults to visibility='private' (local loopback relay only). Signed inside the editor via SignNostrGitNip34 after the operator's approval; the receipt carries the signed event."
    )]
    pub async fn nostr_publish_git_status(
        &self,
        Parameters(request): Parameters<PublishGitStatusRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_publish_git_status", async {
            let target_id = identifiers::parse_event_id(&request.target_event_id)
                .map_err(|error| refused("target_event_id", error))?;
            let kind = match request.status.trim().to_ascii_lowercase().as_str() {
                "open" => hkask_git_nostr::KIND_STATUS_OPEN,
                "applied" | "merged" | "resolved" => hkask_git_nostr::KIND_STATUS_APPLIED,
                "closed" => hkask_git_nostr::KIND_STATUS_CLOSED,
                "draft" => hkask_git_nostr::KIND_STATUS_DRAFT,
                other => {
                    return Err(McpToolError::invalid_argument(format!(
                        "status must be `open`, `applied`, `closed`, or `draft`, got `{other}`"
                    )));
                }
            };
            let accepted_revision = request
                .accepted_revision_event_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    identifiers::parse_event_id(value)
                        .map(|id| id.to_hex())
                        .map_err(|error| refused("accepted_revision_event_id", error))
                })
                .transpose()?;
            let merge_commit =
                optional_git_commit("merge_commit", request.merge_commit.as_deref())?;
            if request.applied_as_commits.len() > MAX_NAMED {
                return Err(McpToolError::invalid_argument(format!(
                    "applied_as_commits: at most {MAX_NAMED} commits are allowed"
                )));
            }
            let applied_as_commits = request
                .applied_as_commits
                .iter()
                .map(|commit| validate_git_commit("applied_as_commits", commit))
                .collect::<Result<Vec<_>, _>>()?;
            let root_author = request
                .root_author_pubkey
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    identifiers::parse_public_key(value)
                        .map(|key| key.to_hex())
                        .map_err(|error| refused("root_author_pubkey", error))
                })
                .transpose()?;
            let earliest_unique_commit = optional_git_commit(
                "earliest_unique_commit",
                request.earliest_unique_commit.as_deref(),
            )?;
            if kind != hkask_git_nostr::KIND_STATUS_APPLIED {
                if accepted_revision.is_some() {
                    return Err(McpToolError::invalid_argument(
                        "accepted_revision_event_id is valid only for applied status",
                    ));
                }
                if merge_commit.is_some() || !applied_as_commits.is_empty() {
                    return Err(McpToolError::invalid_argument(
                        "merge_commit and applied_as_commits are valid only for applied status",
                    ));
                }
            }
            if merge_commit.is_some() && !applied_as_commits.is_empty() {
                return Err(McpToolError::invalid_argument(
                    "merge_commit and applied_as_commits are alternatives; provide only one",
                ));
            }

            let mut tags = vec![vec![
                "e".to_string(),
                target_id.to_hex(),
                String::new(),
                "root".to_string(),
            ]];
            if let Some(revision) = accepted_revision {
                tags.push(vec![
                    "e".to_string(),
                    revision,
                    String::new(),
                    "reply".to_string(),
                ]);
            }
            if let Some(raw_addr) = request
                .repo_address
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let coord = validate_address_coordinate(raw_addr)
                    .map_err(|e| McpToolError::invalid_argument(format!("repo_address: {e}")))?;
                if !coord.starts_with("30617:") {
                    return Err(McpToolError::invalid_argument(
                        "repo_address must be a kind 30617 coordinate (`30617:<64-hex>:<repo-id>`)",
                    ));
                }
                tags.push(vec!["a".to_string(), coord]);
            }
            if let Some(author) = root_author {
                tags.push(vec!["p".to_string(), author]);
            }
            if let Some(euc) = earliest_unique_commit {
                tags.push(vec!["r".to_string(), euc]);
            }
            if let Some(merge) = merge_commit {
                tags.push(vec!["merge-commit".to_string(), merge.clone()]);
                tags.push(vec!["r".to_string(), merge]);
            }
            if !applied_as_commits.is_empty() {
                let mut applied_tag = vec!["applied-as-commits".to_string()];
                applied_tag.extend(applied_as_commits.iter().cloned());
                tags.push(applied_tag);
                tags.extend(
                    applied_as_commits
                        .into_iter()
                        .map(|commit| vec!["r".to_string(), commit]),
                );
            }
            let ctx = GitPublishContext::resolve(self, request.visibility.as_deref()).await?;
            let target_relays = ctx.target_relays()?;
            let note = request.note.unwrap_or_default().trim().to_string();
            self.publish_signed_event_in_session(ctx.session, "git status", |ipc, now_secs, _| {
                sign_nip34(
                    ipc,
                    now_secs,
                    kind,
                    note,
                    tags,
                    ctx.visibility_label,
                    target_relays,
                    false,
                )
            })
            .await
        })
        .await
    }
}

#[cfg(test)]
mod pull_request_bounds_tests {
    use super::*;

    fn valid_request() -> PublishGitPullRequestRequest {
        PublishGitPullRequestRequest {
            repo_address: format!("30617:{}:zed-kask", "ab".repeat(32)),
            subject: "Test PR".to_string(),
            body_markdown: String::new(),
            tip_commit: "a".repeat(40),
            clone_urls: vec!["https://git.example.com/zed-kask.git".to_string()],
            branch_name: None,
            merge_base: None,
            earliest_unique_commit: None,
            visibility: None,
        }
    }

    #[tokio::test]
    async fn excessive_fields_fail_before_relay_resolution() {
        let server = NostrClientServer::new(
            hkask_types::WebID::new(),
            Arc::new(Config::from_values(None, None)),
        );
        let clone_url = "https://git.example.com/zed-kask.git".to_string();
        let cases = vec![
            (
                "body_markdown",
                PublishGitPullRequestRequest {
                    body_markdown: "x".repeat(32 * 1024 + 1),
                    ..valid_request()
                },
            ),
            (
                "subject",
                PublishGitPullRequestRequest {
                    subject: "x".repeat(257),
                    ..valid_request()
                },
            ),
            (
                "branch_name",
                PublishGitPullRequestRequest {
                    branch_name: Some("x".repeat(257)),
                    ..valid_request()
                },
            ),
            (
                "clone_urls",
                PublishGitPullRequestRequest {
                    clone_urls: vec![clone_url; 9],
                    ..valid_request()
                },
            ),
            (
                "aggregate",
                PublishGitPullRequestRequest {
                    subject: "x".repeat(256),
                    body_markdown: "x".repeat(32 * 1024),
                    clone_urls: vec!["x".repeat(2048); 8],
                    branch_name: Some("x".repeat(256)),
                    ..valid_request()
                },
            ),
        ];

        for (field, request) in cases {
            let error = server
                .nostr_publish_git_pull_request(Parameters(request))
                .await
                .expect_err(field);
            assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
            let message = error.to_string();
            assert!(
                message.contains(field),
                "expected a {field} limit error before relay resolution, got: {message}"
            );
        }
    }
}
