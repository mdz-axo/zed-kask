//! Push, pull-request, and patch workflows.

use crate::StringResult;
use hkask_git_nostr::{KIND_PULL_REQUEST, PullRequest, Repository, pull_request_target};
use hkask_mcp_nostr_client::server::{
    PublishGitPatchRequest, PublishGitPullRequestRequest, PublishGitPullRequestUpdateRequest,
};
use nostr_sdk::prelude::{
    EventId, FromBech32, Kind, Nip19, Nip19Event, PublicKey, RelayUrl, ToBech32,
};
use serde_json::{Value, json};

use crate::engine::{Engine, OpCtx, configure_instead_of_remote, optional_str, required_str};
use crate::git::Git;
use crate::store::StageState;

struct PrInfo {
    root_id: String,
    coordinate: String,
    author_pubkey: String,
    branch_name: Option<String>,
    revision_commit: String,
    revision_clone_urls: Vec<String>,
    revision_event_id: String,
    status_kind: u16,
    can_update: bool,
}

impl Engine {
    pub(crate) async fn op_push(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let remote = optional_str(request, "remote").unwrap_or_else(|| "origin".to_string());
        let branch = match optional_str(request, "branch") {
            Some(branch) => branch,
            None => git.current_branch().await?,
        };
        let remote_branch =
            optional_str(request, "remote_branch").unwrap_or_else(|| branch.clone());
        let force = request
            .get("force")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let set_upstream = request
            .get("set_upstream")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let raw_url = git
            .config_get(&format!("remote.{remote}.url"))
            .await?
            .ok_or_else(|| format!("remote `{remote}` has no URL"))?;
        let mut resolved = None;
        if raw_url.starts_with("nostr://") {
            let repo = self.nostr.resolve(&raw_url).await?;
            let clone_url = repo
                .clone_urls
                .first()
                .cloned()
                .ok_or_else(|| "repository announcement has no clone URL".to_string())?;
            let existing_push = git
                .remote_url(&remote, true)
                .await
                .ok()
                .filter(|u| !u.starts_with("nostr://") && u != &clone_url);
            let push_url = optional_str(request, "push_url").or(existing_push);
            configure_instead_of_remote(&git, &remote, &raw_url, &clone_url, push_url.as_deref())
                .await?;
            resolved = Some(repo);
        } else if let Some(override_url) = optional_str(request, "push_url") {
            git.config_set(&format!("url.{override_url}.pushInsteadOf"), &raw_url)
                .await?;
        }
        let object_store = git.remote_url(&remote, true).await?;

        let refspec = format!("{branch}:{remote_branch}");
        ctx.progress(format!("pushing {refspec} to {object_store}"));
        ctx.check_cancel()?;
        let output = git.push(&remote, &refspec, force).await?;
        if !output.success {
            ctx.stage(
                "object_push",
                StageState::Failed,
                Some(output.stderr.trim().to_string()),
            );
            return Err(format!(
                "git push failed: {}",
                if output.stderr.trim().is_empty() {
                    output.stdout.trim()
                } else {
                    output.stderr.trim()
                }
            ));
        }
        ctx.stage("object_push", StageState::Succeeded, None);
        if set_upstream {
            git.config_set(&format!("branch.{branch}.remote"), &remote)
                .await?;
            git.config_set(
                &format!("branch.{branch}.merge"),
                &format!("refs/heads/{remote_branch}"),
            )
            .await?;
        }

        let mut result = json!({
            "object_push": "succeeded",
            "object_store": object_store,
            "refspec": refspec,
            "stdout": output.stdout,
            "stderr": output.stderr,
        });

        let Some(repo) = resolved else {
            ctx.stage(
                "ref_state",
                StageState::Skipped,
                Some("remote is not a Nostr repository".to_string()),
            );
            return Ok(result);
        };

        let snapshot = git.ls_remote(&remote).await?;
        let head_branch = snapshot
            .head_branch
            .as_deref()
            .and_then(|head| head.strip_prefix("refs/heads/"))
            .map(str::to_string);
        ctx.progress("publishing NIP-34 ref-state");
        match self
            .nostr
            .publish_state(
                repo.identifier.clone(),
                self.settings.visibility_label.clone(),
                snapshot.refs.clone(),
                head_branch,
            )
            .await
        {
            Ok(outcome) if outcome.accepted > 0 => {
                ctx.record_publish(&outcome);
                ctx.stage("ref_state", StageState::Succeeded, None);
                result["ref_state"] = json!({
                    "state": "succeeded",
                    "event_id": outcome.event_id,
                    "accepted_relays": outcome.accepted_relays(),
                    "read_back": outcome.read_back,
                });
            }
            Ok(outcome) => {
                ctx.record_publish(&outcome);
                ctx.stage(
                    "ref_state",
                    StageState::Failed,
                    Some("no relay accepted the ref-state event".to_string()),
                );
                result["ref_state"] = json!({
                    "state": "failed",
                    "event_id": outcome.event_id,
                    "relays": outcome.relays,
                });
            }
            Err(error) => {
                ctx.stage("ref_state", StageState::Failed, Some(error.clone()));
                result["ref_state"] = json!({"state": "failed", "error": error});
            }
        }

        let associations = git
            .config_get_all(&format!("branch.{branch}.nostr-pr"))
            .await?;
        if associations.is_empty() {
            ctx.stage(
                "pr_revision",
                StageState::Skipped,
                Some("branch has no PR association".to_string()),
            );
            return Ok(result);
        }
        let signer = self
            .nostr
            .configured_pubkey()
            .ok_or_else(|| "kask.nostr.npub is not configured".to_string())?;
        let commit = git.rev_parse(&branch).await?;
        let source_url = self.source_clone_url(&git, &commit).await?;
        let mut revisions = Vec::new();
        let mut failures = Vec::new();
        for association in associations {
            match self
                .publish_revision_for_association(
                    &git,
                    &association,
                    &signer,
                    &commit,
                    &source_url,
                    force,
                )
                .await
            {
                Ok(value) => revisions.push(value),
                Err(error) => failures.push(error),
            }
        }
        if failures.is_empty() {
            ctx.stage("pr_revision", StageState::Succeeded, None);
        } else {
            ctx.stage("pr_revision", StageState::Failed, Some(failures.join("; ")));
        }
        result["pr_revision"] = json!({
            "state": if failures.is_empty() { "succeeded" } else { "failed" },
            "revisions": revisions,
            "failures": failures,
        });
        Ok(result)
    }

