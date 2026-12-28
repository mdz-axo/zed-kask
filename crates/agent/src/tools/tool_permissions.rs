use crate::{
    GlobalSkillFiles, Thread, ToolCallEventStream, ToolPermissionContext, ToolPermissionDecision,
    decide_permission_for_path, path_matches_always_confirm,
};
use agent_client_protocol::v2::schema as acp;
use agent_skills::is_agents_skills_path;
use anyhow::{Result, anyhow};
use fs::Fs;
use gpui::{App, Entity, Task, WeakEntity};
use project::{Project, ProjectPath};
use settings::Settings;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use util::{paths::component_matches_ignore_ascii_case, paths::normalize_path, rel_path::RelPath};

pub enum SensitiveSettingsKind {
    Local,
    Global,
    AgentSkills,
}

/// Canonical target key for `DenialLedger` quarantine on file-write sinks.
/// Canonicalizes the deepest existing ancestor on disk so symlink aliases
/// cannot bypass per-target quarantine, falling back to lexical normalization
/// when no ancestor exists on the host filesystem (e.g. in-memory test FS).
fn file_write_target_key(target_path: &Path) -> String {
    let normalized = normalize_path(target_path);
    let canonical = canonicalize_best_effort(&normalized);
    format!("file:{}", canonical.to_string_lossy())
}

fn canonicalize_best_effort(normalized: &Path) -> PathBuf {
    let mut suffix_components = Vec::new();
    let mut current = normalized;
    loop {
        if let Ok(resolved) = std::fs::canonicalize(current) {
            let mut full = resolved;
            for component in suffix_components.into_iter().rev() {
                full.push(component);
            }
            return full;
        }
        let Some(file_name) = current.file_name() else {
            return normalized.to_path_buf();
        };
        suffix_components.push(file_name.to_os_string());
        let Some(parent) = current.parent() else {
            return normalized.to_path_buf();
        };
        if parent == current {
            return normalized.to_path_buf();
        }
        current = parent;
    }
}

fn ifc_deny_error(tool_name: &str, target_path: &Path) -> anyhow::Error {
    anyhow!(
        "IFC policy blocked {} to '{}': session locked out after repeated hard denials",
        tool_name,
        target_path.display()
    )
}

/// Evaluate the `FileWriteOutsideRoots` IFC sink: emit the observe record,
/// compute the 2D (`Trust × Sensitivity`) decision, resolve against the
/// configured per-sink rollout mode (default `Observe`), and apply the
/// session-scoped `DenialLedger` quarantine / circuit breaker.
fn evaluate_file_write_sink(
    tool_name: &str,
    target_path: &Path,
    event_stream: &ToolCallEventStream,
) -> hkask_types::ifc::IfcEnforcedVerdict {
    let Some(context) = event_stream.ifc_context() else {
        return hkask_types::ifc::IfcEnforcedVerdict::Allow;
    };
    if !context.enabled {
        return hkask_types::ifc::IfcEnforcedVerdict::Allow;
    }
    if let Some(record) = hkask_types::ifc::IfcObserveRecord::for_decision(
        hkask_types::ifc::IfcEnforcementPoint::ToolPermissions,
        context.thread_id.clone(),
        context.turn_id.clone(),
        tool_name.to_string(),
        hkask_types::ifc::SensitiveSink::FileWriteOutsideRoots,
        context.taint.context_label(),
        context.taint.sources().to_vec(),
    ) {
        hkask_types::ifc::record_observe(record);
    }
    let Some(handle) = event_stream.ifc_enforcement() else {
        return hkask_types::ifc::IfcEnforcedVerdict::LogOnly;
    };
    let requires_approval = hkask_types::ifc::would_require_approval_2d(
        hkask_types::ifc::SensitiveSink::FileWriteOutsideRoots,
        context.taint.context_label(),
        handle.sensitivity,
        hkask_types::ifc::ArgumentProvenance::Unknown,
        hkask_types::ifc::OperatorIntent::Unknown,
    );
    let base = handle.rollout.resolve(
        hkask_types::ifc::SensitiveSink::FileWriteOutsideRoots,
        requires_approval,
    );
    let target_key = file_write_target_key(target_path);
    let local_verdict = handle.denial_ledger.borrow().apply(&target_key, base);
    if let Some(actor) = event_stream.calling_actor() {
        let actor_str = actor.to_string();
        local_verdict.strictest(hkask_types::ifc::apply_denial_ledger(
            Some(&actor_str),
            &target_key,
            base,
        ))
    } else {
        local_verdict
    }
}

/// Record the operator's approval or hard denial for an IFC-escalated
/// `FileWriteOutsideRoots` prompt in the session `DenialLedger` (and mirror
/// into the cross-sink host registry when a calling actor is attached).
fn record_file_write_ifc_outcome(
    target_path: &Path,
    verdict: hkask_types::ifc::IfcEnforcedVerdict,
    event_stream: &ToolCallEventStream,
    outcome: &Result<()>,
) {
    if verdict != hkask_types::ifc::IfcEnforcedVerdict::RequireApproval {
        return;
    }
    let Some(handle) = event_stream.ifc_enforcement() else {
        return;
    };
    let mut ledger = handle.denial_ledger.borrow_mut();
    let actor = event_stream.calling_actor().map(|a| a.to_string());
    if outcome.is_ok() {
        ledger.record_approved();
        if let Some(actor_str) = actor.as_deref() {
            hkask_types::ifc::record_approved_for_actor(Some(actor_str));
        }
    } else {
        let target_key = file_write_target_key(target_path);
        ledger.record_denial(target_key.clone(), true);
        if let Some(actor_str) = actor.as_deref() {
            hkask_types::ifc::record_denial_for_actor(Some(actor_str), &target_key, true);
        }
    }
}

/// Result of resolving a path within the project with symlink safety checks.
///
/// See [`resolve_project_path`].
#[derive(Debug, Clone)]
pub enum ResolvedProjectPath {
    /// The path resolves to a location safely within the project boundaries.
    Safe(ProjectPath),
    /// The path resolves through a symlink to a location outside the project.
    /// Agent tools should prompt the user before proceeding with access.
    SymlinkEscape {
        /// The project-relative path (before symlink resolution).
        project_path: ProjectPath,
        /// The canonical (real) filesystem path the symlink points to.
        canonical_target: PathBuf,
    },
}

/// Asynchronously canonicalizes the absolute paths of all worktrees in a
/// project using the provided `Fs`. The returned paths can be passed to
/// [`resolve_project_path`] and related helpers so that they don't need to
/// perform blocking filesystem I/O themselves.
pub async fn canonicalize_worktree_roots<C: gpui::AppContext>(
    project: &Entity<Project>,
    fs: &Arc<dyn Fs>,
    cx: &C,
) -> Vec<PathBuf> {
    let abs_paths: Vec<Arc<Path>> = project.read_with(cx, |project, cx| {
        project
            .worktrees(cx)
            .map(|worktree| worktree.read(cx).abs_path())
            .collect()
    });

    let mut canonical_roots = Vec::with_capacity(abs_paths.len());
    for abs_path in &abs_paths {
        match fs.canonicalize(abs_path).await {
            Ok(canonical) => canonical_roots.push(canonical),
            Err(_) => canonical_roots.push(abs_path.to_path_buf()),
        }
    }
    canonical_roots
}

/// Walks up ancestors of `path` to find the deepest one that exists on disk and
/// can be canonicalized, then reattaches the remaining suffix components.
///
/// This is needed for paths where the leaf (or intermediate directories) don't
/// exist yet but an ancestor may be a symlink. For example, when creating
/// `.zed/settings.json` where `.zed` is a symlink to an external directory.
///
/// Note: intermediate directories *can* be symlinks (not just leaf entries),
/// so we must walk the full ancestor chain. For example:
///   `ln -s /external/config /project/.zed`
/// makes `.zed` an intermediate symlink directory.
async fn canonicalize_with_ancestors(path: &Path, fs: &dyn Fs) -> Option<PathBuf> {
    let mut current: Option<&Path> = Some(path);
    let mut suffix_components = Vec::new();
    loop {
        match current {
            Some(ancestor) => match fs.canonicalize(ancestor).await {
                Ok(canonical) => {
                    let mut result = canonical;
                    for component in suffix_components.into_iter().rev() {
                        result.push(component);
                    }
                    return Some(result);
                }
                Err(_) => {
                    if let Some(file_name) = ancestor.file_name() {
                        suffix_components.push(file_name.to_os_string());
                    }
                    current = ancestor.parent();
                }
            },
            None => return None,
        }
    }
}

// zed-kask: D28 — Kask visible artifacts directory override and guards.
static KASK_ARTIFACTS_DIR_OVERRIDE: parking_lot::Mutex<Option<PathBuf>> =
    parking_lot::Mutex::new(None);

/// Set the Kask visible artifacts directory override (D28 composition root).
///
/// Re-settable at runtime so operator edits to `kask.artifacts_dir` in settings
/// propagate to the built-in file tools immediately. When `None`, falls back to
/// [`hkask_types::agent_paths::resolve_artifacts_dir`] (`~/Documents/zk-data`).
pub fn set_kask_artifacts_dir_override(path: Option<PathBuf>) {
    *KASK_ARTIFACTS_DIR_OVERRIDE.lock() = path;
}

