//! Compact Git-on-Nostr (NIP-34) remote popover for `PanelRepoFooter`.
//!
//! Keeps upstream `git_panel.rs` divergence surgical: renders a single
//! `flex_shrink_0()` icon trigger (`IconName::Link`, 32px Fitts budget) beside
//! `render_remote_button` so `KSA-1` holds at 300px dock widths.
//!
//! Per operator rulings (2026-11-28):
//! - Never flips global `default_visibility` to Public from a single click;
//!   global defaults live in Settings → Kask → Nostr.
//! - GitHub quickstart: detects an existing GitHub `origin` remote and exposes
//!   its normalized `https://github.com/<owner>/<repo>.git` clone URL for a
//!   NIP-34 `kind: 30617` announcement without needing a local Grasp server.

use std::path::Path;
use std::sync::Arc;

use gpui::{Action, Anchor, AnyElement, App, ClipboardItem, Entity, Point, ReadGlobal, Window, px};
use hkask_git_nostr::{
    NostrRemoteOwner, NostrRemoteRef, normalize_github_clone_url, parse_nostr_remote,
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
    let remote_url = repository.as_ref().and_then(|repo| {
        repo.read(cx)
            .default_remote_url()
            .map(|url| url.to_string())
    });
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
    pub repo_id: String,
    pub head_branch: String,
    pub refs: Vec<(String, String)>,
}

pub type NostrGitPushCallback = Arc<dyn Fn(NostrGitPushEvent, &mut App) + Send + Sync>;

struct NostrGitPushHook(NostrGitPushCallback);

impl gpui::Global for NostrGitPushHook {}

/// Register the editor-side handler that signs and publishes NIP-34 `kind: 30618`
/// repository ref-state updates after a successful Git push.
pub fn set_nostr_git_push_hook(callback: NostrGitPushCallback, cx: &mut App) {
    cx.set_global(NostrGitPushHook(callback));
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

fn parse_show_ref_output(stdout: &str) -> Vec<(String, String)> {
    stdout
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let sha = parts.next()?.trim();
            let ref_name = parts.next()?.trim();
            if ref_name.ends_with("^{}") || sha.is_empty() || ref_name.is_empty() {
                return None;
            }
            Some((ref_name.to_string(), sha.to_string()))
        })
        .collect()
}

pub(crate) fn maybe_announce_state_after_push(
    repository: &Entity<Repository>,
    head_branch: String,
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
    let repo_read = repository.read(cx);
    let work_dir = repo_read.work_directory_abs_path.clone();
    let remote_url = repo_read.default_remote_url().map(|u| u.to_string());
    let Some(repo_id) = derive_repo_id(remote_url.as_deref(), &work_dir) else {
        return;
    };

    cx.spawn(async move |cx| {
        let refs = cx
            .background_executor()
            .spawn(async move {
                let output = std::process::Command::new("git")
                    .args(["show-ref", "--heads", "--tags"])
                    .current_dir(&work_dir)
                    .output()
                    .ok()?;
                if !output.status.success() {
                    return None;
                }
                let stdout = String::from_utf8(output.stdout).ok()?;
                Some(parse_show_ref_output(&stdout))
            })
            .await;
        if let Some(refs) = refs
            && !refs.is_empty()
        {
            cx.update(|cx| {
                hook(
                    NostrGitPushEvent {
                        repo_id,
                        head_branch,
                        refs,
                    },
                    cx,
                );
            });
        }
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

    #[test]
    fn parse_show_ref_output_skips_peeled_tags() {
        let raw = "\
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa refs/heads/main\n\
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb refs/tags/v0.42.0\n\
cccccccccccccccccccccccccccccccccccccccc refs/tags/v0.42.0^{}\n";
        assert_eq!(
            parse_show_ref_output(raw),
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
    }
}