    async fn source_clone_url(&self, git: &Git, commit: &str) -> StringResult<String> {
        let origin = git
            .config_get("remote.origin.url")
            .await?
            .ok_or_else(|| "origin has no URL".to_string())?;
        let source = self.nostr.resolve(&origin).await?;
        for url in &source.clone_urls {
            if git.advertises_commit(url, commit).await? {
                return Ok(url.clone());
            }
        }
        Err(format!(
            "no announced origin clone URL advertises {commit}; push the branch to origin first"
        ))
    }

    async fn publish_revision_for_association(
        &self,
        git: &Git,
        association: &str,
        _signer: &str,
        commit: &str,
        source_url: &str,
        force: bool,
    ) -> StringResult<Value> {
        let pr = self.load_pr(association).await?;
        if !pr.can_update {
            return Err(format!("signer may not update pull request {}", pr.root_id));
        }
        if pr.revision_commit == commit {
            return Ok(json!({
                "association": association,
                "state": "already_current",
                "commit": commit,
            }));
        }
        if !force {
            if !git.has_commit(&pr.revision_commit).await {
                let mut fetched = false;
                for url in &pr.revision_clone_urls {
                    if git.fetch_url_commit(url, &pr.revision_commit).await.is_ok() {
                        fetched = true;
                        break;
                    }
                }
                if !fetched {
                    return Err(format!(
                        "could not fetch current PR tip {} for ancestry check",
                        pr.revision_commit
                    ));
                }
            }
            if !git.is_ancestor(&pr.revision_commit, commit).await? {
                return Err(
                    "update is not a fast-forward; use force to replace the current PR tip"
                        .to_string(),
                );
            }
        }
        let outcome = self
            .nostr
            .publish_pr_update(PublishGitPullRequestUpdateRequest {
                repo_address: pr.coordinate.clone(),
                pr_event_id: pr.root_id.clone(),
                pr_author_pubkey: pr.author_pubkey.clone(),
                tip_commit: commit.to_string(),
                clone_urls: vec![source_url.to_string()],
                merge_base: None,
                earliest_unique_commit: None,
                visibility: Some(self.settings.visibility_label.clone()),
            })
            .await?;
        if outcome.accepted == 0 {
            return Err(format!(
                "no relay accepted the PR revision for {}",
                pr.root_id
            ));
        }
        Ok(json!({
            "association": association,
            "state": "updated",
            "event_id": outcome.event_id,
            "commit": commit,
            "accepted_relays": outcome.accepted_relays(),
            "read_back": outcome.read_back,
        }))
    }