/// Returns the active Kask visible artifacts directory (`~/Documents/zk-data`
/// by default, or the operator's `kask.artifacts_dir` override).
pub fn kask_artifacts_dir() -> PathBuf {
    if let Some(path) = KASK_ARTIFACTS_DIR_OVERRIDE.lock().clone() {
        return path;
    }
    hkask_types::agent_paths::resolve_artifacts_dir()
}
fn is_within_any_worktree(canonical_path: &Path, canonical_worktree_roots: &[PathBuf]) -> bool {
    canonical_worktree_roots
        .iter()
        .any(|root| canonical_path.starts_with(root))
}

fn is_strict_descendant(path: &Path, ancestor: &Path) -> bool {
    path != ancestor && path.starts_with(ancestor)
}

pub(crate) fn expand_home_prefix(path: &Path) -> Option<PathBuf> {
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }

    let mut components = path.components();
    let first_component = components.next()?;
    if !matches!(first_component, Component::Normal(component) if component == "~") {
        return None;
    }

    let mut expanded = paths::home_dir().clone();
    for component in components {
        match component {
            Component::Normal(component) => expanded.push(component),
            Component::CurDir => {}
            Component::ParentDir => expanded.push(".."),
            Component::Prefix(_) | Component::RootDir => return None,
        }
    }
    Some(expanded)
}

pub(crate) fn expand_and_normalize_absolute_path(path: &Path) -> Option<PathBuf> {
    let expanded_path = expand_home_prefix(path)?;
    let normalized_path = normalize_path(&expanded_path);
    normalized_path.is_absolute().then_some(normalized_path)
}

fn resolve_lexical_in_root(path: &Path, raw_root: &Path) -> Option<PathBuf> {
    let normalized_path = expand_and_normalize_absolute_path(path)?;
    let normalized_root = normalize_path(raw_root);
    normalized_path
        .starts_with(&normalized_root)
        .then_some(normalized_path)
}

async fn resolve_creatable_in_root(
    path: &Path,
    raw_root: &Path,
    fs: &dyn Fs,
) -> Option<(PathBuf, PathBuf)> {
    let normalized_path = resolve_lexical_in_root(path, raw_root)?;
    let canonical_path = canonicalize_with_ancestors(&normalized_path, fs).await?;
    let canonical_root = canonicalize_with_ancestors(raw_root, fs).await?;
    canonical_path
        .starts_with(&canonical_root)
        .then_some((canonical_path, canonical_root))
}

async fn resolves_to_external_root(path: &Path, raw_root: &Path, fs: &dyn Fs) -> bool {
    let Some(normalized_path) = resolve_lexical_in_root(path, raw_root) else {
        return false;
    };
    let Some(canonical_path) = canonicalize_with_ancestors(&normalized_path, fs).await else {
        return false;
    };
    let Some(canonical_root) = canonicalize_with_ancestors(raw_root, fs).await else {
        return false;
    };
    canonical_path == canonical_root
}

async fn restrict_to_root_descendant(
    canonical_path: Option<PathBuf>,
    raw_root: &Path,
    fs: &dyn Fs,
) -> Option<PathBuf> {
    let canonical_path = canonical_path?;
    let canonical_root = canonicalize_with_ancestors(raw_root, fs).await?;
    is_strict_descendant(&canonical_path, &canonical_root).then_some(canonical_path)
}

/// If `path` names the global skills dir or one of its descendants, return the
/// canonicalized absolute path. Returns `None` for any path that resolves
/// outside the global skills tree, for relative paths that don't start with
/// `~`, or if the skills directory itself can't be canonicalized (fail closed).
pub async fn resolve_global_skill_path(path: &Path, fs: &dyn Fs) -> Option<PathBuf> {
    let skills_root = agent_skills::global_skills_dir();
    let normalized_path = resolve_lexical_in_root(path, &skills_root)?;
    let canonical_path = fs.canonicalize(&normalized_path).await.ok()?;
    let canonical_skills_dir = canonicalize_with_ancestors(&skills_root, fs).await?;

    if canonical_path.starts_with(&canonical_skills_dir)
        || is_in_linked_global_skill_dir(
            &normalized_path,
            &canonical_path,
            &canonical_skills_dir,
            fs,
        )
        .await
    {
        Some(canonical_path)
    } else {
        None
    }
}

async fn is_in_linked_global_skill_dir(
    path: &Path,
    canonical_path: &Path,
    canonical_skills_dir: &Path,
    fs: &dyn Fs,
) -> bool {
    let skills_dir = normalize_path(&agent_skills::global_skills_dir());
    let Ok(relative_path) = path.strip_prefix(&skills_dir) else {
        return false;
    };
    let Some(Component::Normal(skill_dir_name)) = relative_path.components().next() else {
        return false;
    };

    let skill_dir = skills_dir.join(skill_dir_name);
    let Ok(canonical_skill_dir) = fs.canonicalize(&skill_dir).await else {
        return false;
    };

    !canonical_skill_dir.starts_with(canonical_skills_dir)
        && canonical_path.starts_with(&canonical_skill_dir)
        && fs
            .is_file(&skill_dir.join(agent_skills::SKILL_FILE_NAME))
            .await
}

/// If `path` names the global skills dir or one of its descendants, return a
/// canonical absolute path for it whether or not the leaf already exists.
pub async fn resolve_creatable_global_skill_path(path: &Path, fs: &dyn Fs) -> Option<PathBuf> {
    resolve_creatable_in_root(path, &agent_skills::global_skills_dir(), fs)
        .await
        .map(|(canonical_path, _)| canonical_path)
}

/// Returns whether `path` resolves to the global agent skills directory itself.
pub async fn resolves_to_global_skills_dir(path: &Path, fs: &dyn Fs) -> bool {
    resolves_to_external_root(path, &agent_skills::global_skills_dir(), fs).await
}

/// Like [`resolve_global_skill_path`], but only succeeds for paths strictly
/// below the global skills dir, not the skills directory itself.
pub async fn resolve_global_skill_descendant_path(path: &Path, fs: &dyn Fs) -> Option<PathBuf> {
    let root = agent_skills::global_skills_dir();
    restrict_to_root_descendant(resolve_global_skill_path(path, fs).await, &root, fs).await
}

/// Like [`resolve_creatable_global_skill_path`], but only succeeds for paths
/// strictly below the global skills dir, not the skills directory itself.
pub async fn resolve_creatable_global_skill_descendant_path(
    path: &Path,
    fs: &dyn Fs,
) -> Option<PathBuf> {
    let root = agent_skills::global_skills_dir();
    restrict_to_root_descendant(
        resolve_creatable_global_skill_path(path, fs).await,
        &root,
        fs,
    )
    .await
}

/// If `path` lives inside a `{server}-mcp/` folder under `artifacts_dir`, return
/// `{server}`. Built-in file tools may read and list `{server}-mcp/` artifacts,
/// but producer-scoped writes belong to that MCP server's own tools (D28).
pub fn owning_mcp_server_in_artifacts_dir(path: &Path, artifacts_dir: &Path) -> Option<String> {
    let normalized_path = normalize_path(path);
    let normalized_artifacts = normalize_path(artifacts_dir);
    let relative = normalized_path.strip_prefix(&normalized_artifacts).ok()?;
    let Component::Normal(first) = relative.components().next()? else {
        return None;
    };
    let first = first.to_string_lossy();
    let server = first.strip_suffix("-mcp")?;
    (!server.is_empty()).then(|| server.to_string())
}

/// Detect whether `path` targets a `{server}-mcp/` subtree under the Kask
/// visible artifacts directory (checking both lexical and canonical forms so an
/// intra-artifacts symlink into `{server}-mcp/` cannot bypass producer write
/// ownership).
pub async fn detect_mcp_owned_kask_artifacts_path(path: &Path, fs: &dyn Fs) -> Option<String> {
    let normalized_path = expand_and_normalize_absolute_path(path)?;
    let artifacts_dir = kask_artifacts_dir();
    if let Some(server) = owning_mcp_server_in_artifacts_dir(&normalized_path, &artifacts_dir) {
        return Some(server);
    }
    let canonical_path = canonicalize_with_ancestors(&normalized_path, fs).await?;
    let canonical_artifacts_dir = canonicalize_with_ancestors(&artifacts_dir, fs).await?;
    owning_mcp_server_in_artifacts_dir(&canonical_path, &canonical_artifacts_dir)
}

/// Format an actionable refusal naming the MCP server that owns `{server}-mcp/`.
pub fn mcp_owned_artifacts_error(prefix: &str, server: &str) -> String {
    format!("{prefix} The `{server}` MCP server owns this path; use its tools.")
}

/// If `path` names the Kask visible artifacts directory (`~/Documents/zk-data`
/// by default) or one of its existing descendants, return the canonicalized
/// absolute path. Used for read-only access (`read_file`, `list_directory`,
/// `copy_path` source), including inspecting `{server}-mcp/` outputs.
pub async fn resolve_kask_artifacts_path(path: &Path, fs: &dyn Fs) -> Option<PathBuf> {
    let artifacts_root = kask_artifacts_dir();
    let normalized_path = resolve_lexical_in_root(path, &artifacts_root)?;
    let canonical_path = fs.canonicalize(&normalized_path).await.ok()?;
    let canonical_artifacts_dir = canonicalize_with_ancestors(&artifacts_root, fs).await?;

    canonical_path
        .starts_with(&canonical_artifacts_dir)
        .then_some(canonical_path)
}

