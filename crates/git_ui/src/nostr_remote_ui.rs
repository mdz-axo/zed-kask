//! Compact Git-on-Nostr (NIP-34) remote popover for `PanelRepoFooter`.
//!
//! Keeps upstream `git_panel.rs` divergence surgical: renders a single
//! `flex_shrink_0()` icon trigger (`IconName::Link`, 32px Fitts budget) beside
//! `render_remote_button` so `KSA-1` holds at 300px dock widths.
//!
//! Per operator rulings (2026-11-28):
//! - Never flips global `default_visibility` to Public from a single click;
//!   global defaults live in Settings → Kask → Nostr.
//! - GitHub quickstart: detects a GitHub URL on the branch's tracked remote and exposes
//!   its normalized `https://github.com/<owner>/<repo>.git` clone URL for a
//!   NIP-34 `kind: 30617` announcement using the configured Git object store.

use std::path::Path;
use std::sync::Arc;

use gpui::{Action, Anchor, AnyElement, App, ClipboardItem, Entity, Point, ReadGlobal, Window, px};
use hkask_git_nostr::{
    NostrRemoteOwner, NostrRemoteRef, RepositoryCoordinate, normalize_github_clone_url,
    parse_nostr_remote,
};
use project::git_store::Repository;
use settings::{NostrGitBackingHostContent, NostrGitVisibilityContent, SettingsStore};
use ui::{ContextMenu, IconButton, IconName, IconSize, PopoverMenu, Tooltip, prelude::*};

pub(crate) fn detect_nostr_remote_label(url: &str) -> Option<String> {
    match parse_nostr_remote(url).ok()? {
        NostrRemoteRef::Address { naddr } => Some(naddr),
        NostrRemoteRef::Named {
            owner, identifier, ..
        } => {
            let owner_str = match owner {
                NostrRemoteOwner::Npub { npub, .. } => npub,
                NostrRemoteOwner::Nip05(nip05) => nip05,
            };
            Some(format!("{owner_str}/{identifier}"))
        }
    }
}

pub(crate) fn format_visibility_summary(
    visibility: NostrGitVisibilityContent,
    backing_host: NostrGitBackingHostContent,
) -> String {
    let vis = match visibility {
        NostrGitVisibilityContent::Private => "Private",
        NostrGitVisibilityContent::Public => "Public",
    };
    let host = match backing_host {
        NostrGitBackingHostContent::Github => "github",
        NostrGitBackingHostContent::Gitlab => "gitlab",
        NostrGitBackingHostContent::Custom => "custom",
    };
    format!("{vis} · {host}")
}

fn current_git_nostr_policy(cx: &App) -> (NostrGitVisibilityContent, NostrGitBackingHostContent) {
    let git = SettingsStore::global(cx)
        .raw_user_settings()
        .and_then(|u| u.content.kask.as_ref())
        .and_then(|k| k.nostr.as_ref())
        .and_then(|n| n.git.as_ref());
    let visibility = git.and_then(|g| g.default_visibility).unwrap_or_default();
    let backing_host = git.and_then(|g| g.default_backing_host).unwrap_or_default();
    (visibility, backing_host)
}