    pub(crate) async fn op_pr_open(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let branch = git.current_branch().await?;
        let commit = git.rev_parse("HEAD").await?;
        let destination =
            optional_str(request, "destination").unwrap_or_else(|| "upstream".to_string());
        let remotes = git.remotes().await?;
        let target_url = if remotes.iter().any(|remote| remote == &destination) {
            git.config_get(&format!("remote.{destination}.url"))
                .await?
                .ok_or_else(|| format!("remote `{destination}` has no URL"))?
        } else {
            destination.clone()
        };
        let target = self.nostr.resolve(&target_url).await?;
        let source_url = self.source_clone_url(&git, &commit).await?;
        let subject = match optional_str(request, "subject") {
            Some(subject) => subject,
            None => git.log_subject("HEAD").await?,
        };
        let body = match optional_str(request, "body") {
            Some(body) => body,
            None => git.log_body("HEAD").await?,
        };
        ctx.progress(format!("opening PR against {}", target.coordinate));
        ctx.check_cancel()?;
        if let Some(author) = self.nostr.configured_pubkey() {
            let existing = self
                .nostr
                .fetch_events(hkask_mcp_nostr_client::server::FetchEventsRequest {
                    authors: Some(vec![author]),
                    address_references: Some(vec![target.coordinate.clone()]),
                    kinds: Some(vec![KIND_PULL_REQUEST]),
                    limit: Some(100),
                    ..Default::default()
                })
                .await
                .unwrap_or_default();
            let matching = existing.iter().find(|event| {
                let tags = event.get("tags").and_then(Value::as_array);
                let has = |name: &str, value: &str| {
                    tags.is_some_and(|tags| {
                        tags.iter().any(|tag| {
                            tag.as_array().is_some_and(|tag| {
                                tag.first().and_then(Value::as_str) == Some(name)
                                    && tag.get(1).and_then(Value::as_str) == Some(value)
                            })
                        })
                    })
                };
                has("c", &commit) && has("branch-name", &branch)
            });
            if let Some(existing) = matching {
                let event_id = existing
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let author_pubkey = existing
                    .get("pubkey")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| self.nostr.configured_pubkey())
                    .unwrap_or_else(|| target.owner_pubkey.clone());
                let nevent =
                    encode_nevent(&event_id, &target.relays, &author_pubkey, KIND_PULL_REQUEST)?;
                git.config_add(&format!("branch.{branch}.nostr-pr"), &nevent)
                    .await?;
                ctx.stage("pr_revision", StageState::Succeeded, None);
                return Ok(json!({
                    "coordinate": target.coordinate,
                    "event_id": event_id,
                    "nevent": nevent,
                    "branch": branch,
                    "commit": commit,
                    "deduplicated": true,
                }));
            }
        }
        let outcome = self
            .nostr
            .publish_pr(PublishGitPullRequestRequest {
                repo_address: target.coordinate.clone(),
                subject: subject.clone(),
                body_markdown: body,
                tip_commit: commit.clone(),
                clone_urls: vec![source_url.clone()],
                branch_name: Some(branch.clone()),
                merge_base: optional_str(request, "merge_base"),
                earliest_unique_commit: target.earliest_unique_commit.clone(),
                visibility: Some(self.settings.visibility_label.clone()),
            })
            .await?;
        ctx.record_publish(&outcome);
        if outcome.accepted == 0 {
            ctx.stage(
                "pr_revision",
                StageState::Failed,
                Some("no relay accepted the pull request".to_string()),
            );
            return Err("no relay accepted the pull request".to_string());
        }
        let author_pubkey = self
            .nostr
            .configured_pubkey()
            .unwrap_or_else(|| target.owner_pubkey.clone());
        let nevent = encode_nevent(
            &outcome.event_id,
            &target.relays,
            &author_pubkey,
            KIND_PULL_REQUEST,
        )?;
        git.config_add(&format!("branch.{branch}.nostr-pr"), &nevent)
            .await?;
        ctx.stage("pr_revision", StageState::Succeeded, None);
        Ok(json!({
            "coordinate": target.coordinate,
            "event_id": outcome.event_id,
            "nevent": nevent,
            "branch": branch,
            "commit": commit,
            "source_clone_url": source_url,
            "accepted_relays": outcome.accepted_relays(),
            "read_back": outcome.read_back,
        }))
    }

    pub(crate) async fn op_pr_update(
        &self,
        ctx: &OpCtx<'_>,
        request: &Value,
    ) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let branch = git.current_branch().await?;
        let force = request
            .get("force")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let associations = git
            .config_get_all(&format!("branch.{branch}.nostr-pr"))
            .await?;
        if associations.is_empty() {
            return Err(format!("branch {branch} has no PR association"));
        }
        let signer = self
            .nostr
            .configured_pubkey()
            .ok_or_else(|| "kask.nostr.npub is not configured".to_string())?;
        let commit = git.rev_parse("HEAD").await?;
        let source_url = self.source_clone_url(&git, &commit).await?;
        ctx.progress(format!(
            "updating {} PR association(s) for {branch}",
            associations.len()
        ));
        ctx.check_cancel()?;
        let mut updated = Vec::new();
        let mut failures = Vec::new();
        for association in associations {
            match self
                .publish_revision_for_association(
                    &git,
                    &association,
                    &signer,
                    &commit,
                    &source_url,
                    force,
                )
                .await
            {
                Ok(value) => updated.push(value),
                Err(error) => failures.push(error),
            }
        }
        if !failures.is_empty() {
            ctx.stage("pr_revision", StageState::Failed, Some(failures.join("; ")));
        } else {
            ctx.stage("pr_revision", StageState::Succeeded, None);
        }
        Ok(json!({
            "branch": branch,
            "updated": updated,
            "failures": failures,
        }))
    }

    pub(crate) async fn op_pr_checkout(
        &self,
        ctx: &OpCtx<'_>,
        request: &Value,
    ) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let pointer = required_str(request, "nevent")?;
        let pr = self.load_pr(&pointer).await?;
        let branch = optional_str(request, "branch")
            .or_else(|| pr.branch_name.clone())
            .unwrap_or_else(|| format!("pr-{}", &pr.revision_event_id[..8]));
        ctx.progress(format!("checking out PR {} as {branch}", pr.root_id));
        ctx.check_cancel()?;
        let mut fetched = false;
        for url in &pr.revision_clone_urls {
            if git.fetch_url_commit(url, &pr.revision_commit).await.is_ok() {
                fetched = true;
                break;
            }
        }
        if !fetched {
            return Err(format!(
                "could not fetch PR tip {} from its clone URLs",
                pr.revision_commit
            ));
        }
        git.checkout_new_branch(&branch, &pr.revision_commit)
            .await?;
        git.config_add(&format!("branch.{branch}.nostr-pr"), &pointer)
            .await?;
        Ok(json!({
            "branch": branch,
            "commit": pr.revision_commit,
            "event_id": pr.root_id,
            "revision_event_id": pr.revision_event_id,
            "status_kind": pr.status_kind,
        }))
    }

    pub(crate) async fn op_send_patch(
        &self,
        ctx: &OpCtx<'_>,
        request: &Value,
    ) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let range = required_str(request, "range")?;
        let target = optional_str(request, "target").unwrap_or_else(|| "upstream".to_string());
        let remotes = git.remotes().await?;
        let target_url = if remotes.iter().any(|remote| remote == &target) {
            git.config_get(&format!("remote.{target}.url"))
                .await?
                .ok_or_else(|| format!("remote `{target}` has no URL"))?
        } else {
            target.clone()
        };
        let resolved = self.nostr.resolve(&target_url).await?;
        let patches = git.format_patches(&range).await?;
        if patches.is_empty() {
            return Err("the requested range produced no patches".to_string());
        }
        ctx.progress(format!(
            "publishing {} patch(es) to {}",
            patches.len(),
            resolved.coordinate
        ));
        ctx.check_cancel()?;
        let existing_patches = match self.nostr.configured_pubkey() {
            Some(author) => self
                .nostr
                .fetch_events(hkask_mcp_nostr_client::server::FetchEventsRequest {
                    authors: Some(vec![author]),
                    address_references: Some(vec![resolved.coordinate.clone()]),
                    kinds: Some(vec![hkask_git_nostr::KIND_PATCH]),
                    limit: Some(100),
                    ..Default::default()
                })
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let mut published = Vec::new();
        let mut failures = Vec::new();
        let mut predecessor: Option<(String, Option<String>)> = None;
        for (index, patch) in patches.iter().enumerate() {
            let expected_pred = predecessor.as_ref().map(|(id, _)| id.as_str());
            let already_published = existing_patches.iter().find(|event| {
                if event.get("content").and_then(Value::as_str) != Some(patch.as_str()) {
                    return false;
                }
                if !event
                    .get("tags_truncated")
                    .and_then(Value::as_bool)
                    .is_none_or(|truncated| !truncated)
                {
                    return false;
                }
                let reply_parent = event
                    .get("tags")
                    .and_then(Value::as_array)
                    .and_then(|tags| {
                        tags.iter().find_map(|tag| {
                            let arr = tag.as_array()?;
                            if arr.first()?.as_str()? == "e"
                                && arr.get(3).and_then(Value::as_str) == Some("reply")
                            {
                                arr.get(1)?.as_str()
                            } else {
                                None
                            }
                        })
                    });
                reply_parent == expected_pred
            });
            if let Some(existing) = already_published {
                let event_id = existing
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                predecessor = Some((event_id.clone(), None));
                published.push(json!({
                    "index": index,
                    "event_id": event_id,
                    "deduplicated": true,
                }));
                continue;
            }
            let commit_id = patch
                .split_whitespace()
                .nth(1)
                .filter(|token| token.len() == 40 || token.len() == 64)
                .map(str::to_string);
            match self
                .nostr
                .publish_patch(PublishGitPatchRequest {
                    repo_address: resolved.coordinate.clone(),
                    patch_body: patch.clone(),
                    commit_id,
                    is_root: index == 0,
                    is_root_revision: false,
                    predecessor_event_id: predecessor.as_ref().map(|(id, _)| id.clone()),
                    predecessor_relay: predecessor.as_ref().and_then(|(_, relay)| relay.clone()),
                    earliest_unique_commit: resolved.earliest_unique_commit.clone(),
                    visibility: Some(self.settings.visibility_label.clone()),
                })
                .await
            {
                Ok(outcome) if outcome.accepted > 0 => {
                    ctx.record_publish(&outcome);
                    let relay_hint = outcome.accepted_relays().first().cloned();
                    predecessor = Some((outcome.event_id.clone(), relay_hint));
                    published.push(json!({
                        "index": index,
                        "event_id": outcome.event_id,
                        "accepted_relays": outcome.accepted_relays(),
                    }));
                }
                Ok(outcome) => {
                    ctx.record_publish(&outcome);
                    failures.push(format!("patch {index}: no relay accepted it"));
                    // Halt the series so later patches do not link to the wrong
                    // predecessor (GI-213).
                    break;
                }
                Err(error) => {
                    failures.push(format!("patch {index}: {error}"));
                    break;
                }
            }
        }
        if failures.is_empty() {
            ctx.stage("patch", StageState::Succeeded, None);
        } else {
            ctx.stage("patch", StageState::Failed, Some(failures.join("; ")));
        }
        Ok(json!({
            "coordinate": resolved.coordinate,
            "published": published,
            "failures": failures,
        }))
    }

    pub(crate) async fn op_am(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let pointer = required_str(request, "nevent")?;
        ctx.progress(format!("resolving patch series {pointer}"));
        ctx.check_cancel()?;
        let patches = self.resolve_patch_series(&pointer).await?;
        let joined = patches.join("\n");
        let output = git.am(&joined).await?;
        output.ensure("git am")?;
        Ok(json!({
            "applied_patches": patches.len(),
            "stdout": output.stdout,
            "stderr": output.stderr,
        }))
    }

    async fn resolve_patch_series(&self, pointer: &str) -> StringResult<Vec<String>> {
        let (mut id, mut hints) = parse_event_pointer(pointer)?;
        let mut patches = Vec::new();
        let mut expected_author: Option<String> = None;
        let mut expected_repo: Option<String> = None;
        for _ in 0..256 {
            let event = self.fetch_event_by_id(&id, &hints).await?;
            let core = core_event(&event)?;
            if core.kind() != hkask_git_nostr::KIND_PATCH {
                return Err(format!("event {id} is not a patch"));
            }
            let author = hex::encode(core.pubkey());
            if let Some(expected) = &expected_author {
                if expected != &author {
                    return Err("patch series changes author".to_string());
                }
            } else {
                expected_author = Some(author);
            }
            let repo_tag = core
                .tags()
                .iter()
                .find(|tag| tag.first().map(String::as_str) == Some("a"))
                .and_then(|tag| tag.get(1))
                .cloned()
                .ok_or_else(|| "patch must identify one target repository".to_string())?;
            if let Some(expected) = &expected_repo {
                if expected != &repo_tag {
                    return Err("patch series changes target repository".to_string());
                }
            } else {
                expected_repo = Some(repo_tag);
            }
            if core.content().is_empty() {
                return Err(format!("patch {id} has no content"));
            }
            patches.push(core.content().to_string());
            let mut predecessor = None;
            let mut is_root = false;
            for tag in core.tags() {
                if tag.first().map(String::as_str) == Some("t")
                    && matches!(
                        tag.get(1).map(String::as_str),
                        Some("root" | "root-revision")
                    )
                {
                    is_root = true;
                }
                if tag.len() >= 4
                    && tag.first().map(String::as_str) == Some("e")
                    && tag.get(3).map(String::as_str) == Some("reply")
                {
                    if predecessor.is_some() {
                        return Err("patch has multiple predecessor links".to_string());
                    }
                    predecessor = Some(tag.clone());
                }
            }
            if is_root {
                break;
            }
            let Some(predecessor) = predecessor else {
                return Err(format!("patch {id} has no reply link to its predecessor"));
            };
            id = predecessor
                .get(1)
                .cloned()
                .ok_or_else(|| "predecessor link has no event id".to_string())?;
            if let Some(hint) = predecessor.get(2).filter(|hint| !hint.is_empty()) {
                hints = vec![hint.clone()];
            }
        }
        patches.reverse();
        Ok(patches)
    }

    async fn load_pr(&self, pointer: &str) -> StringResult<PrInfo> {
        let (root_id, hints) = parse_event_pointer(pointer)?;
        let root = self.fetch_event_by_id(&root_id, &hints).await?;
        let core = core_event(&root)?;
        if core.kind() != KIND_PULL_REQUEST {
            return Err("checkout/update requires the original pull request event".to_string());
        }
        let target = pull_request_target(&core).map_err(|error| error.to_string())?;
        let owner = decode_hex_32(target.coordinate.owner_pubkey_hex())?;
        let mut repository = Repository::new(owner, target.coordinate.repo_id())
            .map_err(|error| error.to_string())?;
        repository.apply(&core).map_err(|error| error.to_string())?;
        let updates = self
            .nostr
            .fetch_events(hkask_mcp_nostr_client::server::FetchEventsRequest {
                address_references: Some(vec![target.coordinate.as_str().to_string()]),
                kinds: Some(vec![hkask_git_nostr::KIND_PULL_REQUEST_UPDATE]),
                limit: Some(100),
                ..Default::default()
            })
            .await?;
        for event in updates {
            let core = core_event(&event)?;
            let is_for_root = core.tags().iter().any(|tag| {
                tag.first().map(String::as_str) == Some("E")
                    && tag.get(1).map(String::as_str) == Some(root_id.as_str())
            });
            if is_for_root {
                repository.apply(&core).map_err(|error| error.to_string())?;
            }
        }
        let statuses = self
            .nostr
            .fetch_events(hkask_mcp_nostr_client::server::FetchEventsRequest {
                references: Some(vec![root_id.clone()]),
                kinds: Some(vec![1630, 1631, 1632, 1633]),
                limit: Some(100),
                ..Default::default()
            })
            .await?;
        for event in statuses {
            let core = core_event(&event)?;
            repository.apply(&core).map_err(|error| error.to_string())?;
        }
        let root_bytes = decode_hex_32(&root_id)?;
        let pr: PullRequest = repository
            .pull_requests()
            .get(&root_bytes)
            .cloned()
            .ok_or_else(|| "pull request could not be reduced".to_string())?;
        let signer = self
            .nostr
            .configured_pubkey()
            .and_then(|hex| decode_hex_32(&hex).ok())
            .unwrap_or([0u8; 32]);
        let can_update = repository.can_update_pr(&root_bytes, &signer);
        let revision = pr.revision.clone();
        Ok(PrInfo {
            root_id,
            coordinate: target.coordinate.as_str().to_string(),
            author_pubkey: hex::encode(pr.author),
            branch_name: pr.branch_name,
            revision_commit: revision
                .as_ref()
                .map(|revision| revision.commit.clone())
                .unwrap_or_default(),
            revision_clone_urls: revision
                .as_ref()
                .map(|revision| revision.clone_urls.clone())
                .unwrap_or_default(),
            revision_event_id: revision
                .as_ref()
                .map(|revision| hex::encode(revision.event_id))
                .unwrap_or_else(|| hex::encode(pr.event_id)),
            status_kind: pr.status.kind,
            can_update,
        })
    }

    async fn fetch_event_by_id(&self, id: &str, relay_hints: &[String]) -> StringResult<Value> {
        let events = self
            .nostr
            .fetch_events(hkask_mcp_nostr_client::server::FetchEventsRequest {
                ids: Some(vec![id.to_string()]),
                limit: Some(1),
                relays: if relay_hints.is_empty() {
                    None
                } else {
                    Some(relay_hints.to_vec())
                },
                ..Default::default()
            })
            .await?;
        events
            .into_iter()
            .find(|event| event.get("id").and_then(Value::as_str) == Some(id))
            .ok_or_else(|| format!("event {id} was not found on the queried relays"))
    }
}

