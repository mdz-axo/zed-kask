//! Independent object-store backup and verified recovery.

use crate::StringResult;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::engine::{Engine, OpCtx, optional_str, required_str};
use crate::git::{Git, NETWORK_TIMEOUT};
use crate::hosting::copy_dir_recursive;
use crate::store::StageState;

impl Engine {
    pub async fn backup_status(&self, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let backup_dir = PathBuf::from(required_str(request, "backup_dir")?);
        let remote = optional_str(request, "remote").unwrap_or_else(|| "origin".to_string());
        let mirror = backup_dir.join("repo.git");
        if !mirror.is_dir() {
            return Ok(json!({
                "fresh": false,
                "reason": "independent object store is missing",
                "backup_dir": backup_dir,
            }));
        }
        let raw_remote = git.config_get(&format!("remote.{remote}.url")).await?;
        let source = match &raw_remote {
            Some(url) if url.starts_with("nostr://") => {
                let resolved = self.nostr.resolve(url).await?;
                resolved
                    .clone_urls
                    .first()
                    .cloned()
                    .ok_or_else(|| "repository announcement has no clone URL".to_string())?
            }
            Some(url) => url.clone(),
            None => git.repo().display().to_string(),
        };
        let source_snapshot = git.ls_remote(&source).await?;
        let source_refs: BTreeMap<_, _> = source_snapshot
            .refs
            .iter()
            .filter(|(name, _)| name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
            .cloned()
            .collect();
        let mirror_git = Git::new(&mirror);
        let mirror_refs: BTreeMap<_, _> = mirror_git
            .show_ref()
            .await?
            .into_iter()
            .filter(|(name, _)| name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
            .collect();
        let missing: Vec<_> = source_refs
            .iter()
            .filter(|(name, sha)| mirror_refs.get(*name) != Some(*sha))
            .map(|(name, sha)| json!({"ref": name, "expected": sha}))
            .collect();
        let extra: Vec<_> = mirror_refs
            .keys()
            .filter(|name| !source_refs.contains_key(*name))
            .collect();
        let mirror_head = mirror_git.head_branch().await?;
        let head_match = source_snapshot.head_branch == mirror_head;
        Ok(json!({
            "fresh": missing.is_empty() && extra.is_empty() && head_match,
            "source": source,
            "backup_dir": backup_dir,
            "head_match": head_match,
            "missing_or_stale": missing,
            "extra": extra,
            "verified_at": hkask_types::time::now_rfc3339(),
        }))
    }

    pub(crate) async fn op_backup(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let git = self.git(required_str(request, "repo_path")?)?;
        let remote = optional_str(request, "remote").unwrap_or_else(|| "origin".to_string());
        let backup_dir = match optional_str(request, "backup_dir") {
            Some(path) => PathBuf::from(path),
            None => default_backup_dir(git.repo()),
        };
        if !backup_dir.is_absolute() {
            return Err("backup_dir must be absolute".to_string());
        }
        let mirror = backup_dir.join("repo.git");
        if mirror.exists() {
            return Err(format!(
                "backup destination already exists: {}",
                mirror.display()
            ));
        }
        std::fs::create_dir_all(&backup_dir)
            .map_err(|error| format!("create {}: {error}", backup_dir.display()))?;

        let raw_remote = git.config_get(&format!("remote.{remote}.url")).await?;
        let mut coordinate = None;
        let mut resolved_repo = None;
        let source_candidates: Vec<String> = match &raw_remote {
            Some(url) if url.starts_with("nostr://") => {
                let resolved = self.nostr.resolve(url).await?;
                coordinate = Some(resolved.coordinate.clone());
                if resolved.clone_urls.is_empty() {
                    return Err("repository announcement has no clone URL".to_string());
                }
                let urls = resolved.clone_urls.clone();
                resolved_repo = Some(resolved);
                urls
            }
            Some(url) => vec![url.clone()],
            None => vec![git.repo().display().to_string()],
        };
        if coordinate.is_none() {
            if let Some(repository) = optional_str(request, "repository") {
                let resolved = self.nostr.resolve(&repository).await.ok();
                coordinate = resolved
                    .as_ref()
                    .map(|resolved| resolved.coordinate.clone());
                resolved_repo = resolved;
            }
        }

        let staging_mirror = backup_dir.join(".repo.git.staging");
        let mut winning_source = None;
        let mut mirror_failures = Vec::new();
        for candidate in &source_candidates {
            ctx.progress(format!("mirroring object store {candidate}"));
            ctx.check_cancel()?;
            if staging_mirror.exists() {
                let _ = std::fs::remove_dir_all(&staging_mirror);
            }
            match Git::mirror_clone(candidate, &staging_mirror).await {
                Ok(()) => {
                    winning_source = Some(candidate.clone());
                    break;
                }
                Err(error) => {
                    if staging_mirror.exists() {
                        let _ = std::fs::remove_dir_all(&staging_mirror);
                    }
                    mirror_failures.push(format!("{candidate}: {error}"));
                }
            }
        }
        let source = winning_source.ok_or_else(|| {
            format!(
                "mirror clone failed across all {} candidate URL(s): {}",
                source_candidates.len(),
                mirror_failures.join("; ")
            )
        })?;
        let stage_detail = (!mirror_failures.is_empty()).then(|| {
            format!(
                "succeeded on {source} after {} failover attempt(s): {}",
                mirror_failures.len(),
                mirror_failures.join("; ")
            )
        });
        ctx.stage("object_mirror", StageState::Succeeded, stage_detail);

        let finalize_result = async {
            let lfs_used = git.uses_lfs().await;
            let lfs_available = git.lfs_available().await;
            let mut lfs_objects = 0;
            let mut unsupported = Vec::new();
            if lfs_used {
                if lfs_available {
                    git.lfs_fetch_all().await?;
                    let source_lfs = git.lfs_objects_dir();
                    if source_lfs.is_dir() {
                        lfs_objects =
                            copy_dir_recursive(&source_lfs, &backup_dir.join("lfs/objects"))?;
                    }
                } else {
                    unsupported.push(
                        "Git-LFS content is referenced but git-lfs is not installed; LFS objects were not mirrored"
                            .to_string(),
                    );
                }
            }
            let submodules = git.submodule_entries().await?;
            if !submodules.is_empty() {
                unsupported.push(format!(
                    "{} submodule(s) recorded but their object stores are independent and were not mirrored",
                    submodules.len()
                ));
            }
            std::fs::rename(&staging_mirror, &mirror)
                .map_err(|error| format!("finalize backup mirror: {error}"))?;
            Ok::<_, String>((lfs_used, lfs_available, lfs_objects, unsupported, submodules))
        }
        .await;
        let (lfs_used, lfs_available, lfs_objects, unsupported, submodules) = match finalize_result
        {
            Ok(res) => res,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&staging_mirror);
                return Err(error);
            }
        };

        let associations = git
            .config_regexp("^branch\\..*\\.nostr-pr$")
            .await
            .unwrap_or_default();
        let local_metadata = json!({
            "associations": associations
                .iter()
                .map(|(key, value)| json!({"key": key, "value": value}))
                .collect::<Vec<_>>(),
            "source_remote": raw_remote,
        });
        write_json(&backup_dir.join("local-metadata.json"), &local_metadata)?;

        let mut nostr_metadata = json!({"coordinate": coordinate.clone(), "events": []});
        if let (Some(coordinate), Some(resolved)) = (&coordinate, &resolved_repo) {
            let resolved = resolved.clone();
            let mut events = Vec::new();
            let state_events = self
                .nostr
                .fetch_events(hkask_mcp_nostr_client::server::FetchEventsRequest {
                    authors: Some(vec![resolved.owner_pubkey.clone()]),
                    kinds: Some(vec![hkask_git_nostr::KIND_REPO_STATE]),
                    limit: Some(20),
                    ..Default::default()
                })
                .await?;
            for event in state_events {
                let matches_repo =
                    event
                        .get("tags")
                        .and_then(Value::as_array)
                        .is_some_and(|tags| {
                            tags.iter().any(|tag| {
                                tag.as_array().is_some_and(|tag| {
                                    tag.first().and_then(Value::as_str) == Some("d")
                                        && tag.get(1).and_then(Value::as_str)
                                            == Some(resolved.identifier.as_str())
                                })
                            })
                        });
                if matches_repo {
                    events.push(event);
                }
            }
            let contributions = self
                .nostr
                .fetch_events(hkask_mcp_nostr_client::server::FetchEventsRequest {
                    address_references: Some(vec![coordinate.clone()]),
                    kinds: Some(vec![
                        hkask_git_nostr::KIND_PATCH,
                        hkask_git_nostr::KIND_PULL_REQUEST,
                        hkask_git_nostr::KIND_PULL_REQUEST_UPDATE,
                        hkask_git_nostr::KIND_ISSUE,
                        hkask_git_nostr::KIND_STATUS_OPEN,
                        hkask_git_nostr::KIND_STATUS_APPLIED,
                        hkask_git_nostr::KIND_STATUS_CLOSED,
                        hkask_git_nostr::KIND_STATUS_DRAFT,
                    ]),
                    limit: Some(100),
                    ..Default::default()
                })
                .await?;
            events.extend(contributions);
            nostr_metadata = json!({
                "coordinate": coordinate,
                "announcement": {
                    "event_id": resolved.event_id,
                    "identifier": resolved.identifier,
                    "clone_urls": resolved.clone_urls,
                    "relays": resolved.relays,
                    "earliest_unique_commit": resolved.earliest_unique_commit,
                    "upstream": resolved.upstream,
                },
                "events": events,
                "fetched_at": hkask_types::time::now_rfc3339(),
            });
        }
        write_json(&backup_dir.join("nostr-metadata.json"), &nostr_metadata)?;

        let mirror_git = Git::new(&mirror);
        let fsck = mirror_git.fsck_full().await?;
        let mirror_refs = mirror_git.show_ref().await?;
        let mirror_head = mirror_git.head_branch().await?;
        let source_snapshot = git.ls_remote(&source).await?;
        let source_refs: BTreeMap<_, _> = source_snapshot
            .refs
            .iter()
            .filter(|(name, _)| name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
            .cloned()
            .collect();
        let mirrored_refs: BTreeMap<_, _> = mirror_refs
            .iter()
            .filter(|(name, _)| name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
            .map(|(name, sha)| (name.clone(), sha.clone()))
            .collect();
        let refs_match = source_refs == mirrored_refs;
        let head_match = source_snapshot.head_branch == mirror_head;
        if !refs_match || !head_match {
            ctx.stage(
                "verification",
                StageState::Failed,
                Some(format!("refs_match={refs_match} head_match={head_match}")),
            );
            return Err(format!(
                "mirror verification failed: refs_match={refs_match} head_match={head_match}"
            ));
        }
        ctx.stage("verification", StageState::Succeeded, None);
        Ok(json!({
            "backup_dir": backup_dir,
            "mirror": mirror,
            "source": source,
            "repository": coordinate,
            "refs": mirrored_refs.len(),
            "head": mirror_head,
            "fsck": fsck.trim(),
            "refs_match": refs_match,
            "head_match": head_match,
            "lfs": {
                "used": lfs_used,
                "available": lfs_available,
                "objects_copied": lfs_objects,
            },
            "submodules": submodules
                .iter()
                .map(|(path, url)| json!({"path": path, "url": url, "mirrored": false}))
                .collect::<Vec<_>>(),
            "nostr_metadata": {
                "path": backup_dir.join("nostr-metadata.json"),
                "events": nostr_metadata
                    .get("events")
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .unwrap_or(0),
            },
            "local_metadata": backup_dir.join("local-metadata.json"),
            "unsupported": unsupported,
        }))
    }

    pub(crate) async fn op_restore(&self, ctx: &OpCtx<'_>, request: &Value) -> StringResult<Value> {
        let backup_dir = PathBuf::from(required_str(request, "backup_dir")?);
        let target = PathBuf::from(required_str(request, "target_dir")?);
        if !backup_dir.is_absolute() || !target.is_absolute() {
            return Err("backup_dir and target_dir must be absolute".to_string());
        }
        let mirror = backup_dir.join("repo.git");
        if !mirror.is_dir() {
            return Err(format!(
                "independent object store is missing: {}",
                mirror.display()
            ));
        }
        if target.exists() {
            return Err(format!(
                "restore target already exists: {}",
                target.display()
            ));
        }
        ctx.progress(format!(
            "restoring from independent object store {}",
            mirror.display()
        ));
        ctx.check_cancel()?;
        // Skip LFS smudge during initial clone so restore copies `lfs/objects`
        // from the backup first, then checks them out locally.
        let output = Git::clone_repository_skip_lfs_smudge(
            mirror
                .to_str()
                .ok_or_else(|| "backup path is not UTF-8".to_string())?,
            &target,
            NETWORK_TIMEOUT,
        )
        .await?;
        output.ensure("restore clone")?;
        let restored = Git::new(&target);
        let mirror_git = Git::new(&mirror);
        let mirror_refs = mirror_git.show_ref().await?;
        let mirror_head = mirror_git.head_branch().await?;

        // `git clone` creates only the HEAD branch locally and puts the rest
        // in remote-tracking refs. Restore every advertised branch, tag, and
        // notes ref so the recovered repository is a complete usable copy.
        let mut fetch_refspecs = vec!["+refs/heads/*:refs/remotes/origin/*".to_string()];
        if mirror_refs
            .keys()
            .any(|name| name.starts_with("refs/tags/"))
        {
            fetch_refspecs.push("+refs/tags/*:refs/tags/*".to_string());
        }
        if mirror_refs
            .keys()
            .any(|name| name.starts_with("refs/notes/"))
        {
            fetch_refspecs.push("+refs/notes/*:refs/notes/*".to_string());
        }
        let mut fetch_args = vec!["fetch", "origin"];
        fetch_args.extend(fetch_refspecs.iter().map(String::as_str));
        restored.ok(&fetch_args, NETWORK_TIMEOUT).await?;
        let current_head = restored.head_branch().await?;
        for (name, sha) in &mirror_refs {
            let Some(branch) = name.strip_prefix("refs/heads/") else {
                continue;
            };
            if Some(name.clone()) == current_head {
                restored
                    .ok(&["reset", "--hard", sha], crate::git::DEFAULT_TIMEOUT)
                    .await?;
            } else {
                restored
                    .ok(&["branch", "-f", branch, sha], crate::git::DEFAULT_TIMEOUT)
                    .await?;
            }
        }

        let fsck = restored.fsck_full().await?;
        let restored_refs = restored.show_ref().await?;
        let restored_head = restored.head_branch().await?;
        let tracked = tracked_refs(&restored_refs);
        let mirror_tracked = tracked_refs(&mirror_refs);
        let refs_match = tracked == mirror_tracked;
        let head_match = restored_head == mirror_head;
        if !refs_match || !head_match {
            ctx.stage(
                "verification",
                StageState::Failed,
                Some(format!("refs_match={refs_match} head_match={head_match}")),
            );
            return Err(format!(
                "restore verification failed: refs_match={refs_match} head_match={head_match}"
            ));
        }

        let mut lfs_restored = 0;
        let mut lfs_status = "not_present";
        if backup_dir.join("lfs/objects").is_dir() {
            lfs_restored = copy_dir_recursive(
                &backup_dir.join("lfs/objects"),
                &target.join(".git/lfs/objects"),
            )?;
            if restored.lfs_available().await {
                restored.lfs_checkout().await?;
                lfs_status = "restored";
            } else {
                lfs_status = "objects_restored_git_lfs_unavailable";
            }
        }

        let mut restored_associations = Vec::new();
        let local_metadata_path = backup_dir.join("local-metadata.json");
        if local_metadata_path.is_file() {
            let metadata: Value = read_json(&local_metadata_path)?;
            if let Some(associations) = metadata.get("associations").and_then(Value::as_array) {
                for association in associations {
                    let Some(key) = association.get("key").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(value) = association.get("value").and_then(Value::as_str) else {
                        continue;
                    };
                    let branch = key
                        .strip_prefix("branch.")
                        .and_then(|rest| rest.strip_suffix(".nostr-pr"));
                    let Some(branch) = branch else {
                        continue;
                    };
                    if restored_refs.contains_key(&format!("refs/heads/{branch}")) {
                        restored.config_add(key, value).await?;
                        restored_associations.push(json!({"branch": branch, "pointer": value}));
                    }
                }
            }
        }
        let nostr_metadata_path = backup_dir.join("nostr-metadata.json");
        let nostr_metadata = if nostr_metadata_path.is_file() {
            let metadata: Value = read_json(&nostr_metadata_path)?;
            json!({
                "coordinate": metadata.get("coordinate").cloned().unwrap_or(Value::Null),
                "events": metadata
                    .get("events")
                    .and_then(Value::as_array)
                    .map(Vec::len)
                    .unwrap_or(0),
                "retained": true,
            })
        } else {
            json!({"retained": false})
        };
        ctx.stage("verification", StageState::Succeeded, None);
        Ok(json!({
            "restored_to": target,
            "source": "independent object store",
            "github_used": false,
            "refs": tracked.len(),
            "head": restored_head,
            "refs_match": refs_match,
            "head_match": head_match,
            "fsck": fsck.trim(),
            "lfs": {"status": lfs_status, "objects_restored": lfs_restored},
            "pr_associations_restored": restored_associations,
            "nostr_metadata": nostr_metadata,
            "unsupported": [
                "submodule object stores are independent and are not restored by this operation"
            ],
        }))
    }
}

fn tracked_refs(refs: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    refs.iter()
        .filter(|(name, _)| {
            name.starts_with("refs/heads/")
                || name.starts_with("refs/tags/")
                || name.starts_with("refs/notes/")
        })
        .map(|(name, sha)| (name.clone(), sha.clone()))
        .collect()
}

fn default_backup_dir(repo: &Path) -> PathBuf {
    let name = repo
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("repository");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    hkask_types::agent_paths::resolve_artifacts_dir()
        .join(hkask_types::agent_paths::mcp_artifacts_subdir(
            "git-nostr",
            "backups",
        ))
        .join(format!("{name}-{stamp}"))
}

fn write_json(path: &Path, value: &Value) -> StringResult<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    std::fs::write(path, bytes).map_err(|error| format!("write {}: {error}", path.display()))
}

fn read_json(path: &Path) -> StringResult<Value> {
    let bytes = std::fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("parse {}: {error}", path.display()))
}
