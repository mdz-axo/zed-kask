//! Compact Git-on-Nostr (NIP-34) remote popover for `PanelRepoFooter`.
//!
//! Keeps upstream `git_panel.rs` divergence surgical: renders a single
//! `flex_shrink_0()` icon trigger (`IconName::Link`, 32px Fitts budget) beside
//! `render_remote_button` so `KSA-1` holds at 300px dock widths.
//!
//! Per operator rulings (2026-11-28, Plan v0.2.0):
//! - Never flips global `default_visibility` to Public from a single click;
//!   global defaults live in Settings → Kask → Nostr.
//! - Discovers the local Grasp sidecar from `mcp/nostr-grasp/listener.json`
//!   so users can copy or connect their local sovereign mirror directly.

use std::sync::Arc;

use gpui::{Action, Anchor, AnyElement, App, ClipboardItem, Entity, Point, ReadGlobal, Window, px};
use hkask_git_nostr::{NostrRemoteOwner, NostrRemoteRef, parse_nostr_remote};
use hkask_ipc_wire::nostr_wire::{LocalGraspAnnouncement, local_grasp_announcement_path};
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
        NostrGitBackingHostContent::LocalGrasp => "local_grasp",
        NostrGitBackingHostContent::RemoteGrasp => "remote_grasp",
        NostrGitBackingHostContent::Github => "github",
        NostrGitBackingHostContent::Gitlab => "gitlab",
        NostrGitBackingHostContent::Custom => "custom",
    };
    format!("{vis} · {host}")
}

/// Read the active local Grasp sidecar address from `{data_dir}/mcp/nostr-grasp/listener.json`.
pub(crate) fn discover_local_grasp_url() -> Option<String> {
    let path = hkask_types::agent_paths::resolve_under_data_dir(&local_grasp_announcement_path());
    let text = std::fs::read_to_string(path).ok()?;
    let announcement: LocalGraspAnnouncement = serde_json::from_str(&text).ok()?;
    let addr = announcement.address.trim();
    if addr.starts_with("http://127.0.0.1:") {
        Some(addr.to_string())
    } else {
        None
    }
}

fn current_git_nostr_policy(
    cx: &App,
) -> (
    NostrGitVisibilityContent,
    NostrGitBackingHostContent,
    Option<String>,
) {
    let nostr = SettingsStore::global(cx)
        .raw_user_settings()
        .and_then(|u| u.content.kask.as_ref())
        .and_then(|k| k.nostr.as_ref());
    let git = nostr.and_then(|n| n.git.as_ref());
    let visibility = git.and_then(|g| g.default_visibility).unwrap_or_default();
    let backing_host = git.and_then(|g| g.default_backing_host).unwrap_or_default();
    let grasp_public_url = nostr
        .and_then(|n| n.grasp.as_ref())
        .and_then(|g| g.public_base_url.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    (visibility, backing_host, grasp_public_url)
}

pub(crate) fn render_nostr_remote_menu(
    repository: Option<Entity<Repository>>,
    _fs: Arc<dyn Fs>,
    cx: &App,
) -> AnyElement {
    let (visibility, backing_host, grasp_public_url) = current_git_nostr_policy(cx);
    let summary = format_visibility_summary(visibility, backing_host);
    let local_grasp_url = discover_local_grasp_url();
    let remote_url = repository.as_ref().and_then(|repo| {
        repo.read(cx)
            .default_remote_url()
            .map(|url| url.to_string())
    });
    let nostr_label = remote_url.as_deref().and_then(detect_nostr_remote_label);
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
            let local_grasp_url = local_grasp_url.clone();
            let grasp_public_url = grasp_public_url.clone();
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
                }

                if let Some(grasp_url) = local_grasp_url {
                    menu = menu.separator().entry(
                        format!("Copy Local Grasp URL ({grasp_url})"),
                        None,
                        move |_, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(grasp_url.clone()));
                        },
                    );
                }
                if let Some(pub_grasp) = grasp_public_url {
                    menu = menu.entry(
                        format!("Copy Public Grasp URL ({pub_grasp})"),
                        None,
                        move |_, cx: &mut App| {
                            cx.write_to_clipboard(ClipboardItem::new_string(pub_grasp.clone()));
                        },
                    );
                }

                menu.separator().entry(
                    "Configure Visibility, Relays & Grasp in Settings…",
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
                NostrGitBackingHostContent::LocalGrasp,
            ),
            "Private · local_grasp"
        );
        assert_eq!(
            format_visibility_summary(
                NostrGitVisibilityContent::Public,
                NostrGitBackingHostContent::Github,
            ),
            "Public · github"
        );
    }
}
