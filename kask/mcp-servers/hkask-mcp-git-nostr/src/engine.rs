//! Git-Nostr operation engine. Each handler is a vertical workflow that runs
//! real Git commands, signs/publishes through the existing `nostr-client`
//! path, and records stage-level outcomes so partial success is explicit.

use crate::StringResult;
use std::path::PathBuf;
use std::sync::Arc;

use hkask_git_nostr::{ConnectionVisibility, RepositoryCoordinate};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::git::{Git, NETWORK_TIMEOUT};
use crate::hosting::{HostingProvider, HostingSettings, RepositoryPlan};
use crate::nostr::{Nostr, PublishOutcome};
use crate::store::{OperationState, OperationStore, StageState, redact_json};

#[derive(Debug, Clone)]
pub struct RuntimeSettings {
    pub visibility: ConnectionVisibility,
    pub visibility_label: String,
    pub hosting: HostingSettings,
}

impl RuntimeSettings {
    pub fn from_env() -> Self {
        let label = std::env::var("HKASK_GIT_NOSTR_VISIBILITY")
            .unwrap_or_else(|_| "private".to_string())
            .trim()
            .to_ascii_lowercase();
        let visibility = if label == "public" {
            ConnectionVisibility::Public
        } else {
            ConnectionVisibility::Private
        };
        Self {
            visibility,
            visibility_label: if visibility == ConnectionVisibility::Public {
                "public".to_string()
            } else {
                "private".to_string()
            },
            hosting: HostingSettings::from_env(),
        }
    }
}

#[derive(Clone)]
pub struct Engine {
    pub nostr: Nostr,
    pub store: Arc<OperationStore>,
    pub settings: RuntimeSettings,
}

pub struct OpCtx<'a> {
    engine: &'a Engine,
    pub op_id: &'a str,
    pub cancel: CancellationToken,
}

impl<'a> OpCtx<'a> {
    pub fn new(engine: &'a Engine, op_id: &'a str, cancel: CancellationToken) -> Self {
        Self {
            engine,
            op_id,
            cancel,
        }
    }

    pub fn progress(&self, message: impl Into<String>) {
        let message = message.into();
        self.engine.store.update_logged(self.op_id, |record| {
            record.push_progress(message);
        });
    }

    pub fn stage(&self, name: &str, state: StageState, detail: Option<String>) {
        let name = name.to_string();
        self.engine.store.update_logged(self.op_id, |record| {
            record.set_stage(&name, state, detail);
        });
    }

    pub fn check_cancel(&self) -> StringResult<()> {
        if self.cancel.is_cancelled() {
            Err("operation cancelled".to_string())
        } else {
            Ok(())
        }
    }

    pub fn record_publish(&self, outcome: &PublishOutcome) {
        let event_id = outcome.event_id.clone();
        let relays = outcome.relays.clone();
        let read_back = outcome.read_back.clone();
        self.engine.store.update_logged(self.op_id, |record| {
            if !record.event_ids.contains(&event_id) {
                record.event_ids.push(event_id);
            }
            record.relay_outcomes = relays;
            record.read_back = Some(read_back);
        });
    }
}

impl Engine {
    pub fn new(nostr: Nostr, store: Arc<OperationStore>, settings: RuntimeSettings) -> Self {
        Self {
            nostr,
            store,
            settings,
        }
    }