pub(crate) fn render_nostr_remote_menu(
    repository: Option<Entity<Repository>>,
    cx: &App,
) -> AnyElement {
    let (visibility, backing_host) = current_git_nostr_policy(cx);
    let summary = format_visibility_summary(visibility, backing_host);
    let remote_url = repository
        .as_ref()
        .and_then(|repo| repo.read(cx).default_remote_url());
    let nostr_label = remote_url.as_deref().and_then(detect_nostr_remote_label);
    let github_clone_url = if nostr_label.is_none() {
        remote_url.as_deref().and_then(normalize_github_clone_url)
    } else {
        None
    };
    let is_nostr_repo = nostr_label.is_some();

    let tooltip_text = if let Some(label) = &nostr_label {
        format!("Git on Nostr: {label} ({summary})")
    } else {
        format!("Git on Nostr (NIP-34) — {summary}")
    };

    PopoverMenu::new("git-nostr-remote-popover")
        .anchor(Anchor::BottomRight)
        .offset(Point {
            x: px(0.0),
            y: px(-2.0),
        })
        .trigger_with_tooltip(
            IconButton::new("git-nostr-remote-trigger", IconName::Link)
                .icon_size(IconSize::Small)
                .icon_color(if is_nostr_repo {
                    Color::Accent
                } else {
                    Color::Muted
                }),
            Tooltip::text(tooltip_text),
        )
        .menu(move |window, cx| {
            let remote_url = remote_url.clone();
            let nostr_label = nostr_label.clone();
            let summary = summary.clone();
            let github_clone_url = github_clone_url.clone();
            Some(ContextMenu::build(window, cx, move |menu, _, _| {
                let mut menu = menu.header(format!("Git on Nostr ({summary})")).entry(
                    "Connect nostr:// Repository…",
                    None,
                    move |window: &mut Window, cx: &mut App| {
                        window.dispatch_action(git::Clone.boxed_clone(), cx);
                    },
                );

                if let (Some(url), Some(label)) = (remote_url, nostr_label) {
                    menu = menu.entry(
                        format!("Copy nostr:// Address ({label})"),
                        None,
                        move |_, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                        },
                    );
                } else if let Some(clone_url) = github_clone_url {
                    menu = menu.separator().entry(
                        "GitHub Quickstart: Copy NIP-34 Clone URL",
                        None,
                        move |_, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(clone_url.clone()));
                        },
                    );
                }

                menu.separator().entry(
                    "Configure Visibility & Relays in Settings…",
                    None,
                    move |window: &mut Window, cx: &mut App| {
                        window.dispatch_action(zed_actions::OpenSettings.boxed_clone(), cx);
                    },
                )
            }))
        })
        .into_any_element()
}

/// Snapshot emitted after a successful `GitPanel::push` when
/// `kask.nostr.git.announce_state_on_push` is enabled.
#[derive(Debug, Clone)]
pub struct NostrGitPushEvent {
    pub repo_address: RepositoryCoordinate,
    pub remote_name: String,
    pub head_branch: Option<String>,
    pub refs: Vec<(String, String)>,
}

impl NostrGitPushEvent {
    fn from_snapshot(
        snapshot: RemoteStateSnapshot,
        repo_address: RepositoryCoordinate,
        remote_name: String,
    ) -> Self {
        Self {
            repo_address,
            remote_name,
            head_branch: snapshot.head_branch,
            refs: snapshot.refs,
        }
    }
}

pub type NostrGitPushCallback = Arc<dyn Fn(NostrGitPushEvent, &mut App) + Send + Sync>;

struct NostrGitPushHook(NostrGitPushCallback);

impl gpui::Global for NostrGitPushHook {}

/// Register the editor-side handler that signs and publishes NIP-34 `kind: 30618`
/// repository ref-state updates after a successful Git push.
pub fn set_nostr_git_push_hook(callback: NostrGitPushCallback, cx: &mut App) {
    cx.set_global(NostrGitPushHook(callback));
}

fn derive_repository_coordinate(
    remote_url: &str,
    work_dir: &Path,
    configured_npub: &str,
) -> Option<RepositoryCoordinate> {
    let repo_id = derive_repo_id(Some(remote_url), work_dir)?;
    match parse_nostr_remote(remote_url) {
        Ok(NostrRemoteRef::Named {
            owner: NostrRemoteOwner::Npub { pubkey_hex, .. },
            ..
        }) => RepositoryCoordinate::new(&pubkey_hex, &repo_id).ok(),
        Ok(_) => None,
        Err(_) => RepositoryCoordinate::from_npub(configured_npub, &repo_id).ok(),
    }
}