fn parse_event_pointer(raw: &str) -> StringResult<(String, Vec<String>)> {
    let trimmed = raw.trim();
    if trimmed.starts_with("nevent1") {
        let Nip19::Event(event) =
            Nip19::from_bech32(trimmed).map_err(|error| format!("invalid nevent: {error}"))?
        else {
            return Err("expected a nevent".to_string());
        };
        return Ok((
            event.event_id.to_hex(),
            event.relays.iter().map(ToString::to_string).collect(),
        ));
    }
    if trimmed.starts_with("note1") {
        return hkask_nostr_core::decode_note(trimmed)
            .map(|id| (hex::encode(id), Vec::new()))
            .map_err(|error| error.to_string());
    }
    if (trimmed.len() == 64 || trimmed.len() == 40)
        && trimmed.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Ok((trimmed.to_ascii_lowercase(), Vec::new()));
    }
    Err("expected a nevent, note, or hex event id".to_string())
}

fn encode_nevent(
    event_id: &str,
    relays: &[String],
    author: &str,
    kind: u16,
) -> StringResult<String> {
    let id = EventId::from_hex(event_id).map_err(|error| error.to_string())?;
    let mut pointer = Nip19Event::new(id).kind(Kind::from_u16(kind));
    if let Ok(author) = PublicKey::from_hex(author) {
        pointer = pointer.author(author);
    }
    let relay_urls: Vec<RelayUrl> = relays
        .iter()
        .take(4)
        .filter_map(|relay| RelayUrl::parse(relay).ok())
        .collect();
    pointer = pointer.relays(relay_urls);
    pointer.to_bech32().map_err(|error| error.to_string())
}

fn core_event(value: &Value) -> StringResult<hkask_nostr_core::Event> {
    // `nostr_fetch_events` adds a `served_by` provenance field to the NIP-01
    // event. The verified core parser accepts the event itself, not transport
    // metadata, so project the canonical fields before parsing.
    let mut event = serde_json::Map::new();
    for key in ["id", "created_at", "kind", "tags", "content", "sig"] {
        if let Some(value) = value.get(key) {
            event.insert(key.to_string(), value.clone());
        }
    }
    // `WireEvent` names the author field `author`; NIP-01 calls it `pubkey`.
    if let Some(author) = value.get("author").or_else(|| value.get("pubkey")) {
        event.insert("pubkey".to_string(), author.clone());
    }
    let json = serde_json::to_string(&Value::Object(event)).map_err(|error| error.to_string())?;
    hkask_nostr_core::Event::from_json(&json).map_err(|error| error.to_string())
}

fn decode_hex_32(raw: &str) -> StringResult<[u8; 32]> {
    let bytes = hex::decode(raw).map_err(|error| error.to_string())?;
    <[u8; 32]>::try_from(bytes).map_err(|_| "expected 32 bytes".to_string())
}