    pub async fn execute(&self, op_id: &str, request: Value, cancel: CancellationToken) {
        let Some(record) = self.store.get(op_id) else {
            return;
        };
        if record.cancel_requested || cancel.is_cancelled() {
            self.store.update_logged(op_id, |record| {
                record.state = OperationState::Cancelled;
                record.finished_at = Some(hkask_types::time::now_rfc3339());
                record.push_progress("cancelled before start");
            });
            return;
        }
        let kind = record.kind.clone();
        self.store.update_logged(op_id, |record| {
            record.state = OperationState::Running;
            record.started_at = Some(hkask_types::time::now_rfc3339());
            record.attempts = record.attempts.saturating_add(1);
            record.push_progress(format!("started {kind}"));
        });

        let ctx = OpCtx::new(self, op_id, cancel.clone());
        let result = match kind.as_str() {
            "clone" => self.op_clone(&ctx, &request).await,
            "fetch" => self.op_fetch(&ctx, &request).await,
            "pull" => self.op_pull(&ctx, &request).await,
            "push" => self.op_push(&ctx, &request).await,
            "login" => self.op_login(&ctx, &request).await,
            "init" => self.op_init(&ctx, &request).await,
            "create" => self.op_create(&ctx, &request).await,
            "announce" => self.op_announce(&ctx, &request).await,
            "fork" => self.op_fork(&ctx, &request).await,
            "set_push_url" => self.op_set_push_url(&ctx, &request).await,
            "pr_open" => self.op_pr_open(&ctx, &request).await,
            "pr_update" => self.op_pr_update(&ctx, &request).await,
            "pr_checkout" => self.op_pr_checkout(&ctx, &request).await,
            "send_patch" => self.op_send_patch(&ctx, &request).await,
            "am" => self.op_am(&ctx, &request).await,
            "backup" => self.op_backup(&ctx, &request).await,
            "restore" => self.op_restore(&ctx, &request).await,
            other => Err(format!("unknown operation kind `{other}`")),
        };

        let after = self.store.get(op_id);
        let publication_failed = after.as_ref().is_some_and(|record| {
            record.stages.iter().any(|stage| {
                stage.state == StageState::Failed
                    && matches!(
                        stage.name.as_str(),
                        "ref_state" | "pr_revision" | "announcement" | "patch"
                    )
            })
        });
        let object_push_failed = after.as_ref().is_some_and(|record| {
            record
                .stages
                .iter()
                .any(|stage| stage.name == "object_push" && stage.state == StageState::Failed)
        });
        let cancelled = cancel.is_cancelled();
        self.store.update_logged(op_id, |record| {
            record.finished_at = Some(hkask_types::time::now_rfc3339());
            match result {
                Ok(value) => {
                    record.state = if publication_failed {
                        OperationState::Reconciling
                    } else {
                        OperationState::Succeeded
                    };
                    record.result = Some(redact_json(value));
                    record.error = None;
                    record.push_progress(if publication_failed {
                        "completed with publication stages requiring reconciliation"
                    } else {
                        "succeeded"
                    });
                }
                Err(error) => {
                    record.state = if cancelled {
                        OperationState::Cancelled
                    } else if publication_failed && !object_push_failed {
                        OperationState::Reconciling
                    } else {
                        OperationState::Failed
                    };
                    record.error = Some(error.clone());
                    record.push_progress(if cancelled {
                        "cancelled".to_string()
                    } else {
                        format!("failed: {error}")
                    });
                }
            }
        });
    }

    pub(crate) fn git(&self, repo_path: String) -> StringResult<Git> {
        if repo_path.trim().is_empty() {
            return Err("repo_path is required".to_string());
        }
        let path = PathBuf::from(&repo_path);
        if !path.is_absolute() {
            return Err(format!("repo_path must be absolute: {repo_path}"));
        }
        Ok(Git::new(path))
    }

