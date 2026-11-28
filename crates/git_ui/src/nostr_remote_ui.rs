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

use std::sync::Arc;

use gpui::{Action, Anchor, AnyElement, App, ClipboardItem, Entity, Point, ReadGlobal, Window, px};
use hkask_git_nostr::{NostrRemoteOwner, NostrRemoteRef, parse_nostr_remote};
use project::Fs;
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
        NostrGitBackingHostContent::RemoteGrasp => "remote_grasp",
        NostrGitBackingHostContent::Custom => "custom",
    };
    format!("{vis} · {host}")
}

/// Normalize a GitHub HTTPS or SSH remote URL into a credential-free
/// `https://github.com/<owner>/<repo>.git` clone URL suitable for a NIP-34
/// `kind: 30617` announcement.
pub(crate) fn normalize_github_quickstart_clone_url(remote_url: &str) -> Option<String> {
    let trimmed = remote_url.trim();
    let path = if let Some(rest) = trimmed.strip_prefix("git@github.com:") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("ssh://git@github.com/") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("https://github.com/") {
        rest
    } else {
        return None;
    };

    if path.contains('@') || path.contains('?') || path.contains('#') {
        return None;
    }
    let clean = path.trim_matches('/').trim_end_matches(".git");
    let mut parts = clean.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(format!("https://github.com/{owner}/{repo}.git"))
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
    _fs: Arc<dyn Fs>,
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
        remote_url
            .as_deref()
            .and_then(normalize_github_quickstart_clone_url)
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
                NostrGitBackingHostContent::RemoteGrasp,
            ),
            "Public · remote_grasp"
        );
    }

    #[test]
    fn normalizes_github_remotes_for_nip34_quickstart() {
        assert_eq!(
            normalize_github_quickstart_clone_url("git@github.com:zed-industries/zed.git"),
            Some("https://github.com/zed-industries/zed.git".to_string())
        );
        assert_eq!(
            normalize_github_quickstart_clone_url("ssh://git@github.com/owner/repo"),
            Some("https://github.com/owner/repo.git".to_string())
        );
        assert_eq!(
            normalize_github_quickstart_clone_url("https://github.com/owner/repo"),
            Some("https://github.com/owner/repo.git".to_string())
        );
        assert_eq!(
            normalize_github_quickstart_clone_url("https://user:pass@github.com/owner/repo.git"),
            None
        );
        assert_eq!(
            normalize_github_quickstart_clone_url("nostr://purplekarrot.net/git-nostr"),
            None
        );
    }
}
