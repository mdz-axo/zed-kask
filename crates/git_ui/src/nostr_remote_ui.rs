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

use gpui::{
    Action, Anchor, AnyElement, App, ClipboardItem, Entity, Point, PromptLevel, ReadGlobal, Window,
    px,
};
use hkask_git_nostr::{
    NostrRemoteOwner, NostrRemoteRef, RepositoryCoordinate, normalize_github_clone_url,
    parse_nostr_remote,
};
use hkask_tool_invoker::shared_tool_invoker;
use hkask_types::tool_response::{parse_tool_error, parse_tool_response};
use project::git_store::Repository;
use serde_json::{Value, json};
use settings::{NostrGitBackingHostContent, NostrGitVisibilityContent, SettingsStore};
use ui::{ContextMenu, IconButton, IconName, IconSize, PopoverMenu, Tooltip, prelude::*};
use workspace::Workspace;

use crate::nostr_operations::{NostrOperationKind, open_operation_center, open_operation_form};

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

/// Verified NIP-34 repository metadata needed to configure a Rust-native
/// object-store remote. The Nostr coordinate stays the identity; the clone
/// URL is only the Git transport endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedNostrRepository {
    pub coordinate: String,
    pub identifier: String,
    pub owner_pubkey: String,
    pub clone_urls: Vec<String>,
    pub relays: Vec<String>,
}

/// Resolve a `nostr://` repository through the existing `nostr-client` MCP
/// tool. This is read-only: it never clones, signs, or invokes a helper.
pub(crate) async fn resolve_nostr_repository(
    repository: &str,
) -> anyhow::Result<ResolvedNostrRepository> {
    let invoker = shared_tool_invoker()
        .ok_or_else(|| anyhow::anyhow!(hkask_tool_invoker::NOT_WIRED_MESSAGE))?;
    let output = invoker
        .invoke_tool(
            "nostr-client",
            "nostr_resolve_git_repository",
            json!({ "repository": repository }),
        )
        .await
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    if let Some(error) = parse_tool_error(&output) {
        anyhow::bail!(error.message);
    }
    let content = parse_tool_response(&output)
        .ok_or_else(|| anyhow::anyhow!("nostr-client returned an unreadable response"))?;
    let coordinate = content
        .get("coordinate")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("resolved repository carried no coordinate"))?
        .to_string();
    let announcement = content
        .get("announcement")
        .ok_or_else(|| anyhow::anyhow!("resolved repository carried no announcement"))?;
    let identifier = announcement
        .get("identifier")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let owner_pubkey = content
        .get("owner_pubkey")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let clone_urls = string_array(announcement.get("clone_urls"));
    if clone_urls.is_empty() {
        anyhow::bail!("the verified announcement advertises no clone URLs");
    }
    let relays = string_array(announcement.get("relays"));
    Ok(ResolvedNostrRepository {
        coordinate,
        identifier,
        owner_pubkey,
        clone_urls,
        relays,
    })
}