    async fn op_clone(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let repository = required_str(request, "repository")?;
        let directory = required_str(request, "directory")?;
        let directory_path = PathBuf::from(&directory);
        if !directory_path.is_absolute() {
            return Err("directory must be absolute".to_string());
        }
        let resolved = self.nostr.resolve(&repository).await?;
        if resolved.clone_urls.is_empty() {
            return Err("the verified announcement advertises no clone URLs".to_string());
        }
        let mut winning_url = None;
        let mut attempted_failures: Vec<Value> = Vec::new();
        for candidate in &resolved.clone_urls {
            ctx.progress(format!("cloning {repository} from {candidate}"));
            ctx.check_cancel()?;
            match Git::clone_repository(candidate, &directory_path, NETWORK_TIMEOUT).await {
                Ok(output) => match output.ensure("git clone") {
                    Ok(()) => {
                        winning_url = Some(candidate.clone());
                        break;
                    }
                    Err(error) => {
                        if directory_path.exists() {
                            let _ = std::fs::remove_dir_all(&directory_path);
                        }
                        attempted_failures.push(json!({"url": candidate, "error": error}));
                    }
                },
                Err(error) => {
                    if directory_path.exists() {
                        let _ = std::fs::remove_dir_all(&directory_path);
                    }
                    attempted_failures.push(json!({"url": candidate, "error": error}));
                }
            }
        }
        let object_url = winning_url.ok_or_else(|| {
            let details: Vec<String> = attempted_failures
                .iter()
                .map(|entry| {
                    format!(
                        "{}: {}",
                        entry["url"].as_str().unwrap_or("?"),
                        entry["error"].as_str().unwrap_or("failed")
                    )
                })
                .collect();
            format!(
                "git clone failed across all {} advertised clone URL(s): {}",
                attempted_failures.len(),
                details.join("; ")
            )
        })?;
        let git = Git::new(&directory_path);
        git.config_set("remote.origin.url", &repository).await?;
        configure_instead_of(&git, &repository, &object_url, None).await?;
        let mut result = json!({
            "repository": repository,
            "coordinate": resolved.coordinate,
            "object_store": object_url,
            "path": directory,
        });
        if !attempted_failures.is_empty() {
            result["attempted_failures"] = json!(attempted_failures);
        }
        Ok(result)
    }

    async fn op_fetch(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let remote = optional_str(request, "remote").unwrap_or_else(|| "origin".to_string());
        let refspec = optional_str(request, "refspec");
        ctx.progress(format!("fetching {remote}"));
        ctx.check_cancel()?;
        let output = git.fetch(&remote, refspec.as_deref()).await?;
        output.ensure("git fetch")?;
        Ok(json!({"remote": remote, "stdout": output.stdout, "stderr": output.stderr}))
    }

    async fn op_pull(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let remote = optional_str(request, "remote").unwrap_or_else(|| "origin".to_string());
        let branch = optional_str(request, "branch");
        let rebase = request
            .get("rebase")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        ctx.progress(format!("pulling {remote}"));
        ctx.check_cancel()?;
        let output = git.pull(&remote, branch.as_deref(), rebase).await?;
        output.ensure("git pull")?;
        Ok(json!({"remote": remote, "stdout": output.stdout, "stderr": output.stderr}))
    }

    async fn op_login(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let provider_name = self
            .settings
            .hosting
            .provider_name(optional_str(request, "provider").as_deref())?;
        let provider = HostingProvider::parse(&provider_name)?;
        let token = required_str(request, "token")?;
        let username_hint = optional_str(request, "username");
        let git = self.git(required_str(request, "repo_path")?)?;
        ctx.progress(format!("validating {provider_name} hosting credentials"));
        ctx.check_cancel()?;
        let username = provider
            .login(
                &self.settings.hosting,
                &token,
                username_hint.as_deref(),
                &git,
            )
            .await?;
        Ok(json!({
            "provider": provider_name,
            "username": username,
            "credential_url": provider.credential_url(),
            "token_stored_in_git_credential_helper": true,
        }))
    }