/// Like [`resolve_kask_artifacts_path`], but only succeeds for paths strictly
/// below the Kask artifacts directory root.
pub async fn resolve_kask_artifacts_descendant_path(path: &Path, fs: &dyn Fs) -> Option<PathBuf> {
    let root = kask_artifacts_dir();
    restrict_to_root_descendant(resolve_kask_artifacts_path(path, fs).await, &root, fs).await
}

/// Returns whether `path` resolves to the Kask artifacts directory root itself.
pub async fn resolves_to_kask_artifacts_dir(path: &Path, fs: &dyn Fs) -> bool {
    resolves_to_external_root(path, &kask_artifacts_dir(), fs).await
}

/// If `path` names the Kask artifacts directory or one of its non-MCP-owned
/// descendants (`skills/{name}/{date}-{run}/`, reports, scratch artifacts
/// outside `{server}-mcp/`), return its canonical absolute path (whether or not
/// the leaf already exists on disk).
pub async fn resolve_creatable_kask_artifacts_path(path: &Path, fs: &dyn Fs) -> Option<PathBuf> {
    let artifacts_root = kask_artifacts_dir();
    let normalized_path = resolve_lexical_in_root(path, &artifacts_root)?;
    if owning_mcp_server_in_artifacts_dir(&normalized_path, &artifacts_root).is_some() {
        return None;
    }
    let (canonical_path, canonical_artifacts_dir) =
        resolve_creatable_in_root(path, &artifacts_root, fs).await?;
    owning_mcp_server_in_artifacts_dir(&canonical_path, &canonical_artifacts_dir)
        .is_none()
        .then_some(canonical_path)
}

/// Like [`resolve_creatable_kask_artifacts_path`], but only succeeds for paths
/// strictly below the Kask artifacts directory root.
pub async fn resolve_creatable_kask_artifacts_descendant_path(
    path: &Path,
    fs: &dyn Fs,
) -> Option<PathBuf> {
    let root = kask_artifacts_dir();
    restrict_to_root_descendant(
        resolve_creatable_kask_artifacts_path(path, fs).await,
        &root,
        fs,
    )
    .await
}

/// Existing strict descendant under the Kask artifacts directory outside
/// `{server}-mcp/` (used by `delete_path` and `move_path` source).
pub async fn resolve_writable_kask_artifacts_descendant_path(
    path: &Path,
    fs: &dyn Fs,
) -> Option<PathBuf> {
    let root = kask_artifacts_dir();
    let canonical_path = resolve_kask_artifacts_descendant_path(path, fs).await?;
    let canonical_artifacts_dir = canonicalize_with_ancestors(&root, fs).await?;
    owning_mcp_server_in_artifacts_dir(&canonical_path, &canonical_artifacts_dir)
        .is_none()
        .then_some(canonical_path)
}

/// The kind for a path that resolved into the project's global skills. Only
/// the machine the skills are on can resolve a path into them, so
/// [`sensitive_settings_kind`], which looks on this machine, can miss a remote
/// one.
pub fn global_skill_settings_kind(
    global_skill_path: Option<&PathBuf>,
) -> Option<SensitiveSettingsKind> {
    global_skill_path.map(|_| SensitiveSettingsKind::AgentSkills)
}

/// Returns the kind of sensitive settings or agent skills location this path targets, if any:
/// either inside a `.zed/` local-settings directory, inside `.agents/skills/`, or inside
/// the global config dir.
///
/// `canonical_worktree_roots` should be the result of
/// [`canonicalize_worktree_roots`]; it's used to re-check the local
/// `.zed/` and `.agents/skills/` protections against the canonical form
/// of `path`, which catches two classes of bypass that the raw-component
/// scan misses:
///
///   1. `..` traversal, e.g. `.agents/foo/../skills/SKILL.md`. The raw
///      components are `[.agents, foo, .., skills, SKILL.md]`, so the
///      consecutive-pair match in [`is_agents_skills_path`] fails.
///   2. Intra-project symlinks, e.g. a symlink `safe -> .zed` followed
///      by `safe/settings.json`. `resolve_project_path` correctly classes
///      this as *not* a symlink escape (it stays inside the project), so
///      the raw-path check is our only line of defense and it doesn't see
///      `.zed` either.
///
/// After canonicalizing we strip the matching worktree root before
/// re-scanning components, so that a worktree literally rooted at a path
/// like `~/projects/.zed/foo` doesn't classify every file inside it as
/// `.zed/` local-settings — only files that have `.zed` (or
/// `.agents/skills`) inside the worktree are flagged.
pub async fn sensitive_settings_kind(
    path: &Path,
    canonical_worktree_roots: &[PathBuf],
    fs: &dyn Fs,
) -> Option<SensitiveSettingsKind> {
    let local_settings_folder = paths::local_settings_folder_name();

    // Fast path: scan the raw path components before any I/O. Covers the
    // common case where the agent passes a path that literally contains
    // `.zed/` or `.agents/skills/`.
    if path.components().any(|component| {
        component_matches_ignore_ascii_case(component.as_os_str(), local_settings_folder)
    }) {
        return Some(SensitiveSettingsKind::Local);
    }

    if is_agents_skills_path(path) {
        return Some(SensitiveSettingsKind::AgentSkills);
    }

    let candidate = expand_home_prefix(path).unwrap_or_else(|| path.to_path_buf());
    if let Some(canonical_path) = canonicalize_with_ancestors(&candidate, fs).await {
        // Re-check the local protections against the canonical path,
        // restricted to within the project's worktrees, to catch `..`
        // and intra-project-symlink bypasses (see doc comment above).
        for root in canonical_worktree_roots {
            let Ok(relative) = canonical_path.strip_prefix(root) else {
                continue;
            };

            if relative.components().any(|component| {
                component_matches_ignore_ascii_case(component.as_os_str(), local_settings_folder)
            }) {
                return Some(SensitiveSettingsKind::Local);
            }
            if is_agents_skills_path(relative) {
                return Some(SensitiveSettingsKind::AgentSkills);
            }

            // The canonical path can only live inside one worktree, so
            // stop after the first match.
            break;
        }

        if let Some(canonical_skills_dir) =
            canonicalize_with_ancestors(&agent_skills::global_skills_dir(), fs).await
        {
            if canonical_path.starts_with(&canonical_skills_dir) {
                return Some(SensitiveSettingsKind::AgentSkills);
            }
        }

        if let Some(canonical_config_dir) =
            canonicalize_with_ancestors(paths::config_dir(), fs).await
        {
            if canonical_path.starts_with(&canonical_config_dir) {
                return Some(SensitiveSettingsKind::Global);
            }
        }
    }

    None
}

/// Resolves a path within the project, checking for symlink escapes.
///
/// This is the primary entry point for agent tools that need to resolve a
/// user-provided path string into a validated `ProjectPath`. It combines
/// path lookup (`find_project_path`) with symlink safety verification.
///
/// `canonical_worktree_roots` should be obtained from
/// [`canonicalize_worktree_roots`] before calling this function so that no
/// blocking I/O is needed here.
///
/// # Returns
///
/// - `Ok(ResolvedProjectPath::Safe(project_path))` — the path resolves to a
///   location within the project boundaries.
/// - `Ok(ResolvedProjectPath::SymlinkEscape { .. })` — the path resolves
///   through a symlink to a location outside the project. Agent tools should
///   prompt the user before proceeding.
/// - `Err(..)` — the path could not be found in the project or could not be
///   verified. The error message is suitable for returning to the model.
pub fn resolve_project_path(
    project: &Project,
    path: impl AsRef<Path>,
    canonical_worktree_roots: &[PathBuf],
    cx: &App,
) -> Result<ResolvedProjectPath> {
    let path = path.as_ref();
    let project_path = project
        .find_project_path(path, cx)
        .ok_or_else(|| anyhow!("Path {} is not in the project", path.display()))?;

    let worktree = project
        .worktree_for_id(project_path.worktree_id, cx)
        .ok_or_else(|| anyhow!("Could not resolve path {}", path.display()))?;
    let snapshot = worktree.read(cx);
    resolve_project_path_from_entries(project_path, path, canonical_worktree_roots, |rel| {
        snapshot
            .entry_for_path(rel)
            .map(|entry| (entry.is_external, entry.canonical_path.as_deref()))
    })
}