pub(crate) fn derive_repo_id(remote_url: Option<&str>, work_dir: &Path) -> Option<String> {
    if let Some(url) = remote_url {
        if let Ok(NostrRemoteRef::Named { identifier, .. }) = parse_nostr_remote(url) {
            let trimmed = identifier.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        let cleaned = url.trim().trim_end_matches('/');
        let last = cleaned
            .rsplit(['/', ':'])
            .next()
            .unwrap_or("")
            .trim_end_matches(".git")
            .trim();
        if !last.is_empty() {
            return Some(last.to_string());
        }
    }
    work_dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[derive(Debug)]
struct RemoteStateSnapshot {
    refs: Vec<(String, String)>,
    head_branch: Option<String>,
}

fn parse_ls_remote_output(stdout: &str) -> RemoteStateSnapshot {
    let mut refs = Vec::new();
    let mut head_branch = None;
    for line in stdout.lines() {
        if let Some(symref) = line.strip_prefix("ref: ") {
            let mut parts = symref.split_whitespace();
            if let (Some(ref_name), Some("HEAD")) = (parts.next(), parts.next()) {
                head_branch = Some(ref_name.to_string());
            }
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(sha) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(ref_name) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if ref_name == "HEAD"
            || ref_name.ends_with("^{}")
            || !(ref_name.starts_with("refs/heads/") || ref_name.starts_with("refs/tags/"))
        {
            continue;
        }
        refs.push((ref_name.to_string(), sha.to_string()));
    }
    RemoteStateSnapshot { refs, head_branch }
}

async fn collect_remote_state(
    work_dir: &Path,
    remote_name: &str,
) -> anyhow::Result<RemoteStateSnapshot> {
    let output = util::command::new_command("git")
        .args([
            "ls-remote",
            "--symref",
            remote_name,
            "HEAD",
            "refs/heads/*",
            "refs/tags/*",
        ])
        .current_dir(work_dir)
        .output()
        .await
        .map_err(|error| {
            anyhow::anyhow!(
                "remote snapshot for `{remote_name}` could not run git ls-remote: {error}"
            )
        })?;
    if !output.status.success() {
        anyhow::bail!(
            "remote snapshot for `{remote_name}` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let stdout = String::from_utf8(output.stdout).map_err(|error| {
        anyhow::anyhow!("remote snapshot for `{remote_name}` was not UTF-8: {error}")
    })?;
    Ok(parse_ls_remote_output(&stdout))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatePublisher {
    ExternalHelper,
    Editor,
}

fn state_publisher_for_remote(remote_url: &str) -> StatePublisher {
    if parse_nostr_remote(remote_url).is_ok() {
        StatePublisher::ExternalHelper
    } else {
        StatePublisher::Editor
    }
}

async fn fetch_remote_url(work_dir: &Path, remote_name: &str) -> anyhow::Result<String> {
    let output = util::command::new_command("git")
        .args(["remote", "get-url", remote_name])
        .current_dir(work_dir)
        .output()
        .await
        .map_err(|error| {
            anyhow::anyhow!("failed to read URL for remote `{remote_name}`: {error}")
        })?;
    if !output.status.success() {
        anyhow::bail!(
            "git remote get-url for `{remote_name}` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let url = String::from_utf8(output.stdout).map_err(|error| {
        anyhow::anyhow!("remote URL for `{remote_name}` was not UTF-8: {error}")
    })?;
    let url = url.trim().to_string();
    if url.is_empty() {
        anyhow::bail!("remote `{remote_name}` has an empty fetch URL");
    }
    Ok(url)
}

pub(crate) fn maybe_announce_state_after_push(
    repository: &Entity<Repository>,
    remote_name: String,
    cx: &mut App,
) {
    let announce_enabled = SettingsStore::global(cx)
        .raw_user_settings()
        .and_then(|u| u.content.kask.as_ref())
        .and_then(|k| k.nostr.as_ref())
        .and_then(|n| n.git.as_ref())
        .and_then(|g| g.announce_state_on_push)
        .unwrap_or(false);
    if !announce_enabled {
        return;
    }
    let Some(hook) = cx.try_global::<NostrGitPushHook>().map(|h| h.0.clone()) else {
        return;
    };
    let work_dir = repository.read(cx).work_directory_abs_path.clone();
    let configured_npub = SettingsStore::global(cx)
        .raw_user_settings()
        .and_then(|u| u.content.kask.as_ref())
        .and_then(|k| k.nostr.as_ref())
        .and_then(|n| n.npub.clone())
        .unwrap_or_default();

    cx.spawn(async move |cx| {
        let remote_url = match fetch_remote_url(&work_dir, &remote_name).await {
            Ok(url) => url,
            Err(error) => {
                log::warn!("NIP-34 remote URL lookup for {remote_name} failed: {error}");
                return;
            }
        };
        let repo_address = derive_repository_coordinate(&remote_url, &work_dir, &configured_npub);
        if matches!(
            state_publisher_for_remote(&remote_url),
            StatePublisher::ExternalHelper
        ) {
            if let Some(repo_address) = repo_address {
                log::info!(
                    "NIP-34 kind:30618 publication for {repo_address} remains with git-remote-nostr; editor hook suppressed for {remote_name}"
                );
            } else {
                log::info!(
                    "NIP-34 kind:30618 publication remains with git-remote-nostr; editor hook suppressed for {remote_name}; owner coordinate is not locally verified"
                );
            }
            return;
        }
        let Some(repo_address) = repo_address else {
            log::warn!("NIP-34 repository coordinate could not be derived for {remote_name}");
            return;
        };
        let snapshot = match collect_remote_state(&work_dir, &remote_name).await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                log::warn!("NIP-34 remote snapshot for {remote_name} failed: {error}");
                return;
            }
        };
        cx.update(|cx| {
            hook(
                NostrGitPushEvent::from_snapshot(snapshot, repo_address, remote_name),
                cx,
            );
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_nostr_remote_labels_and_ignores_https_remotes() {
        assert_eq!(
            detect_nostr_remote_label("nostr://purplekarrot.net/git-nostr"),
            Some("purplekarrot.net/git-nostr".to_string())
        );
        assert_eq!(
            detect_nostr_remote_label("nostr://alice@example.com/relay.ngit.dev/my%20repo"),
            Some("alice@example.com/my repo".to_string())
        );
        assert_eq!(
            detect_nostr_remote_label("https://github.com/zed-industries/zed.git"),
            None
        );
    }

    #[test]
    fn formats_visibility_and_backing_host_summary() {
        assert_eq!(
            format_visibility_summary(
                NostrGitVisibilityContent::Private,
                NostrGitBackingHostContent::Github,
            ),
            "Private · github"
        );
        assert_eq!(
            format_visibility_summary(
                NostrGitVisibilityContent::Public,
                NostrGitBackingHostContent::Custom,
            ),
            "Public · custom"
        );
    }

    #[test]
    fn derive_repo_id_handles_nostr_https_ssh_and_fallback() {
        assert_eq!(
            derive_repo_id(
                Some("nostr://purplekarrot.net/zed-kask"),
                Path::new("/tmp/x")
            ),
            Some("zed-kask".to_string())
        );
        assert_eq!(
            derive_repo_id(
                Some("https://github.com/mdz-axo/zed-kask.git"),
                Path::new("/tmp/x")
            ),
            Some("zed-kask".to_string())
        );
        assert_eq!(
            derive_repo_id(
                Some("git@github.com:mdz-axo/zed-kask.git"),
                Path::new("/tmp/x")
            ),
            Some("zed-kask".to_string())
        );
        assert_eq!(
            derive_repo_id(None, Path::new("/home/user/Clones/zed-kask")),
            Some("zed-kask".to_string())
        );
    }

    fn git(cwd: &Path, args: &[&str]) {
        let output = futures_lite::future::block_on(
            util::command::new_command("git")
                .current_dir(cwd)
                .args(args)
                .output(),
        )
        .expect("git command runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn git_stdout(cwd: &Path, args: &[&str]) -> String {
        let output = futures_lite::future::block_on(
            util::command::new_command("git")
                .current_dir(cwd)
                .args(args)
                .output(),
        )
        .expect("git command runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("git stdout is UTF-8")
            .trim()
            .to_string()
    }

    #[test]
    fn nip05_helper_coordinate_is_not_fabricated_from_configured_key() {
        assert_eq!(
            derive_repository_coordinate(
                "nostr://purplekarrot.net/git-nostr",
                Path::new("/tmp/x"),
                "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6",
            ),
            None
        );
    }

    #[test]
    fn push_event_carries_full_coordinate_and_remote_identity() {
        let coordinate = RepositoryCoordinate::new(&"a".repeat(64), "zed-kask")
            .expect("valid repository coordinate");
        let event = NostrGitPushEvent::from_snapshot(
            RemoteStateSnapshot {
                refs: Vec::new(),
                head_branch: None,
            },
            coordinate.clone(),
            "origin".to_string(),
        );
        assert_eq!(event.repo_address, coordinate);
        assert_eq!(event.remote_name, "origin");
    }

    #[test]
    fn push_event_preserves_detached_remote_head() {
        let event = NostrGitPushEvent::from_snapshot(
            RemoteStateSnapshot {
                refs: Vec::new(),
                head_branch: None,
            },
            RepositoryCoordinate::new(&"a".repeat(64), "zed-kask")
                .expect("valid repository coordinate"),
            "origin".to_string(),
        );
        assert_eq!(event.head_branch, None);
    }

    #[test]
    fn remote_snapshot_failure_names_remote_and_stage() {
        let temp = tempfile::tempdir().expect("temporary repository directory");
        let local = temp.path().join("local");
        git(
            temp.path(),
            &["init", "-b", "main", local.to_str().expect("local path")],
        );
        let error = futures_lite::future::block_on(collect_remote_state(&local, "missing"))
            .expect_err("missing remote must fail");
        let message = error.to_string();
        assert!(message.contains("remote snapshot"), "{message}");
        assert!(message.contains("missing"), "{message}");
    }

    #[test]
    fn nostr_remote_helper_owns_state_publication() {
        assert!(matches!(
            state_publisher_for_remote("nostr://purplekarrot.net/git-nostr"),
            StatePublisher::ExternalHelper
        ));
        assert!(matches!(
            state_publisher_for_remote("https://github.com/mdz-axo/zed-kask.git"),
            StatePublisher::Editor
        ));
    }

    #[test]
    fn remote_snapshot_uses_remote_tip_and_symref_head() {
        let temp = tempfile::tempdir().expect("temporary repository directory");
        let remote = temp.path().join("remote.git");
        let local = temp.path().join("local");
        git(
            temp.path(),
            &["init", "--bare", remote.to_str().expect("remote path")],
        );
        git(
            temp.path(),
            &["init", "-b", "main", local.to_str().expect("local path")],
        );
        git(&local, &["config", "user.name", "P0 Test"]);
        git(&local, &["config", "user.email", "p0@example.invalid"]);
        std::fs::write(local.join("README.md"), "remote tip\n").expect("write initial file");
        git(&local, &["add", "README.md"]);
        git(&local, &["commit", "-m", "initial"]);
        let remote_main = git_stdout(&local, &["rev-parse", "HEAD"]);
        git(
            &local,
            &[
                "remote",
                "add",
                "origin",
                remote.to_str().expect("remote path"),
            ],
        );
        git(&local, &["push", "-u", "origin", "main"]);

        std::fs::write(local.join("README.md"), "local tip\n").expect("write divergent file");
        git(&local, &["add", "README.md"]);
        git(&local, &["commit", "-m", "divergent local tip"]);
        let local_tip = git_stdout(&local, &["rev-parse", "HEAD"]);
        git(&local, &["branch", "local-only"]);
        git(&local, &["push", "origin", "main:refs/heads/other"]);
        git(&remote, &["symbolic-ref", "HEAD", "refs/heads/other"]);

        let snapshot = futures_lite::future::block_on(collect_remote_state(&local, "origin"))
            .expect("remote snapshot succeeds");
        let refs: std::collections::BTreeMap<_, _> = snapshot.refs.into_iter().collect();
        assert_eq!(refs.get("refs/heads/main"), Some(&remote_main));
        assert_eq!(refs.get("refs/heads/other"), Some(&local_tip));
        assert!(!refs.contains_key("refs/heads/local-only"));
        assert_eq!(snapshot.head_branch.as_deref(), Some("refs/heads/other"));
    }

    #[test]
    fn parse_ls_remote_output_skips_peeled_tags() {
        let raw = "\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa refs/heads/main\n\
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb refs/tags/v0.42.0\n\
cccccccccccccccccccccccccccccccccccccccc refs/tags/v0.42.0^{}\n";
        let snapshot = parse_ls_remote_output(raw);
        assert_eq!(
            snapshot.refs,
            vec![
                (
                    "refs/heads/main".to_string(),
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
                ),
                (
                    "refs/tags/v0.42.0".to_string(),
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
                ),
            ]
        );
        assert_eq!(snapshot.head_branch, None);
    }
}