    async fn op_init(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let repo_id = required_str(request, "repo_id")?;
        let owner = self
            .nostr
            .configured_pubkey()
            .ok_or_else(|| "kask.nostr.npub is not configured".to_string())?;
        let coordinate =
            RepositoryCoordinate::new(&owner, &repo_id).map_err(|error| error.to_string())?;
        let fetch_urls = git.remote_urls("origin", false).await?;
        if fetch_urls.is_empty() {
            return Err("origin has no fetch URL".to_string());
        }
        let push_urls = git.remote_urls("origin", true).await?;
        let preserve_push = !push_urls.is_empty() && push_urls != fetch_urls;
        if preserve_push && push_urls.iter().any(|url| url.starts_with("nostr://")) {
            return Err("origin's push URL cannot invoke the Nostr remote helper".to_string());
        }
        ctx.progress(format!("announcing {coordinate}"));
        ctx.check_cancel()?;
        let outcome = self
            .publish_announcement_stage(
                ctx,
                hkask_mcp_nostr_client::server::PublishGitAnnouncementRequest {
                    repo_id: repo_id.clone(),
                    visibility: Some(self.settings.visibility_label.clone()),
                    name: optional_str(request, "name"),
                    description: optional_str(request, "description"),
                    clone_urls: fetch_urls.clone(),
                    web_urls: string_array(request.get("web_urls")),
                    earliest_unique_commit: optional_str(request, "earliest_unique_commit"),
                    maintainers: string_array(request.get("maintainers")),
                    upstream_fork: optional_str(request, "upstream_fork"),
                    hashtags: string_array(request.get("hashtags")),
                    visibility_escalation: false,
                },
                "no relay accepted the announcement",
                "no relay accepted the repository announcement",
            )
            .await?;
        let npub = self
            .nostr
            .configured_npub()
            .ok_or_else(|| "kask.nostr.npub is not configured".to_string())?;
        let origin = format!("nostr://{npub}/{repo_id}");
        if preserve_push {
            git.config_unset_all("remote.origin.pushurl").await?;
        }
        let push_url = if preserve_push {
            push_urls.first().map(String::as_str)
        } else {
            None
        };
        configure_instead_of(&git, &origin, &fetch_urls[0], push_url).await?;
        Ok(json!({
            "coordinate": coordinate.as_str(),
            "origin": origin,
            "event_id": outcome.event_id,
            "accepted_relays": outcome.accepted_relays(),
            "read_back": outcome.read_back,
        }))
    }

    async fn op_create(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let repo_id = required_str(request, "repo_id")?;
        let directory = required_str(request, "directory")?;
        let directory_path = PathBuf::from(&directory);
        if !directory_path.is_absolute() {
            return Err("directory must be absolute".to_string());
        }
        if directory_path.exists() {
            return Err(format!("directory already exists: {directory}"));
        }
        let provider_name = self
            .settings
            .hosting
            .provider_name(optional_str(request, "provider").as_deref())?;
        let provider = HostingProvider::parse(&provider_name)?;
        let credential_dir = directory_path
            .parent()
            .filter(|parent| parent.exists())
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        let credential_git = Git::new(&credential_dir);
        let git = Git::new(&directory_path);
        let plan = provider
            .plan(&self.settings.hosting, &repo_id, &credential_git)
            .await?;
        ctx.progress(format!(
            "provisioning {} repository {}/{}",
            plan.provider, plan.owner, repo_id
        ));
        ctx.check_cancel()?;
        provider
            .provision(&self.settings.hosting, &repo_id, &credential_git)
            .await?;
        ctx.stage("object_store", StageState::Succeeded, None);
        // Publish announcement BEFORE initializing the local directory so an
        // announcement failure does not leave an existing directory blocking
        // retry (GI-214).
        let outcome = self
            .publish_announcement_stage(
                ctx,
                hkask_mcp_nostr_client::server::PublishGitAnnouncementRequest {
                    repo_id: repo_id.clone(),
                    visibility: Some(self.settings.visibility_label.clone()),
                    name: optional_str(request, "name").or_else(|| Some(repo_id.clone())),
                    description: optional_str(request, "description"),
                    clone_urls: vec![plan.clone_url.clone()],
                    web_urls: string_array(request.get("web_urls")),
                    earliest_unique_commit: None,
                    maintainers: Vec::new(),
                    upstream_fork: None,
                    hashtags: Vec::new(),
                    visibility_escalation: false,
                },
                "no relay accepted the announcement",
                &format!(
                    "hosted repository {} was created but no relay accepted its announcement",
                    plan.clone_url
                ),
            )
            .await?;
        git.init().await?;
        let npub = self
            .nostr
            .configured_npub()
            .ok_or_else(|| "kask.nostr.npub is not configured".to_string())?;
        let origin = format!("nostr://{npub}/{repo_id}");
        git.add_remote("origin", &origin).await?;
        configure_instead_of(&git, &origin, &plan.clone_url, Some(&plan.push_url)).await?;
        Ok(json!({
            "path": directory_path,
            "origin": origin,
            "object_store": plan.clone_url,
            "push_url": plan.push_url,
            "provider": plan.provider,
            "event_id": outcome.event_id,
            "accepted_relays": outcome.accepted_relays(),
        }))
    }