fn string_array(value: Option<&Value>) -> Vec<String> {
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

async fn git_config(work_dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let mut command = util::command::new_command("git");
    command.current_dir(work_dir).args(args);
    // A Nostr-derived object-store URL must not invoke an unapproved
    // transport helper, and no Git child may inherit a signing secret.
    command.env("GIT_PROTOCOL_FROM_USER", "0");
    util::command::scrub_nostr_signing_env(&mut command);
    let output = command
        .output()
        .await
        .map_err(|error| anyhow::anyhow!("git {}: {error}", args.join(" ")))?;
    if !output.status.success() {
        anyhow::bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Point a repository's `nostr://` remote at its verified object store using
/// repository-local `url.<base>.insteadOf` / `pushInsteadOf` entries. The
/// Nostr URL remains the identity; ordinary fetch/pull/push never invokes a
/// remote helper and no global Git config is touched.
pub(crate) async fn configure_nostr_object_store(
    work_dir: &Path,
    remote_name: &str,
    identity_url: &str,
    clone_url: &str,
    push_url: Option<&str>,
) -> anyhow::Result<()> {
    if parse_nostr_remote(identity_url).is_err() {
        anyhow::bail!("invalid nostr:// repository identity: {identity_url}");
    }
    validate_object_store_url(clone_url)?;
    if let Some(push_url) = push_url {
        validate_object_store_url(push_url)?;
    }
    git_config(work_dir, &["remote", "set-url", remote_name, identity_url]).await?;
    git_config(
        work_dir,
        &[
            "config",
            "--local",
            "--replace-all",
            &format!("url.{clone_url}.insteadOf"),
            identity_url,
        ],
    )
    .await?;
    if let Some(push_url) = push_url.filter(|push_url| *push_url != clone_url) {
        git_config(
            work_dir,
            &[
                "config",
                "--local",
                "--replace-all",
                &format!("url.{push_url}.pushInsteadOf"),
                identity_url,
            ],
        )
        .await?;
    }
    // Verify the effective endpoints Git will actually use. `get-url`
    // expands insteadOf/pushInsteadOf, so this is the transport contract.
    let fetch = git_config(work_dir, &["remote", "get-url", remote_name]).await?;
    let push = git_config(work_dir, &["remote", "get-url", "--push", remote_name]).await?;
    if fetch != clone_url || push != push_url.unwrap_or(clone_url) {
        anyhow::bail!(
            "object-store configuration did not take effect (fetch={fetch}, push={push})"
        );
    }
    Ok(())
}

fn validate_object_store_url(raw: &str) -> anyhow::Result<()> {
    // SCP-like SSH remotes (`git@host:owner/repo.git`) are valid object-store
    // endpoints but are not URLs.
    if !raw.contains("://") && raw.contains('@') && raw.contains(':') {
        return Ok(());
    }
    let parsed = url::Url::parse(raw)
        .map_err(|error| anyhow::anyhow!("invalid object-store URL `{raw}`: {error}"))?;
    if parsed.password().is_some() || (parsed.scheme() != "ssh" && !parsed.username().is_empty()) {
        anyhow::bail!("object-store URL must not carry embedded credentials");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        anyhow::bail!("object-store URL must not carry query strings or fragments");
    }
    match parsed.scheme() {
        "https" | "http" | "ssh" | "file" => Ok(()),
        scheme => anyhow::bail!("unsupported object-store URL scheme `{scheme}`"),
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
    workspace: gpui::WeakEntity<Workspace>,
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
            let is_local_project = workspace
                .read_with(cx, |workspace, cx| workspace.project().read(cx).is_local())
                .unwrap_or(false);
            // Local Git-Nostr actions run `git` on the client host; omit them
            // for SSH/remote repositories where `work_directory_abs_path` is a
            // remote path.
            let repository = is_local_project.then(|| repository.clone()).flatten();
            let workspace = workspace.clone();
            Some(ContextMenu::build(window, cx, move |menu, _, _| {
                let mut menu = menu.header(format!("Git on Nostr ({summary})")).entry(
                    "Connect nostr:// Repository…",
                    None,
                    move |window: &mut Window, cx: &mut App| {
                        window.dispatch_action(git::Clone.boxed_clone(), cx);
                    },
                );

                if let (Some(url), Some(label)) = (remote_url.clone(), nostr_label.clone()) {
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

                if let Some(repository) = repository.clone() {
                    menu = menu
                        .separator()
                        .header("Git-Nostr Workflows")
                        .entry("Operation Center…", None, {
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                open_operation_center(workspace.clone(), window, cx);
                            }
                        })
                        .entry("Hosting Login…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::Login,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Init / Announce Existing…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::Init,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Create Repository…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::Create,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Announce Metadata…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::Announce,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Fork Repository…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::Fork,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Set Push URL…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::SetPushUrl,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .separator()
                        .entry("Open Pull Request…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::PrOpen,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Update Pull Request", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::PrUpdate,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Checkout Pull Request…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::PrCheckout,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Send Patch Series…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::SendPatch,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Apply Patch Series…", None, {
                            let repository = repository.clone();
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::Am,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .separator()
                        .entry("Backup Repository…", None, {
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                let path = repository
                                    .read(cx)
                                    .work_directory_abs_path
                                    .to_string_lossy()
                                    .to_string();
                                open_operation_form(
                                    NostrOperationKind::Backup,
                                    path,
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .entry("Restore Repository…", None, {
                            let workspace = workspace.clone();
                            move |window: &mut Window, cx: &mut App| {
                                open_operation_form(
                                    NostrOperationKind::Restore,
                                    String::new(),
                                    workspace.clone(),
                                    window,
                                    cx,
                                );
                            }
                        });
                }

                if is_nostr_repo {
                    if let (Some(repository), Some(identity_url)) =
                        (repository.clone(), remote_url.clone())
                    {
                        menu = menu.entry(
                            "Connect Nostr Remote to Object Store",
                            None,
                            move |window: &mut Window, cx: &mut App| {
                                let work_dir =
                                    repository.read(cx).work_directory_abs_path.clone();
                                let identity_url = identity_url.clone();
                                window
                                    .spawn(cx, async move |cx| {
                                        let result = async {
                                            let resolved =
                                                resolve_nostr_repository(&identity_url).await?;
                                            let clone_url = resolved
                                                .clone_urls
                                                .first()
                                                .cloned()
                                                .ok_or_else(|| {
                                                    anyhow::anyhow!(
                                                        "the verified announcement advertises no clone URLs"
                                                    )
                                                })?;
                                            // Resolve the actual remote name carrying `identity_url`
                                            // instead of hardcoding `"origin"` (GI-232).
                                            let mut target_remote = "origin".to_string();
                                            if let Ok(remotes) =
                                                git_config(&work_dir, &["remote"]).await
                                            {
                                                for name in remotes
                                                    .lines()
                                                    .map(str::trim)
                                                    .filter(|s| !s.is_empty())
                                                {
                                                    if fetch_remote_url(&work_dir, name)
                                                        .await
                                                        .ok()
                                                        .as_deref()
                                                        == Some(identity_url.as_str())
                                                    {
                                                        target_remote = name.to_string();
                                                        break;
                                                    }
                                                }
                                            }
                                            configure_nostr_object_store(
                                                &work_dir,
                                                &target_remote,
                                                &identity_url,
                                                &clone_url,
                                                None,
                                            )
                                            .await?;
                                            anyhow::Ok(resolved)
                                        }
                                        .await;
                                        cx.update(|window, cx| match result {
                                            Ok(resolved) => {
                                                let _ = window.prompt(
                                                    PromptLevel::Info,
                                                    "Nostr object store connected",
                                                    Some(&format!(
                                                        "{} now fetches and pushes through {}",
                                                        resolved.coordinate,
                                                        resolved
                                                            .clone_urls
                                                            .first()
                                                            .cloned()
                                                            .unwrap_or_default()
                                                    )),
                                                    &["OK"],
                                                    cx,
                                                );
                                            }
                                            Err(error) => {
                                                let _ = window.prompt(
                                                    PromptLevel::Critical,
                                                    "Nostr object store connection failed",
                                                    Some(&error.to_string()),
                                                    &["OK"],
                                                    cx,
                                                );
                                            }
                                        })
                                        .ok();
                                    })
                                    .detach();
                            },
                        );
                    }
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
    let mut command = util::command::new_command("git");
    command
        .args([
            "ls-remote",
            "--symref",
            remote_name,
            "HEAD",
            "refs/heads/*",
            "refs/tags/*",
        ])
        .current_dir(work_dir);
    // The post-push ref-state path must not leak signing credentials into the
    // helper or any credential/transport subprocess it spawns.
    util::command::scrub_nostr_signing_env(&mut command);
    let output = command.output().await.map_err(|error| {
        anyhow::anyhow!("remote snapshot for `{remote_name}` could not run git ls-remote: {error}")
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

async fn fetch_remote_url(work_dir: &Path, remote_name: &str) -> anyhow::Result<String> {
    let mut command = util::command::new_command("git");
    // Read the raw configured URL, not `git remote get-url` (which expands
    // insteadOf). The Nostr URL is the repository identity; the expanded
    // object-store URL is only the transport endpoint.
    command
        .args([
            "config",
            "--local",
            "--get",
            &format!("remote.{remote_name}.url"),
        ])
        .current_dir(work_dir);
    util::command::scrub_nostr_signing_env(&mut command);
    let output = command.output().await.map_err(|error| {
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
        let repo_address = if parse_nostr_remote(&remote_url).is_ok() {
            match resolve_nostr_repository(&remote_url).await {
                Ok(resolved) => RepositoryCoordinate::parse(&resolved.coordinate).ok(),
                Err(error) => {
                    log::warn!("NIP-34 repository resolution for {remote_name} failed: {error}");
                    None
                }
            }
        } else {
            derive_repository_coordinate(&remote_url, &work_dir, &configured_npub)
        };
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
    fn object_store_url_validation_rejects_credentials_and_unknown_schemes() {
        assert!(validate_object_store_url("https://github.com/owner/repo.git").is_ok());
        assert!(validate_object_store_url("ssh://git@github.com/owner/repo.git").is_ok());
        assert!(validate_object_store_url("file:///srv/git/repo.git").is_ok());
        assert!(validate_object_store_url("https://user:pass@example.com/repo.git").is_err());
        assert!(validate_object_store_url("ext::sh -c evil").is_err());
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
    fn nostr_identity_uses_local_object_store_instead_of_without_global_config() {
        let temp = tempfile::tempdir().expect("temporary repository directory");
        let remote = temp.path().join("remote.git");
        let push_remote = temp.path().join("push.git");
        let local = temp.path().join("local");
        git(
            temp.path(),
            &["init", "--bare", remote.to_str().expect("remote path")],
        );
        git(
            temp.path(),
            &["init", "--bare", push_remote.to_str().expect("push path")],
        );
        git(
            temp.path(),
            &["init", "-b", "main", local.to_str().expect("local path")],
        );
        git(&local, &["config", "user.name", "P0 Test"]);
        git(&local, &["config", "user.email", "p0@example.invalid"]);
        std::fs::write(local.join("README.md"), "nostr transport\n").expect("write file");
        git(&local, &["add", "README.md"]);
        git(&local, &["commit", "-m", "initial"]);
        let identity =
            "nostr://npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6/zed-kask";
        git(&local, &["remote", "add", "origin", identity]);
        let clone_url = url::Url::from_file_path(&remote)
            .expect("file URL")
            .to_string();
        let push_url = url::Url::from_file_path(&push_remote)
            .expect("file URL")
            .to_string();
        futures_lite::future::block_on(configure_nostr_object_store(
            &local,
            "origin",
            identity,
            &clone_url,
            Some(&push_url),
        ))
        .expect("object store configures");
        assert_eq!(
            git_stdout(&local, &["config", "--local", "--get", "remote.origin.url"]),
            identity
        );
        assert_eq!(
            git_stdout(&local, &["remote", "get-url", "origin"]),
            clone_url
        );
        assert_eq!(
            git_stdout(&local, &["remote", "get-url", "--push", "origin"]),
            push_url
        );
        git(&local, &["push", "origin", "main"]);
        assert_eq!(
            git_stdout(&push_remote, &["rev-parse", "refs/heads/main"]),
            git_stdout(&local, &["rev-parse", "main"])
        );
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