fn resolve_project_path_from_entries<'a>(
    project_path: ProjectPath,
    display_path: &Path,
    canonical_worktree_roots: &[PathBuf],
    entry_for_path: impl Fn(&RelPath) -> Option<(bool, Option<&'a Path>)>,
) -> Result<ResolvedProjectPath> {
    let mut saw_unverified_external = false;

    // Fast path: if the entry exists in the snapshot and is not marked
    // external, we know it's safe (the background scanner already verified).
    if let Some((is_external, canonical_path)) = entry_for_path(&project_path.path) {
        if !is_external {
            return Ok(ResolvedProjectPath::Safe(project_path));
        }

        // Entry is external (set by the worktree scanner when a symlink's
        // canonical target is outside the worktree root). Return the
        // canonical path if the entry has one, otherwise walk ancestors for
        // the owning external symlink's canonical target — failing closed if
        // none carries one.
        if let Some(canonical) = canonical_path {
            if is_within_any_worktree(canonical, canonical_worktree_roots) {
                return Ok(ResolvedProjectPath::Safe(project_path));
            }

            return Ok(ResolvedProjectPath::SymlinkEscape {
                project_path,
                canonical_target: canonical.to_path_buf(),
            });
        }
        saw_unverified_external = true;
    }

    // For missing/create-mode paths (or external descendants without their own
    // canonical_path), resolve symlink safety through snapshot metadata rather
    // than std::fs canonicalization. This keeps behavior correct for non-local
    // worktrees and in-memory fs backends.
    for ancestor in project_path.path.ancestors() {
        let Some((is_external, canonical_ancestor)) = entry_for_path(ancestor) else {
            continue;
        };

        if !is_external {
            if saw_unverified_external {
                return Err(anyhow!(
                    "Path {} is marked external but its canonical target could not be verified",
                    display_path.display()
                ));
            }
            return Ok(ResolvedProjectPath::Safe(project_path));
        }

        let Some(canonical_ancestor) = canonical_ancestor else {
            saw_unverified_external = true;
            continue;
        };

        let suffix = project_path.path.strip_prefix(ancestor).map_err(|_| {
            anyhow!(
                "Path {} could not be resolved in the project",
                display_path.display()
            )
        })?;

        let canonical_target = if suffix.is_empty() {
            canonical_ancestor.to_path_buf()
        } else {
            canonical_ancestor.join(suffix.as_std_path())
        };

        if is_within_any_worktree(&canonical_target, canonical_worktree_roots) {
            return Ok(ResolvedProjectPath::Safe(project_path));
        }

        return Ok(ResolvedProjectPath::SymlinkEscape {
            project_path,
            canonical_target,
        });
    }

    if saw_unverified_external {
        return Err(anyhow!(
            "Path {} is marked external but its canonical target could not be verified",
            display_path.display()
        ));
    }

    Ok(ResolvedProjectPath::Safe(project_path))
}

/// Prompts the user for permission when a path resolves through a symlink to a
/// location outside the project. This check is an additional gate after
/// settings-based deny decisions: even if a tool is configured as "always allow,"
/// a symlink escape still requires explicit user approval.
/// Resolve a caller-supplied path to a [`ProjectPath`] WITHOUT requiring the
/// path to already exist in a worktree snapshot.
///
/// `Project::find_project_path` resolves relative paths through the worktree
/// snapshot's existing entries, so a valid in-project path that does not exist
/// yet — creation being the calling tools' whole purpose — resolves to `None`,
/// which the file tools then misclassified as "outside the project" (observed
/// live 2026-10-24, twice in one session; card 6c88e56d). Absolute in-project
/// paths already strip the worktree prefix existence-free, so only the relative
/// case needs the fallback: a relative path belongs to the first visible
/// worktree (the same iteration order `find_project_path` uses). Returns
/// `None` only for paths lexically outside every visible worktree.
pub fn resolve_creatable_project_path(
    project: &Project,
    display_path: &str,
    cx: &App,
) -> Option<ProjectPath> {
    // Existing-entry resolution first — accurate whenever the target is
    // already in the snapshot.
    if let Some(existing) = project.find_project_path(display_path, cx) {
        return Some(existing);
    }
    // Lexical fallback for not-yet-existing paths. An absolute path that
    // missed above is genuinely outside every worktree.
    if Path::new(display_path).is_absolute() {
        return None;
    }
    let worktree = project.visible_worktrees(cx).next()?;
    let worktree = worktree.read(cx);
    let rel = RelPath::new(Path::new(display_path), project.path_style(cx)).ok()?;
    Some(ProjectPath {
        worktree_id: worktree.id(),
        path: rel.into_arc(),
    })
}

pub fn authorize_symlink_access(
    tool_name: &str,
    display_path: &str,
    canonical_target: &Path,
    event_stream: &ToolCallEventStream,
    cx: &mut App,
) -> Task<Result<()>> {
    let title = format!(
        "`{}` points outside the project (symlink to `{}`)",
        display_path,
        canonical_target.display(),
    );

    let context = ToolPermissionContext::symlink_target(
        tool_name,
        vec![canonical_target.display().to_string()],
    );

    event_stream.authorize_always_prompt(title, context, cx)
}

pub fn authorize_with_sensitive_settings(
    kind: Option<SensitiveSettingsKind>,
    context: ToolPermissionContext,
    title: &str,
    event_stream: &ToolCallEventStream,
    cx: &mut App,
) -> Task<Result<()>> {
    match kind {
        Some(SensitiveSettingsKind::Local) => {
            event_stream.authorize_always_prompt(format!("{title} (local settings)"), context, cx)
        }
        Some(SensitiveSettingsKind::Global) => {
            event_stream.authorize_always_prompt(format!("{title} (settings)"), context, cx)
        }
        Some(SensitiveSettingsKind::AgentSkills) => event_stream.authorize_always_prompt(
            format!("{title} (agent skills)"),
            context.for_agent_skills(),
            cx,
        ),
        None => event_stream.authorize(title, context, cx),
    }
}

/// Creates a single authorization prompt for multiple symlink escapes.
/// Each escape is a `(display_path, canonical_target)` pair.
///
/// Accepts `&[(&str, PathBuf)]` to match the natural return type of
/// [`detect_symlink_escape`], avoiding intermediate owned-to-borrowed
/// conversions at call sites.
pub fn authorize_symlink_escapes(
    tool_name: &str,
    escapes: &[(&str, PathBuf)],
    event_stream: &ToolCallEventStream,
    cx: &mut App,
) -> Task<Result<()>> {
    debug_assert!(!escapes.is_empty());

    if escapes.len() == 1 {
        return authorize_symlink_access(tool_name, escapes[0].0, &escapes[0].1, event_stream, cx);
    }

    let targets = escapes
        .iter()
        .map(|(path, target)| format!("`{}` → `{}`", path, target.display()))
        .collect::<Vec<_>>()
        .join(" and ");
    let title = format!("{} (symlinks outside project)", targets);

    let context = ToolPermissionContext::symlink_target(
        tool_name,
        escapes
            .iter()
            .map(|(_, target)| target.display().to_string())
            .collect(),
    );

    event_stream.authorize_always_prompt(title, context, cx)
}

/// Collects symlink escape info for a path without creating an authorization task.
/// Returns `Some((display_path, canonical_target))` if the path escapes via symlink.
pub fn detect_symlink_escape<'a>(
    project: &Project,
    display_path: &'a str,
    canonical_worktree_roots: &[PathBuf],
    cx: &App,
) -> Option<(&'a str, PathBuf)> {
    match resolve_project_path(project, display_path, canonical_worktree_roots, cx).ok()? {
        ResolvedProjectPath::Safe(_) => None,
        ResolvedProjectPath::SymlinkEscape {
            canonical_target, ..
        } => Some((display_path, canonical_target)),
    }
}

/// Collects symlink escape info for two paths (source and destination) and
/// returns any escapes found. This deduplicates the common pattern used by
/// tools that operate on two paths (copy, move).
///
/// Returns a `Vec` of `(display_path, canonical_target)` pairs for paths
/// that escape the project via symlink. The returned vec borrows the display
/// paths from the input strings.
pub fn collect_symlink_escapes<'a>(
    project: &Project,
    source_path: &'a str,
    destination_path: &'a str,
    canonical_worktree_roots: &[PathBuf],
    cx: &App,
) -> Vec<(&'a str, PathBuf)> {
    let mut escapes = Vec::new();
    if let Some(escape) = detect_symlink_escape(project, source_path, canonical_worktree_roots, cx)
    {
        escapes.push(escape);
    }
    if let Some(escape) =
        detect_symlink_escape(project, destination_path, canonical_worktree_roots, cx)
    {
        escapes.push(escape);
    }
    escapes
}