    async fn op_announce(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let origin = git
            .config_get("remote.origin.url")
            .await?
            .ok_or_else(|| "origin has no URL".to_string())?;
        let resolved = self.nostr.resolve(&origin).await?;
        let signer = self
            .nostr
            .configured_pubkey()
            .ok_or_else(|| "kask.nostr.npub is not configured".to_string())?;
        if signer != resolved.owner_pubkey {
            return Err(
                "only the repository announcement author can update its metadata".to_string(),
            );
        }
        ctx.progress(format!("republishing {}", resolved.coordinate));
        ctx.check_cancel()?;
        let outcome = self
            .publish_announcement_stage(
                ctx,
                hkask_mcp_nostr_client::server::PublishGitAnnouncementRequest {
                    repo_id: resolved.identifier.clone(),
                    visibility: Some(self.settings.visibility_label.clone()),
                    name: optional_str(request, "name").or_else(|| resolved.name.clone()),
                    description: optional_str(request, "description")
                        .or_else(|| resolved.description.clone()),
                    clone_urls: {
                        let requested = string_array(request.get("clone_urls"));
                        if requested.is_empty() {
                            resolved.clone_urls.clone()
                        } else {
                            requested
                        }
                    },
                    web_urls: {
                        let requested = string_array(request.get("web_urls"));
                        if requested.is_empty() {
                            resolved.web_urls.clone()
                        } else {
                            requested
                        }
                    },
                    earliest_unique_commit: resolved.earliest_unique_commit.clone(),
                    maintainers: {
                        let requested = string_array(request.get("maintainers"));
                        if requested.is_empty() {
                            resolved.maintainers.clone()
                        } else {
                            requested
                        }
                    },
                    upstream_fork: optional_str(request, "upstream_fork")
                        .or(resolved.upstream.clone()),
                    hashtags: string_array(request.get("hashtags")),
                    visibility_escalation: false,
                },
                "no relay accepted the announcement",
                "no relay accepted the repository announcement",
            )
            .await?;
        Ok(json!({
            "coordinate": resolved.coordinate,
            "event_id": outcome.event_id,
            "accepted_relays": outcome.accepted_relays(),
            "read_back": outcome.read_back,
        }))
    }

    async fn op_fork(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let remotes = git.remotes().await?;
        if !remotes.iter().any(|remote| remote == "origin") {
            return Err("git nostr fork requires an origin remote".to_string());
        }
        let configured_upstream = remotes.iter().any(|remote| remote == "upstream");
        let source_remote = if configured_upstream {
            "upstream"
        } else {
            "origin"
        };
        let source_url = git
            .config_get(&format!("remote.{source_remote}.url"))
            .await?
            .ok_or_else(|| format!("remote `{source_remote}` has no URL"))?;
        let source_resolved = self.nostr.resolve(&source_url).await.ok();
        let source_id = source_resolved.as_ref().map(|repo| repo.identifier.clone());
        let name = match optional_str(request, "repo_id").or(source_id) {
            Some(name) => name,
            None => {
                return Err(
                    "repository-id is required when the source is not a Nostr repository"
                        .to_string(),
                );
            }
        };
        let owner = self
            .nostr
            .configured_pubkey()
            .ok_or_else(|| "kask.nostr.npub is not configured".to_string())?;
        let fork_coordinate =
            RepositoryCoordinate::new(&owner, &name).map_err(|error| error.to_string())?;
        if let Some(source) = &source_resolved {
            if source.coordinate == fork_coordinate.as_str() {
                return Err("fork would reuse the upstream Nostr repository address".to_string());
            }
        }
        let npub = self
            .nostr
            .configured_npub()
            .ok_or_else(|| "kask.nostr.npub is not configured".to_string())?;
        let fork_origin = format!("nostr://{npub}/{name}");
        let existing = self.nostr.resolve(&fork_origin).await.ok();
        let creating = existing.is_none();
        let upstream_tag = source_resolved
            .as_ref()
            .map(|repo| repo.coordinate.clone())
            .unwrap_or_else(|| source_url.clone());
        let mut plan: Option<RepositoryPlan> = None;
        let mut seeded_branch = None;

        if creating {
            if configured_upstream {
                return Err("cannot create a fork while upstream is already configured".to_string());
            }
            let provider_name = self
                .settings
                .hosting
                .provider_name(optional_str(request, "provider").as_deref())?;
            let provider = HostingProvider::parse(&provider_name)?;
            let provider_plan = provider.plan(&self.settings.hosting, &name, &git).await?;
            ctx.progress(format!("provisioning fork {}/{name}", provider_plan.owner));
            ctx.check_cancel()?;
            let source_candidates: Vec<String> = source_resolved
                .as_ref()
                .filter(|resolved| !resolved.clone_urls.is_empty())
                .map(|resolved| resolved.clone_urls.clone())
                .unwrap_or_else(|| vec![source_url.clone()]);
            let mut selected_source = None;
            let mut source_failures = Vec::new();
            for candidate in &source_candidates {
                match git.ls_remote(candidate).await {
                    Ok(snapshot) => {
                        selected_source = Some((candidate.clone(), snapshot));
                        break;
                    }
                    Err(error) => {
                        source_failures.push(format!("{candidate}: {error}"));
                    }
                }
            }
            let (source_transport, snapshot) = selected_source.ok_or_else(|| {
                format!(
                    "ls-remote failed across all {} candidate URL(s): {}",
                    source_candidates.len(),
                    source_failures.join("; ")
                )
            })?;
            let head = snapshot
                .head_branch
                .clone()
                .ok_or_else(|| "source repository has no HEAD branch".to_string())?;
            let branch = head
                .strip_prefix("refs/heads/")
                .unwrap_or(&head)
                .to_string();
            provider
                .provision(&self.settings.hosting, &name, &git)
                .await?;
            let fetch = git.fetch(&source_transport, Some(&branch)).await?;
            fetch.ensure("fetch fork source")?;
            let tip = git.rev_parse("FETCH_HEAD").await?;
            let push = git
                .push(
                    &provider_plan.push_url,
                    &format!("{tip}:refs/heads/{branch}"),
                    false,
                )
                .await?;
            push.ensure("seed fork")?;
            seeded_branch = Some(branch);
            plan = Some(provider_plan);
        } else if let Some(existing) = &existing {
            if existing.upstream.as_deref() != Some(upstream_tag.as_str()) {
                return Err(
                    "an existing announcement at the fork address has a different upstream"
                        .to_string(),
                );
            }
        }

        let clone_url = plan
            .as_ref()
            .map(|plan| plan.clone_url.clone())
            .or_else(|| {
                existing
                    .as_ref()
                    .and_then(|repo| repo.clone_urls.first().cloned())
            })
            .ok_or_else(|| "fork has no clone URL".to_string())?;
        let name_override = optional_str(request, "name");
        let description_override = optional_str(request, "description");
        if creating || name_override.is_some() || description_override.is_some() {
            self.publish_announcement_stage(
                ctx,
                hkask_mcp_nostr_client::server::PublishGitAnnouncementRequest {
                    repo_id: name.clone(),
                    visibility: Some(self.settings.visibility_label.clone()),
                    name: name_override.or_else(|| Some(name.clone())),
                    description: description_override,
                    clone_urls: vec![clone_url.clone()],
                    web_urls: Vec::new(),
                    earliest_unique_commit: None,
                    maintainers: Vec::new(),
                    upstream_fork: Some(upstream_tag.clone()),
                    hashtags: Vec::new(),
                    visibility_escalation: false,
                },
                "no relay accepted the fork announcement",
                "fork was created but no relay accepted its announcement",
            )
            .await?;
        }

        if !configured_upstream {
            git.rename_remote("origin", "upstream").await?;
            git.add_remote("origin", &fork_origin).await?;
            git.config_set("remote.pushDefault", "origin").await?;
        }
        configure_instead_of(
            &git,
            &fork_origin,
            &clone_url,
            plan.as_ref().map(|p| p.push_url.as_str()),
        )
        .await?;
        Ok(json!({
            "fork": fork_origin,
            "created": creating,
            "seeded_branch": seeded_branch,
            "object_store": clone_url,
            "upstream": upstream_tag,
        }))
    }