/// Checks authorization for file edits, handling symlink escapes and
/// sensitive settings paths.
///
/// # Authorization precedence
///
/// When a symlink escape is detected, the symlink authorization prompt
/// *replaces* (rather than supplements) the normal tool-permission prompt.
/// This is intentional: the symlink prompt already requires explicit user
/// approval and displays the canonical target, which provides strictly more
/// security-relevant information than the generic tool confirmation. Requiring
/// two sequential prompts for the same operation would degrade UX without
/// meaningfully improving security, since the user must already approve the
/// more specific symlink-escape prompt.
///
/// # Edits inside the project
///
/// A `confirm` default deliberately doesn't prompt for edits inside the
/// project, because those are reviewed after the fact. An `always_confirm`
/// pattern is an explicit request to prompt for a path, so it prompts inside
/// the project too.
pub fn authorize_file_edit(
    tool_name: &str,
    path: &Path,
    thread: &WeakEntity<Thread>,
    event_stream: &ToolCallEventStream,
    cx: &mut App,
) -> Task<Result<()>> {
    let path_str = path.to_string_lossy();

    let settings = agent_settings::AgentSettings::get_global(cx);
    let decision = decide_permission_for_path(tool_name, &path_str, settings);
    let has_tool_specific_confirm = settings
        .tool_permissions
        .tools
        .get(tool_name)
        .is_some_and(|rules| rules.default == Some(settings::ToolPermissionMode::Confirm))
        && matches!(decision, ToolPermissionDecision::Confirm);

    if let ToolPermissionDecision::Deny(reason) = decision {
        return Task::ready(Err(anyhow!("{}", reason)));
    }

    let matches_always_confirm = path_matches_always_confirm(tool_name, &path_str, settings);

    let path_owned = path.to_path_buf();
    let title = format!("Edit {}", util::markdown::MarkdownInlineCode(&path_str));
    let tool_name = tool_name.to_string();
    let thread = thread.clone();
    let event_stream = event_stream.clone();

    // The raw-path sensitivity checks are synchronous (pure path inspection).
    // We still have to spawn anyway to resolve symlink escapes against the
    // worktree, but we can short-circuit straight to the appropriate
    // SensitiveSettingsKind on these fast paths and skip the async
    // `sensitive_settings_kind` canonicalization step below.
    let local_settings_folder = paths::local_settings_folder_name();
    let is_local_settings = path.components().any(|component| {
        component_matches_ignore_ascii_case(component.as_os_str(), local_settings_folder)
    });
    let is_agents_skills = is_agents_skills_path(path);

    cx.spawn(async move |cx| {
        // Resolve the path and check for symlink escapes.
        let (project_entity, fs) = thread.read_with(cx, |thread, cx| {
            let project = thread.project().clone();
            let fs = project.read(cx).fs().clone();
            (project, fs)
        })?;

        let canonical_roots = canonicalize_worktree_roots(&project_entity, &fs, cx).await;

        let resolved = project_entity.read_with(cx, |project, cx| {
            resolve_project_path(project, &path_owned, &canonical_roots, cx)
        });

        if let Ok(ResolvedProjectPath::SymlinkEscape {
            canonical_target, ..
        }) = &resolved
        {
            let ifc_verdict = evaluate_file_write_sink(&tool_name, canonical_target, &event_stream);
            if ifc_verdict == hkask_types::ifc::IfcEnforcedVerdict::Deny {
                return Err(ifc_deny_error(&tool_name, canonical_target));
            }
            let authorize = cx.update(|cx| {
                authorize_symlink_access(
                    &tool_name,
                    &path_owned.to_string_lossy(),
                    canonical_target,
                    &event_stream,
                    cx,
                )
            });
            let result = authorize.await;
            record_file_write_ifc_outcome(canonical_target, ifc_verdict, &event_stream, &result);
            return result;
        }

        // Create-mode paths may not resolve yet, so also inspect the parent path
        // for symlink escapes before applying settings-based allow decisions.
        if resolved.is_err() {
            if let Some(parent_path) = path_owned.parent() {
                let parent_resolved = project_entity.read_with(cx, |project, cx| {
                    resolve_project_path(project, parent_path, &canonical_roots, cx)
                });

                if let Ok(ResolvedProjectPath::SymlinkEscape {
                    canonical_target, ..
                }) = &parent_resolved
                {
                    let ifc_verdict =
                        evaluate_file_write_sink(&tool_name, canonical_target, &event_stream);
                    if ifc_verdict == hkask_types::ifc::IfcEnforcedVerdict::Deny {
                        return Err(ifc_deny_error(&tool_name, canonical_target));
                    }
                    let authorize = cx.update(|cx| {
                        authorize_symlink_access(
                            &tool_name,
                            &path_owned.to_string_lossy(),
                            canonical_target,
                            &event_stream,
                            cx,
                        )
                    });
                    let result = authorize.await;
                    record_file_write_ifc_outcome(
                        canonical_target,
                        ifc_verdict,
                        &event_stream,
                        &result,
                    );
                    return result;
                }
            }
        }

        let explicitly_allowed = matches!(decision, ToolPermissionDecision::Allow);

        // Check sensitive settings asynchronously. Short-circuit on the
        // raw-path fast paths to skip the canonicalization in
        // `sensitive_settings_kind`; the slow path still runs for paths
        // that don't trivially look sensitive, so `..` traversal and
        // intra-project-symlink bypasses are still caught there.
        let settings_kind = if is_local_settings {
            Some(SensitiveSettingsKind::Local)
        } else if is_agents_skills {
            Some(SensitiveSettingsKind::AgentSkills)
        } else {
            sensitive_settings_kind(&path_owned, &canonical_roots, fs.as_ref()).await
        };
        let settings_kind = match settings_kind {
            Some(settings_kind) => Some(settings_kind),
            None => {
                let global_skill_files =
                    cx.update(|cx| GlobalSkillFiles::for_project(&project_entity, cx));
                let global_skill_path = global_skill_files.resolve_creatable(&path_owned, cx).await;
                global_skill_settings_kind(global_skill_path.as_ref())
            }
        };

        let is_sensitive = settings_kind.is_some();
        if explicitly_allowed && !is_sensitive {
            return Ok(());
        }

        match settings_kind {
            Some(SensitiveSettingsKind::Local) => {
                let authorize = cx.update(|cx| {
                    let context = ToolPermissionContext::new(
                        &tool_name,
                        vec![path_owned.to_string_lossy().to_string()],
                    );
                    event_stream.authorize_always_prompt(
                        format!("{title} (local settings)"),
                        context,
                        cx,
                    )
                });
                return authorize.await;
            }
            Some(SensitiveSettingsKind::Global) => {
                let authorize = cx.update(|cx| {
                    let context = ToolPermissionContext::new(
                        &tool_name,
                        vec![path_owned.to_string_lossy().to_string()],
                    );
                    event_stream.authorize_always_prompt(format!("{title} (settings)"), context, cx)
                });
                return authorize.await;
            }
            Some(SensitiveSettingsKind::AgentSkills) => {
                let authorize = cx.update(|cx| {
                    let context = ToolPermissionContext::new(
                        &tool_name,
                        vec![path_owned.to_string_lossy().to_string()],
                    )
                    .for_agent_skills();
                    event_stream.authorize_always_prompt(
                        format!("{title} (agent skills)"),
                        context,
                        cx,
                    )
                });
                return authorize.await;
            }
            None => {}
        }

        // Settings are not consulted again here because they are only
        // evaluated against the raw path, which can miss a pattern that
        // matched the normalized one.
        if matches_always_confirm {
            let authorize = cx.update(|cx| {
                let context = ToolPermissionContext::new(
                    &tool_name,
                    vec![path_owned.to_string_lossy().to_string()],
                );
                event_stream.authorize_always_prompt(&title, context, cx)
            });
            return authorize.await;
        }

        // S1 Phase 1: a write that resolves outside the workspace and is not a
        // creatable artifact descendant is the ratified file-write sink.
        // Resolve the artifact descendant once, only for paths that are not
        // already safely inside the workspace (preserving the pre-S1 I/O).
        let inside_workspace = matches!(&resolved, Ok(ResolvedProjectPath::Safe(_)));
        let inside_artifacts = if inside_workspace {
            false
        } else {
            resolve_creatable_kask_artifacts_descendant_path(&path_owned, fs.as_ref())
                .await
                .is_some()
        };
        let ifc_verdict = if !inside_workspace && !inside_artifacts {
            evaluate_file_write_sink(&tool_name, &path_owned, &event_stream)
        } else {
            hkask_types::ifc::IfcEnforcedVerdict::Allow
        };
        if ifc_verdict == hkask_types::ifc::IfcEnforcedVerdict::Deny {
            return Err(ifc_deny_error(&tool_name, &path_owned));
        }

        match resolved {
            Ok(_) if !has_tool_specific_confirm => Ok(()),
            Err(_) if !has_tool_specific_confirm && inside_artifacts => Ok(()),
            _ => {
                let authorize = cx.update(|cx| {
                    let context = ToolPermissionContext::new(
                        &tool_name,
                        vec![path_owned.to_string_lossy().to_string()],
                    );
                    if ifc_verdict == hkask_types::ifc::IfcEnforcedVerdict::RequireApproval {
                        event_stream.authorize_always_prompt(&title, context, cx)
                    } else {
                        event_stream.authorize(&title, context, cx)
                    }
                });
                let result = authorize.await;
                record_file_write_ifc_outcome(&path_owned, ifc_verdict, &event_stream, &result);
                result
            }
        }
    })
}

/// The user's choice when prompted about how to handle unsaved changes
/// in a buffer that the agent wants to edit or overwrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirtyBufferDecision {
    /// Save the buffer's pending edits to disk, then proceed.
    /// (Edit-mode prompt only.)
    Save,
    /// Discard the buffer's pending edits (reload from disk), then proceed.
    Discard,
    /// Keep the buffer's pending edits and cancel the agent's operation.
    /// (Overwrite-mode prompt only.)
    Keep,
}