    async fn publish_announcement_stage(
        &self,
        ctx: &OpCtx<'_>,
        announcement: hkask_mcp_nostr_client::server::PublishGitAnnouncementRequest,
        stage_error: &str,
        return_error: &str,
    ) -> StringResult<crate::nostr::PublishOutcome> {
        let outcome = self.nostr.publish_announcement(announcement).await?;
        ctx.record_publish(&outcome);
        if outcome.accepted == 0 {
            ctx.stage(
                "announcement",
                StageState::Failed,
                Some(stage_error.to_string()),
            );
            return Err(return_error.to_string());
        }
        ctx.stage("announcement", StageState::Succeeded, None);
        Ok(outcome)
    }

    async fn op_set_push_url(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let push = required_str(request, "push_url")?;
        if push.starts_with("nostr://") {
            return Err("push URL cannot invoke the Nostr remote helper".to_string());
        }
        let origin = git
            .config_get("remote.origin.url")
            .await?
            .ok_or_else(|| "origin has no URL".to_string())?;
        let resolved = self.nostr.resolve(&origin).await?;
        if resolved.clone_urls.is_empty() {
            return Err("repository has no clone URLs".to_string());
        }
        ctx.progress(format!("setting push URL for {}", resolved.coordinate));
        for (key, value) in git.config_regexp("^url\\..*\\.pushinsteadof$").await? {
            if value == origin {
                let _ = git.config_unset_all(&key).await;
            }
        }
        git.config_set(&format!("url.{push}.pushInsteadOf"), &origin)
            .await?;
        git.config_unset_all("remote.origin.pushurl").await?;
        Ok(json!({
            "coordinate": resolved.coordinate,
            "push_url": push,
            "fetch_urls": resolved.clone_urls,
        }))
    }
}

pub(crate) async fn configure_instead_of(
    git: &Git,
    identity_url: &str,
    clone_url: &str,
    push_url: Option<&str>,
) -> StringResult<()> {
    configure_instead_of_remote(git, "origin", identity_url, clone_url, push_url).await
}

pub(crate) async fn configure_instead_of_remote(
    git: &Git,
    remote: &str,
    identity_url: &str,
    clone_url: &str,
    push_url: Option<&str>,
) -> StringResult<()> {
    git.config_set(&format!("remote.{remote}.url"), identity_url)
        .await?;
    git.config_set(&format!("url.{clone_url}.insteadOf"), identity_url)
        .await?;
    // Clear any stale `url.*.pushInsteadOf` entries targeting `identity_url`
    // before writing the new push override (or resetting push to `clone_url`).
    for (key, value) in git.config_regexp("^url\\..*\\.pushinsteadof$").await? {
        if value == identity_url {
            let _ = git.config_unset_all(&key).await;
        }
    }
    if let Some(push_url) = push_url.filter(|push_url| *push_url != clone_url) {
        git.config_set(&format!("url.{push_url}.pushInsteadOf"), identity_url)
            .await?;
    }
    let fetch = git.remote_url(remote, false).await?;
    let push = git.remote_url(remote, true).await?;
    if fetch != clone_url || push != push_url.unwrap_or(clone_url) {
        return Err(format!(
            "object-store configuration did not take effect (fetch={fetch}, push={push})"
        ));
    }
    Ok(())
}

pub(crate) fn required_str(request: &Value, key: &str) -> StringResult<String> {
    request
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{key} is required"))
}

pub(crate) fn optional_str(request: &Value, key: &str) -> Option<String> {
    request
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(crate) fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