/// Which prompt to show when the agent encounters a dirty buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirtyBufferPromptKind {
    /// The agent wants to apply targeted edits on top of the current
    /// content. Offers Save (persist edits, then edit on top) vs Discard
    /// (revert to disk, then edit).
    Edit,
    /// The agent wants to overwrite the file's entire contents. Offers
    /// Keep (cancel the overwrite to preserve the user's work) vs
    /// Discard (reload from disk and let the agent overwrite).
    Overwrite,
}

/// Prompts the user about how to handle a dirty buffer that the agent
/// wants to edit or overwrite. Returns the chosen action; the caller is
/// responsible for actually performing the corresponding side effect
/// (save / reload / cancel) before continuing.
pub fn authorize_dirty_buffer(
    kind: DirtyBufferPromptKind,
    event_stream: &ToolCallEventStream,
    cx: &mut App,
) -> Task<Result<DirtyBufferDecision>> {
    let (message, options) = match kind {
        DirtyBufferPromptKind::Edit => (
            "This file has unsaved changes. Do you want to save or discard them \
             before the agent continues editing?"
                .to_string(),
            vec![
                acp::PermissionOption::new(
                    acp::PermissionOptionId::new("save"),
                    "Save",
                    acp::PermissionOptionKind::AllowOnce,
                ),
                acp::PermissionOption::new(
                    acp::PermissionOptionId::new("discard"),
                    "Discard",
                    acp::PermissionOptionKind::RejectOnce,
                ),
            ],
        ),
        DirtyBufferPromptKind::Overwrite => (
            "This file has unsaved changes and the agent wants to overwrite it.".to_string(),
            vec![
                acp::PermissionOption::new(
                    acp::PermissionOptionId::new("discard"),
                    "Overwrite",
                    acp::PermissionOptionKind::AllowOnce,
                ),
                acp::PermissionOption::new(
                    acp::PermissionOptionId::new("keep"),
                    "Cancel",
                    acp::PermissionOptionKind::RejectOnce,
                ),
            ],
        ),
    };

    let prompt = event_stream.prompt_for_decision(None, Some(message), options, cx);
    cx.spawn(async move |_cx| {
        let option_id = prompt.await?;
        match option_id.0.as_ref() {
            "save" => Ok(DirtyBufferDecision::Save),
            "discard" => Ok(DirtyBufferDecision::Discard),
            "keep" => Ok(DirtyBufferDecision::Keep),
            other => Err(anyhow!(
                "Unexpected dirty-buffer decision option_id: {other}"
            )),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs::Fs;
    use gpui::TestAppContext;
    use project::{FakeFs, Project};
    use serde_json::json;
    use settings::SettingsStore;
    use util::path;

    fn init_test(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings_store = SettingsStore::test(cx);
            cx.set_global(settings_store);
        });
    }

    async fn worktree_roots(
        project: &Entity<Project>,
        fs: &Arc<dyn Fs>,
        cx: &TestAppContext,
    ) -> Vec<PathBuf> {
        let abs_paths: Vec<Arc<Path>> = project.read_with(cx, |project, cx| {
            project
                .worktrees(cx)
                .map(|wt| wt.read(cx).abs_path())
                .collect()
        });

        let mut roots = Vec::with_capacity(abs_paths.len());
        for p in &abs_paths {
            match fs.canonicalize(p).await {
                Ok(c) => roots.push(c),
                Err(_) => roots.push(p.to_path_buf()),
            }
        }
        roots
    }

    #[gpui::test]
    async fn test_resolve_creatable_global_skill_path_allows_tilde_path(cx: &mut TestAppContext) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        let input_path = agent_skills::global_skills_dir().join("my-skill");
        let expected_path = agent_skills::global_skills_dir().join("my-skill");

        let resolved = resolve_creatable_global_skill_path(&input_path, fs.as_ref())
            .await
            .expect("global skill path should resolve");

        assert_eq!(resolved, expected_path);
    }

    #[gpui::test]
    async fn test_resolve_global_skill_path_allows_tilde_path(cx: &mut TestAppContext) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        let skill_file = agent_skills::global_skills_dir()
            .join("my-skill")
            .join("SKILL.md");
        fs.insert_tree(
            skill_file
                .parent()
                .expect("skill file should have a parent"),
            json!({ "SKILL.md": "---\nname: my-skill\ndescription: test\n---" }),
        )
        .await;

        let input_path = agent_skills::global_skills_dir()
            .join("my-skill")
            .join("SKILL.md");
        let resolved = resolve_global_skill_path(&input_path, fs.as_ref())
            .await
            .expect("global skill file should resolve");

        assert_eq!(resolved, skill_file);
    }

    #[gpui::test]
    async fn test_resolve_global_skill_path_allows_symlinked_skill_dir(cx: &mut TestAppContext) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        let skills_dir = agent_skills::global_skills_dir();
        fs.insert_tree(
            path!("/external/my-skill"),
            json!({
                "SKILL.md": "---\nname: my-skill\ndescription: test\n---",
                "references": { "guide.md": "details" }
            }),
        )
        .await;
        fs.create_dir(&skills_dir)
            .await
            .expect("global skills directory should be created");
        fs.create_symlink(
            &skills_dir.join("my-skill"),
            PathBuf::from(path!("/external/my-skill")),
        )
        .await
        .expect("skill directory should be symlinked");

        let input_path = agent_skills::global_skills_dir()
            .join("my-skill")
            .join("references")
            .join("guide.md");
        let resolved = resolve_global_skill_path(&input_path, fs.as_ref())
            .await
            .expect("symlinked global skill resource should resolve");

        assert_eq!(
            resolved,
            PathBuf::from(path!("/external/my-skill/references/guide.md"))
        );
    }

    #[gpui::test]
    async fn test_resolve_global_skill_path_rejects_escape_from_symlinked_skill_dir(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        let skills_dir = agent_skills::global_skills_dir();
        fs.insert_tree(
            path!("/external/my-skill"),
            json!({
                "SKILL.md": "---\nname: my-skill\ndescription: test\n---",
            }),
        )
        .await;
        fs.insert_tree(path!("/private"), json!({ "secret.txt": "secret" }))
            .await;
        fs.create_symlink(
            &PathBuf::from(path!("/external/my-skill/secret")),
            PathBuf::from(path!("/private")),
        )
        .await
        .expect("nested symlink should be created");
        fs.create_dir(&skills_dir)
            .await
            .expect("global skills directory should be created");
        fs.create_symlink(
            &skills_dir.join("my-skill"),
            PathBuf::from(path!("/external/my-skill")),
        )
        .await
        .expect("skill directory should be symlinked");

        let input_path = agent_skills::global_skills_dir()
            .join("my-skill")
            .join("secret")
            .join("secret.txt");

        assert!(
            resolve_global_skill_path(&input_path, fs.as_ref())
                .await
                .is_none(),
            "nested symlinks inside a symlinked skill must not broaden global skill access",
        );
    }

    #[gpui::test]
    async fn test_resolve_creatable_global_skill_path_rejects_other_home_paths(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        let skills_dir = agent_skills::global_skills_dir();
        let sibling_path = skills_dir.parent().unwrap().join("not-skills");
        let escaped_path = skills_dir.join("..").join("not-skills");

        assert!(
            resolve_creatable_global_skill_path(&sibling_path, fs.as_ref())
                .await
                .is_none()
        );
        assert!(
            resolve_creatable_global_skill_path(&escaped_path, fs.as_ref())
                .await
                .is_none()
        );
    }

    #[gpui::test]
    async fn test_resolve_creatable_global_skill_path_rejects_symlink_escape(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        let skills_dir = agent_skills::global_skills_dir();
        fs.create_dir(&skills_dir)
            .await
            .expect("global skills directory should be created");
        fs.create_dir(path!("/external").as_ref())
            .await
            .expect("external directory should be created");
        fs.create_symlink(&skills_dir.join("link"), PathBuf::from(path!("/external")))
            .await
            .expect("symlink should be created");

        let escaped_path = agent_skills::global_skills_dir()
            .join("link")
            .join("new-dir");

        assert!(
            resolve_creatable_global_skill_path(&escaped_path, fs.as_ref())
                .await
                .is_none()
        );
    }

    #[gpui::test]
    async fn test_global_skill_path_resolvers_reject_absolute_paths_when_skills_dir_is_symlink_to_root(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        fs.create_dir(&agent_skills::global_skills_dir())
            .await
            .expect("global skills directory should be created");
        fs.insert_tree(path!("/tmp"), json!({ "outside.txt": "outside" }))
            .await;

        let skills_dir = agent_skills::global_skills_dir();
        fs.create_symlink(&skills_dir, PathBuf::from(path!("/")))
            .await
            .expect("global skills directory should be symlinked to root");

        let outside_path = PathBuf::from(path!("/tmp/outside.txt"));
        assert!(
            resolve_global_skill_path(&outside_path, fs.as_ref())
                .await
                .is_none(),
            "existing absolute paths outside the lexical global skills tree should not resolve",
        );
        assert!(
            resolve_creatable_global_skill_path(&outside_path, fs.as_ref())
                .await
                .is_none(),
            "creatable absolute paths outside the lexical global skills tree should not resolve",
        );

        let traversed_path = agent_skills::global_skills_dir().join("..").join("outside");
        assert!(
            resolve_creatable_global_skill_path(&traversed_path, fs.as_ref())
                .await
                .is_none(),
            "paths that normalize outside the lexical global skills tree should not resolve",
        );
    }

    #[gpui::test]
    async fn test_global_skill_path_resolvers_reject_absolute_paths_when_skills_dir_is_symlink_to_home(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        fs.create_dir(&agent_skills::global_skills_dir())
            .await
            .expect("global skills directory should be created");
        fs.insert_tree(
            paths::home_dir(),
            json!({
                "outside.txt": "outside",
            }),
        )
        .await;

        let skills_dir = agent_skills::global_skills_dir();
        fs.create_symlink(&skills_dir, paths::home_dir().clone())
            .await
            .expect("global skills directory should be symlinked to home");

        let outside_path = paths::home_dir().join("outside.txt");
        assert!(
            resolve_global_skill_path(&outside_path, fs.as_ref())
                .await
                .is_none(),
            "existing absolute paths outside the lexical global skills tree should not resolve",
        );
        assert!(
            resolve_creatable_global_skill_path(&outside_path, fs.as_ref())
                .await
                .is_none(),
            "creatable absolute paths outside the lexical global skills tree should not resolve",
        );
    }

    #[gpui::test]
    async fn test_resolve_project_path_safe_for_normal_files(cx: &mut TestAppContext) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/root/project"),
            json!({
                "src": {
                    "main.rs": "fn main() {}",
                    "lib.rs": "pub fn hello() {}"
                },
                "README.md": "# Project"
            }),
        )
        .await;

        let project = Project::test(fs.clone(), [path!("/root/project").as_ref()], cx).await;
        cx.run_until_parked();
        let fs_arc: Arc<dyn Fs> = fs;
        let roots = worktree_roots(&project, &fs_arc, cx).await;

        cx.read(|cx| {
            let project = project.read(cx);

            let resolved = resolve_project_path(project, "project/src/main.rs", &roots, cx)
                .expect("should resolve normal file");
            assert!(
                matches!(resolved, ResolvedProjectPath::Safe(_)),
                "normal file should be Safe, got: {:?}",
                resolved
            );

            let resolved = resolve_project_path(project, "project/README.md", &roots, cx)
                .expect("should resolve readme");
            assert!(
                matches!(resolved, ResolvedProjectPath::Safe(_)),
                "readme should be Safe, got: {:?}",
                resolved
            );
        });
    }

    #[gpui::test]
    async fn test_kask_artifacts_path_resolvers_allow_skill_artifacts_and_gate_mcp_writes(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        let artifacts_dir = kask_artifacts_dir();
        let skill_run_file = artifacts_dir
            .join("skills")
            .join("prompt-enhance")
            .join("2026-11-18-run")
            .join("review-state.json");
        let mcp_file = artifacts_dir
            .join("corpus-mcp")
            .join("cache")
            .join("doc.txt");

        fs.insert_tree(
            skill_run_file.parent().unwrap(),
            json!({ "review-state.json": "{}" }),
        )
        .await;
        fs.insert_tree(mcp_file.parent().unwrap(), json!({ "doc.txt": "cached" }))
            .await;

        assert_eq!(
            resolve_kask_artifacts_path(&skill_run_file, fs.as_ref()).await,
            Some(skill_run_file.clone())
        );
        assert_eq!(
            resolve_kask_artifacts_path(&mcp_file, fs.as_ref()).await,
            Some(mcp_file.clone())
        );

        assert_eq!(
            resolve_creatable_kask_artifacts_descendant_path(&skill_run_file, fs.as_ref()).await,
            Some(skill_run_file.clone())
        );
        assert!(
            resolve_creatable_kask_artifacts_path(&mcp_file, fs.as_ref())
                .await
                .is_none()
        );
        assert_eq!(
            detect_mcp_owned_kask_artifacts_path(&mcp_file, fs.as_ref()).await,
            Some("corpus".to_string())
        );

        fs.create_symlink(
            &artifacts_dir.join("skills").join("sneaky-link"),
            artifacts_dir.join("corpus-mcp"),
        )
        .await
        .expect("intra-artifacts symlink should be created");
        let sneaky_target = artifacts_dir
            .join("skills")
            .join("sneaky-link")
            .join("cache")
            .join("injected.txt");
        assert!(
            resolve_creatable_kask_artifacts_path(&sneaky_target, fs.as_ref())
                .await
                .is_none()
        );
        assert_eq!(
            detect_mcp_owned_kask_artifacts_path(&sneaky_target, fs.as_ref()).await,
            Some("corpus".to_string())
        );

        fs.insert_tree(path!("/outside"), json!({ "secret.txt": "secret" }))
            .await;
        fs.create_symlink(
            &artifacts_dir.join("escape"),
            PathBuf::from(path!("/outside")),
        )
        .await
        .expect("escape symlink should be created");
        assert!(
            resolve_kask_artifacts_path(
                &artifacts_dir.join("escape").join("secret.txt"),
                fs.as_ref()
            )
            .await
            .is_none()
        );
        assert!(
            resolve_creatable_kask_artifacts_path(
                &artifacts_dir.join("escape").join("new.txt"),
                fs.as_ref()
            )
            .await
            .is_none()
        );
    }

    #[gpui::test]
    async fn test_resolve_project_path_detects_symlink_escape(cx: &mut TestAppContext) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/root"),
            json!({
                "project": {
                    "src": {
                        "main.rs": "fn main() {}"
                    }
                },
                "external": {
                    "secret.txt": "top secret"
                }
            }),
        )
        .await;

        fs.create_symlink(path!("/root/project/link").as_ref(), "../external".into())
            .await
            .expect("should create symlink");

        let project = Project::test(fs.clone(), [path!("/root/project").as_ref()], cx).await;
        cx.run_until_parked();
        let fs_arc: Arc<dyn Fs> = fs;
        let roots = worktree_roots(&project, &fs_arc, cx).await;

        cx.read(|cx| {
            let project = project.read(cx);

            let resolved = resolve_project_path(project, "project/link", &roots, cx)
                .expect("should resolve symlink path");
            match &resolved {
                ResolvedProjectPath::SymlinkEscape {
                    canonical_target, ..
                } => {
                    assert_eq!(
                        canonical_target,
                        Path::new(path!("/root/external")),
                        "canonical target should point to external directory"
                    );
                }
                ResolvedProjectPath::Safe(_) => {
                    panic!("symlink escaping project should be detected as SymlinkEscape");
                }
            }
        });
    }

    #[gpui::test]
    async fn test_resolve_project_path_allows_intra_project_symlinks(cx: &mut TestAppContext) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/root/project"),
            json!({
                "real_dir": {
                    "file.txt": "hello"
                }
            }),
        )
        .await;

        fs.create_symlink(path!("/root/project/link_dir").as_ref(), "real_dir".into())
            .await
            .expect("should create symlink");

        let project = Project::test(fs.clone(), [path!("/root/project").as_ref()], cx).await;
        cx.run_until_parked();
        let fs_arc: Arc<dyn Fs> = fs;
        let roots = worktree_roots(&project, &fs_arc, cx).await;

        cx.read(|cx| {
            let project = project.read(cx);

            let resolved = resolve_project_path(project, "project/link_dir", &roots, cx)
                .expect("should resolve intra-project symlink");
            assert!(
                matches!(resolved, ResolvedProjectPath::Safe(_)),
                "intra-project symlink should be Safe, got: {:?}",
                resolved
            );
        });
    }

    #[gpui::test]
    async fn test_resolve_project_path_missing_child_under_external_symlink(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/root"),
            json!({
                "project": {},
                "external": {
                    "existing.txt": "hello"
                }
            }),
        )
        .await;

        fs.create_symlink(path!("/root/project/link").as_ref(), "../external".into())
            .await
            .expect("should create symlink");

        let project = Project::test(fs.clone(), [path!("/root/project").as_ref()], cx).await;
        cx.run_until_parked();
        let fs_arc: Arc<dyn Fs> = fs;
        let roots = worktree_roots(&project, &fs_arc, cx).await;

        cx.read(|cx| {
            let project = project.read(cx);

            let resolved = resolve_project_path(project, "project/link/new_dir", &roots, cx)
                .expect("should resolve missing child path under symlink");
            match resolved {
                ResolvedProjectPath::SymlinkEscape {
                    canonical_target, ..
                } => {
                    assert_eq!(
                        canonical_target,
                        Path::new(path!("/root/external/new_dir")),
                        "missing child path should resolve to escaped canonical target",
                    );
                }
                ResolvedProjectPath::Safe(_) => {
                    panic!("missing child under external symlink should be SymlinkEscape");
                }
            }
        });
    }

    #[test]
    fn test_resolve_project_path_fails_closed_on_external_without_canonical_path() {
        let roots = vec![PathBuf::from(path!("/root/project"))];
        let project_path = ProjectPath {
            worktree_id: project::WorktreeId::from_usize(1),
            path: RelPath::new(
                Path::new("dir/ext_link/child.txt"),
                util::paths::PathStyle::Unix,
            )
            .unwrap()
            .into(),
        };

        // External ancestor with canonical_path = None under a non-external parent must fail closed.
        let err = resolve_project_path_from_entries(
            project_path.clone(),
            Path::new("project/dir/ext_link/child.txt"),
            &roots,
            |rel| match rel.as_unix_str() {
                "dir/ext_link" => Some((true, None)),
                "dir" => Some((false, None)),
                _ => None,
            },
        )
        .expect_err("external ancestor without canonical_path must fail closed, not return Safe");
        assert!(
            err.to_string().contains("marked external"),
            "unexpected error: {err}"
        );

        // External descendant without canonical_path whose external parent HAS canonical_path
        // must still resolve to SymlinkEscape.
        let outside = PathBuf::from(path!("/root/outside"));
        let escaped = resolve_project_path_from_entries(
            project_path,
            Path::new("project/dir/ext_link/child.txt"),
            &roots,
            |rel| match rel.as_unix_str() {
                "dir/ext_link/child.txt" => Some((true, None)),
                "dir/ext_link" => Some((true, Some(outside.as_path()))),
                "dir" => Some((false, None)),
                _ => None,
            },
        )
        .expect("external descendant with canonical parent should resolve");
        assert!(
            matches!(escaped, ResolvedProjectPath::SymlinkEscape { .. }),
            "expected SymlinkEscape, got: {escaped:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_file_write_target_key_resolves_symlink_aliases() {
        let dir = tempfile::tempdir().expect("temp dir");
        let real_dir = dir.path().join("real");
        std::fs::create_dir_all(&real_dir).unwrap();
        let alias_dir = dir.path().join("alias");
        std::os::unix::fs::symlink(&real_dir, &alias_dir).unwrap();

        let real_target = real_dir.join("new_file.txt");
        let alias_target = alias_dir.join("new_file.txt");
        assert_eq!(
            file_write_target_key(&real_target),
            file_write_target_key(&alias_target),
            "symlink alias must map to the same DenialLedger quarantine key"
        );
    }

    #[gpui::test]
    async fn test_resolve_project_path_allows_cross_worktree_symlinks(cx: &mut TestAppContext) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/root"),
            json!({
                "worktree_one": {},
                "worktree_two": {
                    "shared_dir": {
                        "file.txt": "hello"
                    }
                }
            }),
        )
        .await;

        fs.create_symlink(
            path!("/root/worktree_one/link_to_worktree_two").as_ref(),
            PathBuf::from("../worktree_two/shared_dir"),
        )
        .await
        .expect("should create symlink");

        let project = Project::test(
            fs.clone(),
            [
                path!("/root/worktree_one").as_ref(),
                path!("/root/worktree_two").as_ref(),
            ],
            cx,
        )
        .await;
        cx.run_until_parked();
        let fs_arc: Arc<dyn Fs> = fs;
        let roots = worktree_roots(&project, &fs_arc, cx).await;

        cx.read(|cx| {
            let project = project.read(cx);

            let resolved =
                resolve_project_path(project, "worktree_one/link_to_worktree_two", &roots, cx)
                    .expect("should resolve cross-worktree symlink");
            assert!(
                matches!(resolved, ResolvedProjectPath::Safe(_)),
                "cross-worktree symlink should be Safe, got: {:?}",
                resolved
            );
        });
    }

    #[gpui::test]
    async fn test_resolve_project_path_missing_child_under_cross_worktree_symlink(
        cx: &mut TestAppContext,
    ) {
        init_test(cx);

        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            path!("/root"),
            json!({
                "worktree_one": {},
                "worktree_two": {
                    "shared_dir": {}
                }
            }),
        )
        .await;

        fs.create_symlink(
            path!("/root/worktree_one/link_to_worktree_two").as_ref(),
            PathBuf::from("../worktree_two/shared_dir"),
        )
        .await
        .expect("should create symlink");

        let project = Project::test(
            fs.clone(),
            [
                path!("/root/worktree_one").as_ref(),
                path!("/root/worktree_two").as_ref(),
            ],
            cx,
        )
        .await;
        cx.run_until_parked();
        let fs_arc: Arc<dyn Fs> = fs;
        let roots = worktree_roots(&project, &fs_arc, cx).await;

        cx.read(|cx| {
            let project = project.read(cx);

            let resolved = resolve_project_path(
                project,
                "worktree_one/link_to_worktree_two/new_dir",
                &roots,
                cx,
            )
            .expect("should resolve missing child under cross-worktree symlink");
            assert!(
                matches!(resolved, ResolvedProjectPath::Safe(_)),
                "missing child under cross-worktree symlink should be Safe, got: {:?}",
                resolved
            );
        });
    }

    #[test]
    fn test_ifc_file_write_sink_observe_enforce_sensitivity_and_denial_lockout() {
        use std::cell::RefCell;
        use std::rc::Rc;

        use hkask_types::ifc::{
            DenialLedger, IfcCallContext, IfcEnforcedVerdict, SensitiveSink, SensitivityLabel,
            SinkRolloutConfig, SinkRolloutMode, TaintSource, TurnTaint,
        };

        let target = Path::new("/external/exfil.txt");
        let ledger = Rc::new(RefCell::new(DenialLedger::default()));

        let mut tainted_turn = TurnTaint::default();
        tainted_turn.add_source(TaintSource::fetched_document("fetch"));
        let tainted_ctx = IfcCallContext {
            enabled: true,
            thread_id: "t1".into(),
            turn_id: "turn-1".into(),
            taint: tainted_turn,
            sensitivity: SensitivityLabel::Public,
        };

        // 1. Default Observe rollout logs only and never escalates.
        let (mut stream, _rx) = ToolCallEventStream::test();
        stream.set_ifc_context(Some(tainted_ctx));
        stream.set_ifc_enforcement(Some(crate::thread::IfcPermissionHandle {
            sensitivity: SensitivityLabel::Public,
            rollout: SinkRolloutConfig::default(),
            denial_ledger: ledger.clone(),
        }));
        assert_eq!(
            evaluate_file_write_sink("write_file", target, &stream),
            IfcEnforcedVerdict::LogOnly
        );

        // 2. Enforce on FileWriteOutsideRoots escalates tainted external writes
        //    to RequireApproval, and clean sessions reading `.env` (2D sensitivity)
        //    also escalate while `.env.example` stays Allow.
        let enforce_rollout = SinkRolloutConfig::default().with_mode(
            SensitiveSink::FileWriteOutsideRoots,
            SinkRolloutMode::Enforce,
        );
        stream.set_ifc_enforcement(Some(crate::thread::IfcPermissionHandle {
            sensitivity: SensitivityLabel::Public,
            rollout: enforce_rollout.clone(),
            denial_ledger: ledger.clone(),
        }));
        let verdict = evaluate_file_write_sink("write_file", target, &stream);
        assert_eq!(verdict, IfcEnforcedVerdict::RequireApproval);

        let clean_ctx = IfcCallContext {
            enabled: true,
            thread_id: "t1".into(),
            turn_id: "turn-2".into(),
            taint: TurnTaint::default(),
            sensitivity: SensitivityLabel::Public,
        };
        stream.set_ifc_context(Some(clean_ctx));
        stream.set_ifc_enforcement(Some(crate::thread::IfcPermissionHandle {
            sensitivity: SensitivityLabel::for_path(Path::new("/ws/.env")),
            rollout: enforce_rollout.clone(),
            denial_ledger: ledger.clone(),
        }));
        assert_eq!(
            evaluate_file_write_sink("write_file", Path::new("/external/secret.txt"), &stream),
            IfcEnforcedVerdict::RequireApproval
        );

        stream.set_ifc_enforcement(Some(crate::thread::IfcPermissionHandle {
            sensitivity: SensitivityLabel::for_path(Path::new("/ws/.env.example")),
            rollout: enforce_rollout,
            denial_ledger: ledger,
        }));
        assert_eq!(
            evaluate_file_write_sink("write_file", Path::new("/external/public.txt"), &stream),
            IfcEnforcedVerdict::Allow
        );

        // 3. Operator denial quarantines the canonical target across retries
        //    (even under clean public context) and 3 consecutive hard denials
        //    trip a real `Deny` lockout.
        let denied: Result<()> = Err(anyhow!("user denied"));
        record_file_write_ifc_outcome(target, verdict, &stream, &denied);
        assert_eq!(
            evaluate_file_write_sink("write_file", target, &stream),
            IfcEnforcedVerdict::RequireApproval,
            "quarantined target must escalate even on a clean public retry"
        );
        assert_eq!(
            evaluate_file_write_sink(
                "write_file",
                Path::new("/external/sub/../exfil.txt"),
                &stream
            ),
            IfcEnforcedVerdict::RequireApproval,
            "lexical path variants must hit the same normalized quarantine key"
        );

        record_file_write_ifc_outcome(
            Path::new("/external/retry-2.txt"),
            IfcEnforcedVerdict::RequireApproval,
            &stream,
            &denied,
        );
        record_file_write_ifc_outcome(
            Path::new("/external/retry-3.txt"),
            IfcEnforcedVerdict::RequireApproval,
            &stream,
            &denied,
        );
        assert_eq!(
            evaluate_file_write_sink("write_file", Path::new("/external/other.txt"), &stream),
            IfcEnforcedVerdict::Deny,
            "3 consecutive hard denials must hard-block subsequent external writes"
        );
    }
}
