mod global_skill_paths;

use anyhow::{Context as _, Result, anyhow};
use collections::HashMap;
use const_format::{concatcp, formatcp};
use fs::{Fs, RemoveOptions};
use futures::{StreamExt, lock::Mutex};
pub use global_skill_paths::*;
use gpui::{App, EntityId, Global, SharedString};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use url::Url;
use util::paths::component_matches_ignore_ascii_case;

/// First segment of the project-local skills directory path: `.agents`.
/// Used only for project-local skills (`.agents/skills/` inside a worktree).
/// Global skills use `{kask_data_dir}/skills/` (D28 — Standardized Artifact Storage).
pub const AGENTS_DIR_NAME: &str = ".agents";

/// Second segment of the skills directory path: `skills`.
pub const SKILLS_DIR_NAME: &str = "skills";

/// Canonical identity of the operator/Curator review skill.
pub const GEMBA_WALK_SKILL_NAME: &str = "gemba-walk";
/// Retired identity accepted only as a migration alias.
pub const LEGACY_ALGEDONIC_REVIEW_SKILL_NAME: &str = "algedonic-review";

/// Resolve a retired skill identity to its canonical replacement.
pub fn canonical_skill_name(name: &str) -> &str {
    if name == LEGACY_ALGEDONIC_REVIEW_SKILL_NAME {
        GEMBA_WALK_SKILL_NAME
    } else {
        name
    }
}

/// Returns `true` if the given skill name is a core skill.
///
/// The canonical list ([`CORE_SKILL_NAMES`]) is generated at build time by
/// `build.rs` from the shipped SKILL.md frontmatter (`core: true`) — the
/// frontmatter is the single source of truth; the constant is derived, not
/// hand-maintained. Core skills are always-on, re-seeded on every startup
/// (overwriting user edits), locked against editing, and undisableable;
/// they cannot be shadowed by project-local skills of the same name.
///
/// Consumed by:
/// - `seed_shipped_skills` — to decide whether to overwrite or seed-once.
/// - `apply_skill_overrides` — to enforce unshadowability.
/// - `skill_tool` — to skip the authorization prompt.
/// - `settings_ui::skills_setup` — to render core skills with a distinct
///   visual treatment and hide edit/delete controls.
///
/// A skill is core if it meets ALL of:
/// 1. System-critical: the skill system, agent loop, curator, or an MCP
///    server/panel depends on it being present and unmodified.
/// 2. Called autonomously by code, or hard-delegated to by another core
///    skill, or named in the Curator's static context as an anchored
///    methodology.
/// 3. All delegation targets (hard or optional) of a core skill must also
///    be core — an editable delegate is a backdoor around consent/trust.
pub fn is_core_skill(name: &str) -> bool {
    CORE_SKILL_NAMES.contains(&name)
}

/// Returns `true` if the name belongs to a shipped core skill or is the
/// retired review-skill alias reserved for migration. The skill creator
/// refuses such names on save. A project file with that name and `core: true`
/// is rejected at load time; one without core status may still be explicitly
/// invoked by its project scope, but cannot win the model catalog or an
/// unqualified slash command over the shipped core skill.
pub fn is_reserved_skill_name(name: &str) -> bool {
    is_core_skill(name) || name == LEGACY_ALGEDONIC_REVIEW_SKILL_NAME
}

/// User-facing display form of the global skills directory path.
///
/// zed-kask: D28 — global skills live under the kask data root
/// (`~/.local/share/zed-kask/skills/`), not the app data root.
#[cfg(target_os = "windows")]
pub const GLOBAL_SKILLS_DIR_DISPLAY: &str = r"%LOCALAPPDATA%\zed-kask\skills";
#[cfg(not(target_os = "windows"))]
pub const GLOBAL_SKILLS_DIR_DISPLAY: &str = "~/.local/share/zed-kask/skills";
/// Opaque identifier for the project scope a skill was loaded from.
///
/// `agent_skills` is a leaf crate and intentionally does not depend on
/// `worktree`. Callers (e.g. the `agent` crate) construct these from
/// `worktree::WorktreeId::to_usize()` and recover the original ID via
/// `worktree::WorktreeId::from_usize()` when needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SkillScopeId(pub usize);

/// Cap on concurrent filesystem operations during skill discovery and loading.
/// Without this bound, a `.agents/skills` directory containing thousands of
/// entries would fan out an equally large number of concurrent OS-level I/O
/// operations, potentially exhausting file descriptors or stalling the app.
const SKILL_IO_CONCURRENCY: usize = 16;

/// Maximum size for a single SKILL.md file (100KB)
pub const MAX_SKILL_FILE_SIZE: usize = 100 * 1024;

/// Maximum total size for skill descriptions in system prompt (50KB)
pub const MAX_SKILL_DESCRIPTIONS_SIZE: usize = 50 * 1024;

/// The name of the skill definition file
pub const SKILL_FILE_NAME: &str = "SKILL.md";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SkillLoadWarning {
    DescriptionTooLong { actual_len: usize, max_len: usize },
}

impl SkillLoadWarning {
    pub fn message(&self) -> String {
        match self {
            Self::DescriptionTooLong {
                actual_len,
                max_len,
            } => format!(
                "Skill description is {actual_len} characters, exceeding the {max_len}-character limit. The skill was loaded, but long descriptions may consume more model-context tokens."
            ),
        }
    }

    pub fn to_proto(&self) -> proto::GlobalSkillLoadWarning {
        use proto::global_skill_load_warning::{DescriptionTooLong, Variant};

        let variant = match self {
            Self::DescriptionTooLong {
                actual_len,
                max_len,
            } => Variant::DescriptionTooLong(DescriptionTooLong {
                actual_len: *actual_len as u64,
                max_len: *max_len as u64,
            }),
        };
        proto::GlobalSkillLoadWarning {
            variant: Some(variant),
        }
    }

    /// Returns `None` for a warning this version doesn't know about.
    pub fn from_proto(warning: proto::GlobalSkillLoadWarning) -> Option<Self> {
        use proto::global_skill_load_warning::Variant;

        match warning.variant? {
            Variant::DescriptionTooLong(warning) => Some(Self::DescriptionTooLong {
                actual_len: warning.actual_len as usize,
                max_len: warning.max_len as usize,
            }),
        }
    }
}

/// Represents a loaded skill with all its metadata and content.
#[derive(Debug, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub source: SkillSource,
    /// Absolute path to the skill directory
    pub directory_path: PathBuf,
    /// Absolute path to the SKILL.md file
    pub skill_file_path: PathBuf,
    /// Non-fatal issues found while loading this skill.
    pub load_warnings: Vec<SkillLoadWarning>,
    /// When `true`, this skill is hidden from the model's catalog and the
    /// `skill` tool refuses to load it. The user can still invoke it as a
    /// slash command.
    pub disable_model_invocation: bool,
    /// Skill names this skill depends on. Checked at invocation time so the
    /// user gets a clear error before tokens are spent on a cascade that
    /// will fail mid-execution.
    pub dependencies: Vec<String>,
    /// When `true`, this skill is a core skill: always-on, re-seeded on every
    /// startup, locked against editing, undisableable, and unshadowable.
    /// See `SkillMetadata::core` for the full contract.
    pub core: bool,
    /// Purpose classification for discovery (`user` | `platform` |
    /// `curator`) — see `SkillMetadata::audience`. Labels purpose only;
    /// availability is unchanged.
    pub audience: Option<String>,
}

impl Skill {
    pub fn to_proto(&self) -> proto::GlobalSkill {
        debug_assert!(
            self.source == SkillSource::Global,
            "only global skills are sent over the wire"
        );
        proto::GlobalSkill {
            name: self.name.clone(),
            description: self.description.clone(),
            skill_file_path: self.skill_file_path.to_string_lossy().into_owned(),
            directory_path: self.directory_path.to_string_lossy().into_owned(),
            disable_model_invocation: self.disable_model_invocation,
            load_warnings: self
                .load_warnings
                .iter()
                .map(SkillLoadWarning::to_proto)
                .collect(),
        }
    }

    /// Only global skills are sent over the wire.
    pub fn from_proto(skill: proto::GlobalSkill) -> Self {
        Self {
            name: skill.name,
            description: skill.description,
            source: SkillSource::Global,
            directory_path: PathBuf::from(skill.directory_path),
            skill_file_path: PathBuf::from(skill.skill_file_path),
            load_warnings: skill
                .load_warnings
                .into_iter()
                .filter_map(SkillLoadWarning::from_proto)
                .collect(),
            disable_model_invocation: skill.disable_model_invocation,
            dependencies: Vec::new(),
            core: false,
            audience: None,
        }
    }
}

/// Indicates where a skill was loaded from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillSource {
    /// From the global skills directory (zed-kask D28: `{kask_data_dir}/skills/`).
    Global,
    /// From {project}/.agents/skills/
    ProjectLocal {
        worktree_id: SkillScopeId,
        worktree_root_name: Arc<str>,
    },
}

impl SkillSource {
    /// Precedence for resolving same-named skills. Higher values shadow
    /// lower ones: `ProjectLocal` > `Global`. Two sources returning equal
    /// precedence (e.g. two project-local skills from different worktrees)
    /// leave the winner up to the caller, which by convention keeps the
    /// first one in iteration order.
    ///
    /// Adding a new `SkillSource` variant should be a one-line change
    /// here — every consumer routes through this method so the hierarchy
    /// stays in sync.
    pub fn precedence(&self) -> u8 {
        match self {
            Self::Global => 2,
            Self::ProjectLocal { .. } => 3,
        }
    }

    /// Scope prefix used in the `/<prefix>:<name>` slash-command
    /// syntax that the autocomplete popup inserts. Global skills use
    /// an empty prefix (so the inserted text is `/:<name>`), and
    /// project-local skills use their worktree root name (so the
    /// inserted text is `/<worktree>:<name>`.
    ///
    /// Using an empty prefix for globals rather than a literal
    /// `global` means a worktree literally named `global` is no
    /// longer ambiguous with the global source: the global skill is
    /// invoked as `/:<name>`, and the worktree's skill is invoked as
    /// `/global:<name>`. The two grammars never collide on the
    /// inserted text.
    /// Human-readable label for this source, used in the UI to
    /// distinguish skills from different origins.
    pub fn display_label(&self) -> &str {
        match self {
            Self::Global => "global",
            Self::ProjectLocal {
                worktree_root_name, ..
            } => worktree_root_name.as_ref(),
        }
    }

    pub fn scope_prefix(&self) -> &str {
        match self {
            Self::Global => "",
            Self::ProjectLocal {
                worktree_root_name, ..
            } => worktree_root_name.as_ref(),
        }
    }

    /// Whether this source matches the given scope qualifier from a
    /// `/<scope>:<name>` slash command. The empty scope is reserved
    /// for global skills; non-empty scopes match a project-local
    /// skill whose worktree root name equals the scope.
    ///
    /// Hand-typed `/global:<name>` is NOT treated as an alias for
    /// `/:<name>`. It looks for a project-local skill from a worktree
    /// named `global` and fails if none exists. The popup always
    /// inserts the unambiguous form (`/:<name>` for globals), so this
    /// strictness only affects users typing by memory.
    pub fn matches_scope(&self, scope: &str) -> bool {
        match self {
            Self::Global => scope.is_empty(),
            Self::ProjectLocal {
                worktree_root_name, ..
            } => !scope.is_empty() && worktree_root_name.as_ref() == scope,
        }
    }
}

/// App-wide index of loaded skills, populated by NativeAgent and read
/// by any UI that needs to display the skill list (e.g. Settings UI).
#[derive(Default, Clone)]
pub struct SkillIndex {
    /// From this machine's `~/.agents/skills`.
    pub global_skills: Vec<Skill>,
    /// From each remote project's machine, keyed by the project's entity id.
    pub remote_global_skills: HashMap<EntityId, Vec<Skill>>,
    pub project_skills: Vec<ProjectSkillGroup>,
    agent_published: bool,
    startup_published: bool,
}

impl SkillIndex {
    /// The agent's disk refresh is authoritative over an older startup snapshot.
    pub fn from_agent(global_skills: Vec<Skill>, project_skills: Vec<ProjectSkillGroup>) -> Self {
        Self {
            global_skills,
            remote_global_skills: Default::default(),
            project_skills,
            agent_published: true,
            startup_published: false,
        }
    }

    /// Record that the agent has published its authoritative refresh.
    pub fn mark_agent_published(&mut self) {
        self.agent_published = true;
        self.startup_published = false;
    }

    /// Whether the latest publication came from startup rather than a project scan.
    pub fn is_startup_publication(&self) -> bool {
        self.startup_published
    }

    /// expect: Startup may publish shipped globals for Settings without erasing
    /// skills the agent has already discovered for a project.
    /// [P5] Motivating: one disk-backed catalog wins over an older startup snapshot.
    /// pre: startup has finished loading the seeded global directory.
    /// post: an agent-published catalog retains its entries and project groups
    /// and gains missing shipped non-core skills. Core entries require verified
    /// reseed provenance before they can replace or extend a partial catalog.
    /// None means no publication is needed.
    fn with_startup_globals(
        mut self,
        global_skills: Vec<Skill>,
        verified_core: &HashSet<String>,
    ) -> Option<Self> {
        if self.agent_published && !self.global_skills.is_empty() {
            let mut changed = false;
            for skill in global_skills {
                if verified_core.contains(&skill.name) && skill.core {
                    if let Some(existing) = self
                        .global_skills
                        .iter_mut()
                        .find(|present| present.name == skill.name)
                    {
                        *existing = skill;
                    } else {
                        self.global_skills.push(skill);
                    }
                    changed = true;
                } else if !is_core_skill(&skill.name)
                    && is_shipped_skill(&skill.name)
                    && !self
                        .global_skills
                        .iter()
                        .any(|present| present.name == skill.name)
                {
                    self.global_skills.push(skill);
                    changed = true;
                }
            }
            if !changed {
                return None;
            }
            self.global_skills
                .sort_by(|left, right| left.skill_file_path.cmp(&right.skill_file_path));
        } else {
            self.global_skills = global_skills;
        }
        self.startup_published = true;
        Some(self)
    }

    /// Publish startup globals against the index current after disk I/O.
    /// Only cores whose source bytes were verified may extend an agent catalog.
    pub fn publish_verified_globals(
        global_skills: Vec<Skill>,
        verified_core: &HashSet<String>,
        cx: &mut App,
    ) {
        let current = cx.try_global::<Self>().cloned().unwrap_or_default();
        let trusted_globals = global_skills
            .into_iter()
            .filter(|skill| !skill.core || verified_core.contains(&skill.name))
            .collect();
        if let Some(index) = current.with_startup_globals(trusted_globals, verified_core) {
            cx.set_global(index);
        }
    }

    /// Publish without a provenance receipt (e.g. caller tests without disk I/O).
    pub fn publish_seeded_globals(global_skills: Vec<Skill>, cx: &mut App) {
        Self::publish_verified_globals(global_skills, &HashSet::new(), cx);
    }
}

#[derive(Clone)]
pub struct ProjectSkillGroup {
    pub worktree_id: SkillScopeId,
    pub worktree_root_name: SharedString,
    pub skills: Vec<Skill>,
}

impl Global for SkillIndex {}

/// Rescan skill agent skill directories when skills are created or modified via UI
pub struct SkillsUpdatedHook(pub Rc<dyn Fn(&mut App)>);

impl Global for SkillsUpdatedHook {}

/// Just the frontmatter, used for parsing
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillMetadata {
    pub name: String,
    pub description: String,
    #[serde(default, rename = "disable-model-invocation")]
    pub disable_model_invocation: bool,
    /// Skill names this skill depends on. At invocation time, the skill tool
    /// checks that all dependencies are installed and returns a clear error
    /// before running the cascade (saves tokens by failing fast).
    /// Dependencies are skill names (not IDs) — e.g. `deep-module`, not
    /// `alice/deep-module`. Any installed skill of that name satisfies the
    /// dependency, regardless of source.
    #[serde(default)]
    pub dependencies: Vec<String>,
    /// When `true`, this is a core skill: always-on, re-seeded on every
    /// startup (overwriting user edits), locked against editing, and
    /// undisableable. Only global skills with a registered core name may
    /// declare this status; project-local claims fail during loading. Core
    /// skills cannot be shadowed by project-local skills of the same name.
    #[serde(default)]
    pub core: bool,
    /// Purpose classification for discovery: `user`, `platform`, or
    /// `curator`. Labels who a skill serves WITHOUT gating availability —
    /// every skill ships to every install and every user (P5.1, unchanged).
    /// `user` marks capabilities a zed-kask user invokes for their own work;
    /// `platform` marks machinery that develops or maintains zed-kask itself
    /// (skill-system meta, agent disciplines, fork-codebase audits);
    /// `curator` marks the Curator role's own methods and governance.
    /// Not the removed `visibility` field: visibility gated who could see a
    /// skill; audience only classifies purpose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<String>,
}

/// Minimal skill info for system prompt.
///
/// `Serialize` is required for handlebars rendering of the system prompt
/// template (see `ProjectContext` in `prompt_store`). `PartialEq, Eq` lets
/// the agent compare freshly-built `ProjectContext`s and skip pushing an
/// unchanged value through the project_context entity (which would
/// otherwise look like a system-prompt change to the model and invalidate
/// the API's prompt cache).
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
pub struct SkillSummary {
    pub name: String,
    pub description: String,
    /// Absolute path to the SKILL.md file, so the model can resolve
    /// references relative to the skill's directory when reading bundled
    /// resources.
    pub location: String,
}

impl From<&Skill> for SkillSummary {
    fn from(skill: &Skill) -> Self {
        Self {
            name: skill.name.clone(),
            description: skill.description.clone(),
            location: skill.skill_file_path.to_string_lossy().into_owned(),
        }
    }
}

/// Error that occurred while loading a skill
#[derive(Debug, Clone)]
pub struct SkillLoadError {
    pub path: PathBuf,
    pub message: String,
}

impl std::fmt::Display for SkillLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.message)
    }
}

impl std::error::Error for SkillLoadError {}

impl SkillLoadError {
    pub fn to_proto(&self) -> proto::GlobalSkillLoadError {
        proto::GlobalSkillLoadError {
            path: self.path.to_string_lossy().into_owned(),
            message: self.message.clone(),
        }
    }

    pub fn from_proto(error: proto::GlobalSkillLoadError) -> Self {
        Self {
            path: PathBuf::from(error.path),
            message: error.message,
        }
    }
}

/// Parse the frontmatter of a SKILL.md file into a `Skill` struct.
///
/// The file must have YAML frontmatter between `---` delimiters containing
/// `name` and `description` fields. The body (everything after the closing
/// `---`) is intentionally NOT returned — it's read on demand via
/// `read_skill_body` when the skill is actually being materialized for the
/// model, so we don't pay N × body-size in memory for N skills.
///
/// `content` only needs to contain bytes up through the closing `---`; any
/// trailing body bytes are ignored.
pub fn parse_skill_frontmatter(
    skill_file_path: &Path,
    content: &str,
    source: SkillSource,
) -> Result<Skill> {
    let (metadata, _body, load_warnings) = parse_skill_file_content_for_loading(content)?;
    if metadata.name == LEGACY_ALGEDONIC_REVIEW_SKILL_NAME {
        anyhow::bail!(
            "skill '{}' is a retired migration alias; use '{}' instead",
            LEGACY_ALGEDONIC_REVIEW_SKILL_NAME,
            GEMBA_WALK_SKILL_NAME
        );
    }
    if metadata.core && matches!(source, SkillSource::ProjectLocal { .. }) {
        anyhow::bail!(
            "project-local skill '{}' cannot declare `core: true`; core status is reserved for shipped global skills",
            metadata.name
        );
    }

    let directory_path = skill_file_path
        .parent()
        .context("SKILL.md file has no parent directory")?
        .to_path_buf();

    Ok(Skill {
        name: metadata.name,
        description: metadata.description,
        source,
        directory_path,
        skill_file_path: skill_file_path.to_path_buf(),
        load_warnings,
        disable_model_invocation: metadata.disable_model_invocation,
        dependencies: metadata.dependencies,
        core: metadata.core,
        audience: metadata.audience,
    })
}

/// Extract the YAML frontmatter and body from a SKILL.md file without
/// validating the metadata fields.
pub fn extract_skill_frontmatter(content: &str) -> Result<(SkillMetadata, &str)> {
    if content.len() > MAX_SKILL_FILE_SIZE {
        anyhow::bail!(
            "SKILL.md file exceeds maximum size of {}KB",
            MAX_SKILL_FILE_SIZE / 1024
        );
    }

    extract_frontmatter(content)
}

/// Parse and validate the YAML frontmatter and body from a SKILL.md file.
pub fn parse_skill_file_content(content: &str) -> Result<(SkillMetadata, &str)> {
    let (metadata, body) = extract_skill_frontmatter(content)?;

    validate_name(&metadata.name).map_err(anyhow::Error::msg)?;
    validate_description(&metadata.description).map_err(anyhow::Error::msg)?;

    Ok((metadata, body))
}

fn parse_skill_file_content_for_loading(
    content: &str,
) -> Result<(SkillMetadata, &str, Vec<SkillLoadWarning>)> {
    let (metadata, body) = extract_skill_frontmatter(content)?;

    validate_name(&metadata.name).map_err(anyhow::Error::msg)?;
    let load_warnings =
        validate_description_for_loading(&metadata.description).map_err(anyhow::Error::msg)?;

    // zed-kask: enforce that `core: true` frontmatter is honored only for
    // skills whose name is in `CORE_SKILL_NAMES`. A hand-edited skill
    // declaring `core: true` with a non-reserved name would
    // otherwise be treated as core (sovereign, not overwritten on seed, hidden
    // edit/delete controls) — a backdoor around the core-skill
    // contract. The skill-creator UI refuses reserved names on save, and
    // `parse_skill_frontmatter` separately rejects project-local core claims.
    // Pinned by
    // `test_parse_refuses_core_true_on_non_reserved_name`.
    if metadata.core && !is_core_skill(&metadata.name) {
        anyhow::bail!(
            "skill '{}' declares `core: true` but is not a registered core skill \
             (not in CORE_SKILL_NAMES). The `core` frontmatter field is reserved \
             for shipped system-critical skills; remove it or rename the skill.",
            metadata.name
        );
    }

    Ok((metadata, body, load_warnings))
}

fn validate_description_for_loading(
    description: &str,
) -> Result<Vec<SkillLoadWarning>, &'static str> {
    if description.trim().is_empty() {
        return Err("Skill description cannot be empty");
    }

    let mut warnings = Vec::new();
    let description_len = description.chars().count();
    if description_len > MAX_SKILL_DESCRIPTION_LEN {
        warnings.push(SkillLoadWarning::DescriptionTooLong {
            actual_len: description_len,
            max_len: MAX_SKILL_DESCRIPTION_LEN,
        });
    }

    Ok(warnings)
}

fn extract_frontmatter(content: &str) -> Result<(SkillMetadata, &str)> {
    let content = content.trim_start();

    if !content.starts_with("---") {
        anyhow::bail!("SKILL.md must start with YAML frontmatter (---)");
    }

    // Find every candidate closing `---` line: a line consisting EXACTLY of
    // `---` (followed by `\n`, `\r\n`, or EOF) at column 0, excluding the
    // opening line itself. The opener occupies bytes 0..(first line ending),
    // and our scan starts after each `\n`, so the opener is naturally skipped.
    //
    // For each candidate we record the byte position right after its line
    // ending; that's both where the YAML stream slice ends and where the body
    // begins.
    let bytes = content.as_bytes();
    let mut candidates: Vec<usize> = Vec::new();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'\n' {
            continue;
        }
        let line_start = i + 1;
        if line_start + 3 > bytes.len() {
            continue;
        }
        if &bytes[line_start..line_start + 3] != b"---" {
            continue;
        }
        let after_dashes = line_start + 3;
        let end = if after_dashes == bytes.len() {
            after_dashes
        } else if bytes[after_dashes] == b'\n' {
            after_dashes + 1
        } else if after_dashes + 1 < bytes.len()
            && bytes[after_dashes] == b'\r'
            && bytes[after_dashes + 1] == b'\n'
        {
            after_dashes + 2
        } else {
            // Line is something like `---trailing` or `----`; not a candidate.
            continue;
        };
        candidates.push(end);
    }

    if candidates.is_empty() {
        anyhow::bail!("SKILL.md missing closing frontmatter delimiter (---)");
    }

    // Try each candidate in order: slice content up through the candidate's
    // terminator and ask `serde_yaml_ng` to parse it as a YAML stream. If the
    // first document deserializes into `SkillMetadata`, that candidate is the
    // real closer. Otherwise an earlier candidate may have cut the YAML in the
    // middle of a scalar / quoted string; try the next one.
    let mut last_error: Option<anyhow::Error> = None;
    for end in candidates {
        let prefix = &content[..end];
        let mut docs = serde_yaml_ng::Deserializer::from_str(prefix);
        let Some(first_doc) = docs.next() else {
            continue;
        };
        match SkillMetadata::deserialize(first_doc) {
            Ok(metadata) => return Ok((metadata, &content[end..])),
            Err(e) => last_error = Some(anyhow::Error::new(e)),
        }
    }

    Err(last_error
        .unwrap_or_else(|| anyhow::anyhow!("could not parse YAML frontmatter"))
        .context("Invalid YAML frontmatter"))
}

/// Maximum length for a valid skill name. Mirrors the upper bound enforced
/// by [`validate_name`].
pub const MAX_SKILL_NAME_LEN: usize = 64;

/// Maximum recommended length (in Unicode scalar values) for a skill description. The
/// create-skill UI enforces this as a hard limit, while the loader emits a
/// warning and still loads longer descriptions.
pub const MAX_SKILL_DESCRIPTION_LEN: usize = 1024;

/// Convert an arbitrary human-readable string into a valid skill name, or
/// return `None` if no valid name can be produced (e.g. the input contains
/// no ASCII alphanumeric characters at all).
///
/// The transformation:
///
/// 1. Replaces each `&` with the word `and` (with separators on either
///    side), so titles like "rock & roll" or "AT&T" round-trip something
///    meaningful (`rock-and-roll`, `at-and-t`) rather than dropping the
///    `&` and silently mashing the neighbours together.
/// 2. ASCII-lowercases every ASCII letter.
/// 3. Replaces each space with `-`. Existing `-` characters are kept.
/// 4. **Drops** every other non-alphanumeric character entirely (NOT
///    replaced with a dash). So `foo!bar` slugifies to `foobar`, not
///    `foo-bar` — only word boundaries the user actually wrote (spaces)
///    become dashes.
/// 5. Collapses runs of `-` into a single `-`.
/// 6. Trims leading and trailing `-`.
/// 7. Truncates to [`MAX_SKILL_NAME_LEN`] bytes (then re-trims trailing `-`
///    in case the truncation landed on one).
///
/// The result, if `Some`, always satisfies [`validate_name`].
pub fn slugify_skill_name(input: &str) -> Option<String> {
    // Substitute `&` with `-and-` BEFORE the per-character pass; the
    // existing dash-collapsing and edge-trimming logic then handles the
    // boundary cases (`foo & bar`, `&foo`, `foo&`, `&&`, etc.) for free.
    let input = input.replace('&', "-and-");
    let mut slug = String::with_capacity(input.len());
    let mut last_was_dash = true; // suppress a leading `-`
    for ch in input.chars() {
        let mapped = if ch.is_ascii_alphanumeric() {
            Some(ch.to_ascii_lowercase())
        } else if ch == ' ' || ch == '-' {
            Some('-')
        } else {
            // Drop the character entirely — and importantly, do NOT touch
            // `last_was_dash`. That way `foo!bar` stays one run of
            // alphanumerics (`foobar`) rather than getting a fake
            // separator inserted (`foo-bar`).
            None
        };
        let Some(c) = mapped else { continue };
        if c == '-' {
            if last_was_dash {
                continue;
            }
            last_was_dash = true;
        } else {
            last_was_dash = false;
        }
        slug.push(c);
    }
    if slug.ends_with('-') {
        slug.pop();
    }
    if slug.len() > MAX_SKILL_NAME_LEN {
        slug.truncate(MAX_SKILL_NAME_LEN);
        while slug.ends_with('-') {
            slug.pop();
        }
    }
    if slug.is_empty() { None } else { Some(slug) }
}

/// Validate a skill name against the rules enforced by both the loader
/// and the create-skill UI.
///
/// Rules:
/// * non-empty
/// * at most [`MAX_SKILL_NAME_LEN`] bytes
/// * ASCII lowercase letters, digits, and hyphens only
/// * must not start or end with a hyphen — [`slugify_skill_name`]
///   already guarantees this for its output, so requiring it in the
///   validator keeps hand-written `SKILL.md` files consistent with
///   slugifier output
///
/// Error messages are returned as `&'static str` (interpolated at
/// compile time via `formatcp!`) so that UI surfaces can store them in
/// `Option<&'static str>` fields without allocating, and loader callers
/// can convert them to `anyhow::Error` via `anyhow::Error::msg`.
pub fn validate_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("Skill name cannot be empty");
    }
    if name.len() > MAX_SKILL_NAME_LEN {
        return Err(formatcp!(
            "Skill name must be at most {MAX_SKILL_NAME_LEN} characters"
        ));
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Err("Skill name must not start or end with a hyphen");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("Skill name must contain only lowercase letters, numbers, and hyphens");
    }
    Ok(())
}

/// Validate a skill description against the strict rules enforced by the
/// create-skill UI and skill file parsing.
pub fn validate_description(description: &str) -> Result<(), &'static str> {
    if description.trim().is_empty() {
        return Err("Skill description cannot be empty");
    }
    if description.chars().count() > MAX_SKILL_DESCRIPTION_LEN {
        return Err(formatcp!(
            "Skill description must be at most {MAX_SKILL_DESCRIPTION_LEN} characters"
        ));
    }
    Ok(())
}

pub async fn load_skills_from_directory(
    fs: &Arc<dyn Fs>,
    directory: &Path,
    source: SkillSource,
) -> Vec<Result<Skill, SkillLoadError>> {
    if !fs.is_dir(directory).await {
        if fs.path_exists(directory) {
            return vec![Err(SkillLoadError {
                path: directory.to_path_buf(),
                message: "expected a directory, but the path exists and is not a directory"
                    .to_string(),
            })];
        }
        return Vec::new();
    }

    let skill_files = find_skill_files(fs, directory).await;

    let mut results: Vec<Result<Skill, SkillLoadError>> = futures::stream::iter(skill_files)
        .map(|path| {
            let fs = fs.clone();
            let source = source.clone();
            async move { load_skill_frontmatter(fs, path, source).await }
        })
        .buffer_unordered(SKILL_IO_CONCURRENCY)
        .collect()
        .await;

    // Sort by path so name-conflict resolution in `apply_skill_overrides`
    // is deterministic — `fs.read_dir` order is filesystem-dependent.
    results.sort_by(|a, b| {
        let path_a: &Path = match a {
            Ok(skill) => &skill.skill_file_path,
            Err(error) => &error.path,
        };
        let path_b: &Path = match b {
            Ok(skill) => &skill.skill_file_path,
            Err(error) => &error.path,
        };
        path_a.cmp(path_b)
    });

    results
}

///
/// Discovery is intentionally one level deep: a skill is the immediate
/// child directory of the skills root, and `SKILL.md` is the file that
/// names it. See `crates/agent_skills/README.md` for why we don't recurse.
async fn find_skill_files(fs: &Arc<dyn Fs>, directory: &Path) -> Vec<PathBuf> {
    let Ok(mut entries) = fs.read_dir(directory).await else {
        log::warn!(
            "Failed to read skill directory: {} — returning empty",
            directory.display()
        );
        return Vec::new();
    };

    let mut entry_paths = Vec::new();
    while let Some(entry) = entries.next().await {
        if let Ok(entry_path) = entry {
            entry_paths.push(entry_path);
        }
    }

    futures::stream::iter(entry_paths)
        .map(|entry_path| {
            let fs = fs.clone();
            async move {
                let Ok(Some(metadata)) = fs.metadata(&entry_path).await else {
                    log::warn!(
                        "Failed to stat skill entry: {} — skipping",
                        entry_path.display()
                    );
                    return None;
                };
                if !metadata.is_dir {
                    return None;
                }
                let skill_file = entry_path.join(SKILL_FILE_NAME);
                fs.is_file(&skill_file).await.then_some(skill_file)
            }
        })
        .buffer_unordered(SKILL_IO_CONCURRENCY)
        .filter_map(|x| async move { x })
        .collect()
        .await
}

/// Read `skill_file_path` from disk and parse its frontmatter. The
/// SKILL.md body is parsed away by `parse_skill_frontmatter` and not
/// surfaced here; it's re-read on demand via `read_skill_body` when a
/// skill is actually being loaded for the model.
///
/// We load the whole file in one go rather than streaming up to the
/// closing `---`. `MAX_SKILL_FILE_SIZE` is 100KB and the metadata check
/// below caps the worst case at that, so the peak transient cost is
/// trivially small (≤ `MAX_SKILL_FILE_SIZE` × `SKILL_IO_CONCURRENCY`).
pub async fn load_skill_frontmatter(
    fs: Arc<dyn Fs>,
    skill_file_path: PathBuf,
    source: SkillSource,
) -> Result<Skill, SkillLoadError> {
    // Short-circuit on oversized files before reading any of their
    // contents, so a stray multi-GB file named `SKILL.md` can't OOM the
    // app. If metadata is unavailable, refuse to read.
    let metadata = fs
        .metadata(&skill_file_path)
        .await
        .map_err(|e| SkillLoadError {
            path: skill_file_path.clone(),
            message: format!("Failed to read SKILL.md metadata: {}", e),
        })?;
    if let Some(metadata) = metadata
        && metadata.len > MAX_SKILL_FILE_SIZE as u64
    {
        return Err(SkillLoadError {
            path: skill_file_path.clone(),
            message: format!(
                "SKILL.md file exceeds maximum size of {}KB",
                MAX_SKILL_FILE_SIZE / 1024
            ),
        });
    }

    let content = fs
        .load(&skill_file_path)
        .await
        .map_err(|e| SkillLoadError {
            path: skill_file_path.clone(),
            message: format!("Failed to read file: {}", e),
        })?;

    parse_skill_frontmatter(&skill_file_path, &content, source).map_err(|e| SkillLoadError {
        path: skill_file_path.clone(),
        message: e.to_string(),
    })
}

/// Read the body of a SKILL.md from disk — everything after the closing
/// `---`. Called only when a skill is being materialized for the model
/// (via `SkillTool` or a slash invocation). The body is intentionally
/// NOT kept in memory between materializations.
pub async fn read_skill_body(
    fs: &dyn Fs,
    skill_file_path: &Path,
) -> Result<String, SkillLoadError> {
    let content = fs.load(skill_file_path).await.map_err(|e| SkillLoadError {
        path: skill_file_path.to_path_buf(),
        message: format!("Failed to read file: {}", e),
    })?;

    read_skill_body_from_content(skill_file_path, &content)
}

pub fn read_skill_body_from_content(
    skill_file_path: &Path,
    content: &str,
) -> Result<String, SkillLoadError> {
    let (_metadata, body, _load_warnings) =
        parse_skill_file_content_for_loading(content).map_err(|e| SkillLoadError {
            path: skill_file_path.to_path_buf(),
            message: e.to_string(),
        })?;

    Ok(body.trim().to_string())
}

// Auto-generated by build.rs — the kask SKILL.md files authored in this
// repo's `.agents/skills/` directory, compiled as an installed-build seed.
// In development, discovery reads those authored files directly and removes
// copied global bodies; only an installed build without the checkout seeds
// the global directory. Neither route reads the compiled bodies at invocation.
//
// The SKILL.md files are the *interface* (frontmatter parsed for discovery);
// .j2 templates are companion *resources* seeded to disk alongside them.
//
// The same generated file carries `CORE_SKILL_NAMES`, derived from the
// shipped `core: true` frontmatter — the single source of truth for which
// skills are core (see `is_core_skill`).
include!(concat!(env!("OUT_DIR"), "/embedded_global_skills.rs"));
include!(concat!(env!("OUT_DIR"), "/embedded_templates.rs"));

/// Returns the `(name, raw_content)` pairs for the kask skills shipped with
/// this binary, exactly as authored in `.agents/skills/`. Used to identify
/// shipped names and seed installed builds without the source checkout; the
/// development catalog reads the authored files directly.
fn shipped_skill_seed() -> &'static [(&'static str, &'static str)] {
    SHIPPED_SKILL_SEED_ENTRIES
}

/// In a development checkout, shipped skills have one body: the authored file.
/// Installed binaries without the source checkout retain the disk seed path.
pub fn development_skills_dir() -> Option<PathBuf> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.agents/skills");
    source.canonicalize().ok().filter(|path| path.is_dir())
}

pub fn is_shipped_skill(name: &str) -> bool {
    shipped_skill_seed()
        .iter()
        .any(|(shipped, _)| *shipped == name)
}

/// Skills that shipped in a past payload and were later removed from the
/// authored tree. Installed binaries seed every shipped name into the
/// global skills directory, and the seeder visits only shipped names. The
/// current payload retains no retired content or ownership manifest, so
/// [`preserve_retired_skill_copies`] warns and preserves existing copies for
/// operator review instead of guessing ownership. The retirement change that
/// removes a skill from `.agents/skills/` appends its name here in the same
/// commit. Derived 2026-09-28 from git history: every name whose
/// `.agents/skills/<name>/SKILL.md` was deleted, existed without
/// `shipped: false` in at least one revision (so some payload carried it),
/// and is absent from HEAD. `gemba-walk` was removed from this list on
/// 2026-12-18 when the former `algedonic-review` package was reactivated under
/// that canonical ID; the old ID remains a reserved migration alias, not a
/// retired payload name.
const RETIRED_SKILL_NAMES: &[&str] = &[
    "adapter-lifecycle",
    "adversarial-red-team",
    "algedonic-review",
    "attack-taxonomy-mapper",
    "calibration-stewardship",
    "capabilities-reasoner",
    "caveman",
    "codegraph",
    "co-scientist",
    "coherence-review",
    "company-research-deep",
    "company-research-flash",
    "cmp-term-structure",
    "constraint-forces-recast",
    "constraints-review",
    "eqm-improvement",
    "goal-analysis",
    "gpa-evolution",
    "gpui-test",
    "gradient-seeded-recombination",
    "graph-audit",
    "handoff",
    "harness-optimize",
    "idiomatic-lisp",
    "improve-codebase-architecture",
    "kali-audit",
    "kanban-board-builder",
    "kanban-task-decomposition",
    "kanban-task-delegation",
    "kata-coaching",
    "kata-starter",
    "lint-creator",
    "lisp-scaffold-reasoning",
    "listen",
    "local-research-swarm",
    "logo-builder",
    "lora-training",
    "magna-carta-verifier",
    "media-workflow",
    "pragmatic-laziness",
    "portfolio-review",
    "principle-constraints",
    "proptest",
    "qa-script-builder",
    "refactor-service-layer",
    "runtime-posture-monitor",
    "sankey-flow",
    "scenario-builder",
    "self-critique-revision",
    "semantic-graph-audit",
    "sequential-inquiry",
    "skill-logic-audit",
    "skill-router",
    "strangler-fig",
    "supply-chain-sentinel",
    "swarm-compose-guide",
    "swarm-steering",
    "swarm-intelligence",
    "ui-layout-discipline",
    "zed-cherry-pick",
    "zoom-out",
];

/// Discover shipped skills from the authoring checkout, not a copied global
/// body. Keep global-only user skills under their existing names.
pub async fn load_authoritative_global_skills(
    fs: &Arc<dyn Fs>,
    global_dir: &Path,
) -> Vec<Result<Skill, SkillLoadError>> {
    let source = if fs.is_fake() {
        None
    } else {
        development_skills_dir()
    };
    let loaded = load_global_skills_from_source(fs, global_dir, source.as_deref()).await;
    let skills = loaded
        .iter()
        .filter_map(|result| result.as_ref().ok().cloned())
        .collect::<Vec<_>>();
    let verified_core = verify_core_skill_contents(fs.as_ref(), &skills).await;
    loaded
        .into_iter()
        .map(|result| match result {
            Ok(skill) if skill.core && !verified_core.contains(&skill.name) => {
                Err(SkillLoadError {
                    path: skill.skill_file_path,
                    message: format!(
                        "unverified core skill '{}': on-disk content does not match the shipped source",
                        skill.name
                    ),
                })
            }
            other => other,
        })
        .collect()
}

/// Check the actual loaded core bytes before startup promotes a disk entry over
/// an agent-published catalog. A readable file alone is not a seed receipt.
/// The development checkout is the authored source; installed builds require
/// byte equality with the compiled seed even if an attempted write failed.
pub async fn verify_core_skill_contents(fs: &dyn Fs, skills: &[Skill]) -> HashSet<String> {
    let source = if fs.is_fake() {
        None
    } else {
        development_skills_dir()
    };
    let mut verified = HashSet::new();
    for skill in skills.iter().filter(|skill| skill.core) {
        let is_authored = source
            .as_ref()
            .is_some_and(|source| skill.skill_file_path.starts_with(source));
        let expected = if is_authored {
            None
        } else {
            shipped_skill_seed()
                .iter()
                .find(|(name, _)| *name == skill.name)
                .map(|(_, content)| *content)
        };
        match fs.load(&skill.skill_file_path).await {
            Ok(content) if is_authored || expected == Some(content.as_str()) => {
                verified.insert(skill.name.clone());
            }
            Ok(_) | Err(_) => {
                log::warn!(
                    "Core skill '{}' has no verified startup content; not promoting it",
                    skill.name
                );
            }
        }
    }
    verified
}

async fn load_global_skills_from_source(
    fs: &Arc<dyn Fs>,
    global_dir: &Path,
    source: Option<&Path>,
) -> Vec<Result<Skill, SkillLoadError>> {
    let mut loaded = if let Some(source) = source {
        load_skills_from_directory(fs, source, SkillSource::Global).await
    } else {
        Vec::new()
    };
    let source_names: HashSet<String> = loaded
        .iter()
        .filter_map(|result| {
            let path = match result {
                Ok(skill) => &skill.skill_file_path,
                Err(error) => &error.path,
            };
            path.parent()?.file_name()?.to_str().map(str::to_owned)
        })
        .collect();
    loaded.extend(
        load_skills_from_directory(fs, global_dir, SkillSource::Global)
            .await
            .into_iter()
            .filter(|result| {
                if let Err(error) = result {
                    if error.path == global_dir {
                        return true;
                    }
                }
                if source.is_none() {
                    return true;
                }
                let path = match result {
                    Ok(skill) => &skill.skill_file_path,
                    Err(error) => &error.path,
                };
                !path
                    .parent()
                    .and_then(|parent| parent.file_name())
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| is_shipped_skill(name) || source_names.contains(name))
            }),
    );
    loaded
}

/// The development catalog must not load a second project-scoped entry for
/// a shipped skill already loaded from this source as the global entry.
pub fn is_development_shipped_skill(path: &Path) -> bool {
    let Some(source) = development_skills_dir() else {
        return false;
    };
    path.canonicalize().ok().is_some_and(|resolved| {
        resolved
            .file_name()
            .is_some_and(|name| name == SKILL_FILE_NAME)
            && resolved.parent().and_then(Path::parent) == Some(source.as_path())
    })
}

/// In a development checkout, remove redundant shipped global copies and
/// load the authored `.agents/skills/<name>/` files directly. Do not create
/// a symlink: a previous editor binary could write stale seed bytes through
/// it into the source. Installed binaries without a source checkout still
/// materialise the bundled payload so shipped skills remain available.
pub async fn seed_shipped_skills(fs: &dyn Fs, skills_dir: &Path) {
    // The agent scanner and startup Settings publisher can call this together.
    if fs.is_fake() {
        // Independent FakeFs instances in parallel GPUI tests do not share a
        // disk, and waiting on a process-wide lock parks the test scheduler.
        seed_shipped_skills_from_source(fs, skills_dir, None).await;
        return;
    }
    static SEED_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = SEED_LOCK.get_or_init(|| Mutex::new(())).lock().await;
    let dev_source = development_skills_dir();
    seed_shipped_skills_from_source(fs, skills_dir, dev_source.as_deref()).await;
}

/// Preserve copied global directories for skills retired from the shipped
/// payload (see [`RETIRED_SKILL_NAMES`]). The current payload retains only
/// retired names, not their content or an ownership manifest, so it cannot
/// prove that a copy is unchanged and seeder-owned. Preserve every existing
/// retired-name path with a warning for operator review rather than risk
/// destroying user-adopted content. Removal requires a reliable content
/// comparison or an explicit ownership manifest.
async fn preserve_retired_skill_copies(fs: &dyn Fs, skills_dir: &Path) {
    for name in RETIRED_SKILL_NAMES {
        let skill_dir = skills_dir.join(name);
        if !fs.path_exists(&skill_dir) {
            continue;
        }
        log::warn!(
            "Retired skill '{name}' has no verifiable seeder ownership proof; preserving it for operator review"
        );
    }
}

async fn seed_shipped_skills_from_source(
    fs: &dyn Fs,
    skills_dir: &Path,
    dev_source: Option<&Path>,
) {
    preserve_retired_skill_copies(fs, skills_dir).await;
    let mut names: Vec<(String, String)> = shipped_skill_seed()
        .iter()
        .map(|(name, content)| (name.to_string(), content.to_string()))
        .collect();
    if let Some(source) = dev_source {
        let paths = match fs.read_dir(source).await {
            Ok(paths) => paths.collect::<Vec<_>>().await,
            Err(error) => {
                log::warn!("Cannot discover authored skills: {error}");
                return;
            }
        };
        for path in paths {
            let Ok(path) = path else {
                log::warn!("Cannot enumerate authored skills");
                return;
            };
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if fs.is_file(&path.join(SKILL_FILE_NAME)).await
                && !names.iter().any(|(present, _)| present == name)
            {
                names.push((name.to_string(), String::new()));
            }
        }
    }
    for (name, content) in names {
        let skill_dir = skills_dir.join(&name);
        let skill_file = skill_dir.join(SKILL_FILE_NAME);
        if let Some(source) = dev_source {
            let source_dir = source.join(&name);
            if fs.path_exists(&skill_dir) {
                match fs.metadata(&skill_dir).await {
                    Ok(Some(metadata)) if metadata.is_symlink => {
                        if fs.canonicalize(&skill_dir).await.ok().as_deref()
                            != Some(source_dir.as_path())
                        {
                            log::warn!(
                                "Shipped skill '{name}' links to another source; refusing to remove it"
                            );
                            continue;
                        }
                        if let Err(error) =
                            fs.remove_file(&skill_dir, RemoveOptions::default()).await
                        {
                            log::warn!(
                                "Cannot remove redundant shipped skill link '{name}': {error}"
                            );
                        }
                        continue;
                    }
                    Ok(Some(metadata)) if metadata.is_dir => {
                        let entries = match fs.read_dir(&skill_dir).await {
                            Ok(entries) => entries.collect::<Vec<_>>().await,
                            Err(error) => {
                                log::warn!("Cannot inspect shipped skill '{name}': {error}");
                                continue;
                            }
                        };
                        if entries
                            .iter()
                            .any(|entry| !matches!(entry, Ok(path) if path == &skill_file))
                        {
                            log::warn!(
                                "Shipped skill '{name}' has extra files; refusing to replace the directory"
                            );
                            continue;
                        }
                        if fs.is_file(&skill_file).await {
                            if let Err(error) =
                                fs.remove_file(&skill_file, RemoveOptions::default()).await
                            {
                                log::warn!("Cannot remove copied skill '{name}': {error}");
                                continue;
                            }
                        }
                        if let Err(error) =
                            fs.remove_dir(&skill_dir, RemoveOptions::default()).await
                        {
                            log::warn!("Cannot remove copied skill directory '{name}': {error}");
                            continue;
                        }
                    }
                    Ok(_) => {
                        log::warn!("Shipped skill '{name}' has an unexpected disk entry");
                        continue;
                    }
                    Err(error) => {
                        log::warn!("Cannot inspect shipped skill '{name}': {error}");
                        continue;
                    }
                }
            }
            // The catalog reads this source directly. Do not create a global
            // link: an older process could write stale bytes through it.
            continue;
        }
        if fs.is_file(&skill_file).await && !is_core_skill(&name) {
            continue;
        }
        if let Err(error) = fs.create_dir(&skill_dir).await {
            log::warn!(
                "Failed to create shipped skill directory '{}': {error}",
                skill_dir.display()
            );
            continue;
        }
        if let Err(error) = fs.write(&skill_file, content.as_bytes()).await {
            log::warn!("Failed to seed shipped skill '{}': {error}", name);
        }
    }
}

/// Whether the on-disk template needs (re-)seeding: missing, unreadable, or
/// different from the shipped copy. An identical file is left untouched —
/// an unchanged registry does not churn writes on every startup, and a
/// corrupted or stale file is still replaced.
fn template_needs_seed(existing: Option<&str>, shipped: &str) -> bool {
    existing != Some(shipped)
}

/// Seed shipped prompt templates to the registry templates directory.
/// The seeded copy is what MCP servers read via `HKASK_TEMPLATE_ROOT` and what
/// `render_template` reads in release / non-PTY launches (debug PTY dev runs
/// read the live source tree instead). Only changed, missing, or corrupted
/// files are written (atomically); seeded-category files no longer shipped are
/// removed so a retired template cannot be rendered from the stale copy.
pub async fn seed_templates(fs: &dyn Fs, templates_dir: &Path) {
    let shipped: HashSet<PathBuf> = shipped_template_seed()
        .iter()
        .map(|(rel_path, _)| templates_dir.join(rel_path))
        .collect();
    remove_unshipped_templates(fs, templates_dir, &shipped).await;
    for (rel_path, content) in shipped_template_seed() {
        let target = templates_dir.join(rel_path);
        if let Some(parent) = target.parent() {
            if let Err(error) = fs.create_dir(parent).await {
                log::warn!(
                    "Failed to create template directory '{}' for seeding: {error}",
                    parent.display()
                );
                continue;
            }
        }
        let existing = fs.load(&target).await.ok();
        if !template_needs_seed(existing.as_deref(), content) {
            continue;
        }
        if let Err(error) = fs.atomic_write(target, content.to_string()).await {
            log::warn!("Failed to seed template '{}': {error}", rel_path);
        }
    }
}

/// Remove seeded-category files under `dir` that are not in `shipped`, then
/// any directory left empty. Returns whether `dir` is now empty.
fn remove_unshipped_templates<'a>(
    fs: &'a dyn Fs,
    dir: &'a Path,
    shipped: &'a HashSet<PathBuf>,
) -> futures::future::BoxFuture<'a, bool> {
    use futures::FutureExt as _;
    async move {
        let mut entries = match fs.read_dir(dir).await {
            Ok(entries) => entries,
            Err(_) => return false,
        };
        let mut empty = true;
        while let Some(entry) = entries.next().await {
            let Ok(path) = entry else {
                empty = false;
                continue;
            };
            if fs.is_dir(&path).await {
                if remove_unshipped_templates(fs, &path, shipped).await {
                    let options = RemoveOptions {
                        recursive: false,
                        ignore_if_not_exists: true,
                    };
                    if let Err(error) = fs.remove_dir(&path, options).await {
                        log::warn!(
                            "Failed to remove empty template directory '{}': {error}",
                            path.display()
                        );
                        empty = false;
                    }
                } else {
                    empty = false;
                }
                continue;
            }
            // `.jinja` is no longer a shipped category, but remains a retired
            // category here so startup removes chat templates seeded by the
            // removed training capability from existing installations.
            let seeded_category = path
                .extension()
                .is_some_and(|ext| ext == "j2" || ext == "jinja" || ext == "yaml");
            if !seeded_category || shipped.contains(&path) {
                empty = false;
                continue;
            }
            let options = RemoveOptions {
                recursive: false,
                ignore_if_not_exists: true,
            };
            if let Err(error) = fs.remove_file(&path, options).await {
                log::warn!(
                    "Failed to remove retired template '{}': {error}",
                    path.display()
                );
                empty = false;
            }
        }
        empty
    }
    .boxed()
}

/// Returns the compiled-in template seed entries generated by `build.rs`.
fn shipped_template_seed() -> &'static [(&'static str, &'static str)] {
    SHIPPED_TEMPLATE_SEED_ENTRIES
}

/// Returns the global skills directory.
///
/// zed-kask: D28 — Standardized Artifact Storage. Global skills live
/// under the kask data root (`{kask_data_dir}/skills/`), resolved via the
/// `global_skills_dir_override` hook (set by `kask_bridge` at startup), NOT
/// `paths::data_dir()/agents/skills/` (the zed-kask app data root). This
/// keeps all kask artifacts under one rooted tree per the standardized
/// storage layout (`kask/docs/architecture/standardized-artifact-storage.md`).
///
/// zed-kask skills use body injection (SKILL.md body read by the agent
/// via the `skill` tool) with optional prompt templates rendered via
/// the `render_template` tool.
///
/// When the override is set (production, wired early in `main.rs`), returns
/// the kask data-root skills path. When unset (tests, or pre-wiring), falls
/// back to `paths::data_dir()/agents/skills/` so tests and the editor remain
/// functional.
///
/// Tests see the real home directory here, so they should resolve this path
/// against their own `FakeFs` instance rather than the real filesystem.
pub fn global_skills_dir() -> PathBuf {
    // zed-kask: D28 — check the override first.
    if let Some(path) = global_skills_dir_override() {
        return path;
    }
    paths::data_dir().join("agents").join(SKILLS_DIR_NAME)
}

// zed-kask: D28 — Standardized Artifact Storage.
// Global hook for the kask data-root skills directory path. Mirrors the
// `THREADS_DB_PATH_OVERRIDE` pattern (D28 in `agent.rs`). `agent_skills`
// does NOT depend on `hkask-types` (preserving the §13.1 invariant); the
// path is passed through this hook from `main.rs`.
//
// Uses a `Mutex` (not `OnceLock`) so the path can be replaced after startup
// (e.g. if the operator changes the kask data directory). Per `.rules`,
// `Mutex` hooks are re-settable and do not need the `Err`-branch warn.
static GLOBAL_SKILLS_DIR_OVERRIDE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Set the global skills directory override (D28 composition root).
///
/// Called by zed-kask's app startup to wire the canonical kask data-root
/// skills path. When `None`, `global_skills_dir()` falls back to the
/// upstream `paths::data_dir()/agents/skills/` path.
pub fn set_global_skills_dir_override(path: Option<PathBuf>) {
    *GLOBAL_SKILLS_DIR_OVERRIDE
        .lock()
        .expect("GLOBAL_SKILLS_DIR_OVERRIDE poisoned") = path;
}

/// Get the global skills directory override, if set.
pub(crate) fn global_skills_dir_override() -> Option<PathBuf> {
    GLOBAL_SKILLS_DIR_OVERRIDE
        .lock()
        .expect("GLOBAL_SKILLS_DIR_OVERRIDE poisoned")
        .clone()
}

/// Watches a skills directory and calls `on_change` once per batch of changes,
/// until `on_change` returns `false` or the events stop. Returns `true` when it
/// stopped because `skills_dir` itself was removed.
pub async fn watch_skills_dir(
    fs: Arc<dyn Fs>,
    skills_dir: PathBuf,
    mut on_change: impl FnMut() -> bool,
) -> bool {
    let (mut events, watcher) = fs
        .watch(&skills_dir, std::time::Duration::from_millis(500))
        .await;

    // Linux's inotify backend is non-recursive, so a watch on
    // `skills_dir` only fires for direct children. Skill discovery
    // is intentionally one level deep (`<skills_dir>/<skill>/SKILL.md`),
    // so we only register watches on each immediate child directory
    // and deliberately do NOT recurse: a stray `node_modules`,
    // `target`, or `.git` inside a skill folder would otherwise
    // register watches for tens of thousands of subdirectories.
    // These per-child adds are cheap no-ops on macOS/Windows where
    // the OS-level watch is already recursive.
    if let Ok(mut entries) = fs.read_dir(&skills_dir).await {
        while let Some(entry) = entries.next().await {
            let Ok(path) = entry else { continue };
            if let Ok(Some(metadata)) = fs.metadata(&path).await
                && metadata.is_dir
            {
                watcher.add(&path).ok();
            }
        }
    }

    while let Some(events) = events.next().await {
        // When a new immediate child directory of `skills_dir` is
        // created, add a single watch for it so changes to its
        // `SKILL.md` are observed on Linux. We intentionally do not
        // recurse into the new directory — skill discovery is only
        // one level deep.
        for event in &events {
            if event.kind == Some(fs::PathEventKind::Created)
                && event.path.parent() == Some(skills_dir.as_path())
                && fs.is_dir(&event.path).await
            {
                watcher.add(&event.path).ok();
            }
        }

        let watched_root_removed = events.iter().any(|event| {
            event.path == skills_dir && event.kind == Some(fs::PathEventKind::Removed)
        });

        if !on_change() {
            return false;
        }
        if watched_root_removed {
            return true;
        }
    }
    false
}

/// Serialize the SKILL.md file to disk at `<skills_dir>/<name>/SKILL.md`.
///
/// Refuses to overwrite an existing directory at `<skills_dir>/<name>`. The
/// caller surfaces the resulting error to the user, who picks a different
/// name.
pub async fn write_skill_to_disk(
    fs: &dyn Fs,
    skills_dir: &Path,
    name: &str,
    description: &str,
    body: &str,
    disable_model_invocation: bool,
) -> Result<PathBuf> {
    write_skill_to_disk_with_metadata(
        fs,
        skills_dir,
        name,
        description,
        body,
        disable_model_invocation,
        &[],
        None,
    )
    .await
}

pub async fn write_skill_to_disk_with_metadata(
    fs: &dyn Fs,
    skills_dir: &Path,
    name: &str,
    description: &str,
    body: &str,
    disable_model_invocation: bool,
    dependencies: &[String],
    audience: Option<&str>,
) -> Result<PathBuf> {
    // zed-kask: D1 — reserved (core) skill names cannot be used by user-authored skills.
    if is_reserved_skill_name(name) {
        anyhow::bail!(
            "The name \"{name}\" is reserved for a core skill. \
             Pick a different name."
        );
    }
    let skill_dir = skills_dir.join(name);
    match fs.metadata(&skill_dir).await {
        Ok(Some(metadata)) => {
            return Err(existing_skill_path_error(name, &skill_dir, metadata.is_dir));
        }
        Ok(None) => {}
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "failed to check whether {} already exists",
                    skill_dir.display()
                )
            });
        }
    }

    let content = format_skill_file_with_metadata(
        name,
        description,
        body,
        disable_model_invocation,
        dependencies,
        audience,
    )?;

    fs.create_dir(&skill_dir)
        .await
        .with_context(|| format!("failed to create skill directory {}", skill_dir.display()))?;
    let skill_file_path = skill_dir.join(SKILL_FILE_NAME);
    fs.write(&skill_file_path, content.as_bytes())
        .await
        .with_context(|| format!("failed to write {}", skill_file_path.display()))?;

    Ok(skill_file_path)
}

pub fn existing_skill_path_error(name: &str, skill_dir: &Path, is_dir: bool) -> anyhow::Error {
    if is_dir {
        anyhow!(
            "A skill named \"{name}\" already exists at {}. Pick a different name.",
            skill_dir.display()
        )
    } else {
        // Without this check, creating the directory fails with a vague "File exists" error.
        anyhow!(
            "A file (not a skill directory) already exists at {}. \
             Delete it or pick a different skill name.",
            skill_dir.display()
        )
    }
}

pub fn format_skill_file(
    name: &str,
    description: &str,
    body: &str,
    disable_model_invocation: bool,
) -> Result<String> {
    format_skill_file_with_metadata(name, description, body, disable_model_invocation, &[], None)
}

pub fn format_skill_file_with_metadata(
    name: &str,
    description: &str,
    body: &str,
    disable_model_invocation: bool,
    dependencies: &[String],
    audience: Option<&str>,
) -> Result<String> {
    let metadata = SkillMetadata {
        name: name.to_string(),
        description: description.to_string(),
        disable_model_invocation,
        dependencies: dependencies.to_vec(),
        core: false,
        audience: audience.map(str::to_string),
    };
    let frontmatter = serde_yaml_ng::to_string(&metadata)
        .context("failed to serialize skill frontmatter as YAML")?;

    let mut content = String::with_capacity(frontmatter.len() + body.len() + 16);
    content.push_str("---\n");
    content.push_str(&frontmatter);
    content.push_str("---\n");
    let trimmed_body = body.trim();
    if !trimmed_body.is_empty() {
        content.push('\n');
        content.push_str(trimmed_body);
        content.push('\n');
    }
    Ok(content)
}

/// Project-local skills live at this path relative to a worktree root,
/// e.g. `<worktree>/.agents/skills/<skill>/SKILL.md`.
pub fn project_skills_relative_path() -> &'static str {
    ".agents/skills"
}

/// Returns `true` if `path` looks like it points into an agent skills
/// directory — i.e. it contains `AGENTS_DIR_NAME` immediately followed by
/// `SKILLS_DIR_NAME` as two consecutive path components, anywhere in the
/// path. Comparison is case-insensitive so it agrees with classifiers
/// that canonicalize against `~/.agents/skills` on case-insensitive
/// filesystems (macOS/Windows by default).
///
/// The path arriving here can be any of:
///
///   1. Bare relative-to-worktree-root: `.agents/skills/...`
///   2. Worktree-name prefixed:         `<worktree>/.agents/skills/...`
///   3. Absolute:                       `/path/to/worktree/.agents/skills/...`
///
/// Any-depth matching has a known cost: a `.agents/skills` directory
/// nested inside vendored sources (e.g. `vendor/x/.agents/skills/...`)
/// would also be flagged. We accept that as the safer-failing direction —
/// an extra confirmation prompt for a vendored file is annoying, while
/// silently letting the agent overwrite a `.agents/skills` tree the user
/// didn't expect to be touched is unsafe.
pub fn is_agents_skills_path(path: &Path) -> bool {
    let mut components = path.components().map(|c| c.as_os_str());
    let Some(mut prev) = components.next() else {
        return false;
    };
    for curr in components {
        if component_matches_ignore_ascii_case(prev, AGENTS_DIR_NAME)
            && component_matches_ignore_ascii_case(curr, SKILLS_DIR_NAME)
        {
            return true;
        }
        prev = curr;
    }
    false
}

// ── Skill share links (upstream feature, D7-adapted scheme) ───────────────
// zed-kask: D7 — the share-link scheme is the app's own URL scheme
// (`zed-kask://`, `paths::URL_SCHEME`), so a copied link opens zed-kask,
// never upstream Zed. The payload is self-contained (base64url content in
// the query) — no marketplace, no hosting, no network fetch.

/// The URL scheme used by share links — the app scheme (D7).
const SKILL_SHARE_LINK_SCHEME: &str = paths::URL_SCHEME;
/// The host (the part after `://`) that identifies a skill share link.
const SKILL_SHARE_LINK_HOST: &str = "skill";
/// The query parameter that carries the embedded `SKILL.md` payload.
const SKILL_SHARE_LINK_DATA_PARAM: &str = "data";

/// The deep-link prefix for a shared skill. Opening a link with this prefix
/// prompts the recipient to review and install the embedded skill.
pub const SKILL_SHARE_LINK_PREFIX: &str =
    concatcp!(SKILL_SHARE_LINK_SCHEME, "://", SKILL_SHARE_LINK_HOST);

/// Build a shareable `<scheme>://skill?data=…` link that fully embeds the given
/// `SKILL.md` file contents.
///
/// The contents are base64url-encoded (no padding) so the link is
/// self-contained and URL-safe: the recipient doesn't need the skill to be
/// hosted anywhere. Recover the contents with [`decode_skill_share_link`].
pub fn encode_skill_share_link(skill_file_content: &str) -> String {
    use base64::Engine as _;
    let data =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(skill_file_content.as_bytes());
    let mut url = Url::parse(SKILL_SHARE_LINK_PREFIX).expect("skill share link prefix is valid");
    url.query_pairs_mut()
        .append_pair(SKILL_SHARE_LINK_DATA_PARAM, &data);
    url.into()
}

/// Recover the `SKILL.md` contents embedded in a share link produced by
/// [`encode_skill_share_link`].
pub fn decode_skill_share_link(link: &str) -> Result<String> {
    use base64::Engine as _;
    let url = Url::parse(link).context("skill share link is not a valid URL")?;
    anyhow::ensure!(
        url.scheme() == SKILL_SHARE_LINK_SCHEME && url.host_str() == Some(SKILL_SHARE_LINK_HOST),
        "not a skill share link"
    );
    let data = url
        .query_pairs()
        .find_map(|(key, value)| (key == SKILL_SHARE_LINK_DATA_PARAM).then_some(value))
        .context("skill share link is missing the `data` parameter")?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(data.as_bytes())
        .context("skill share link `data` is not valid base64")?;
    anyhow::ensure!(
        bytes.len() <= MAX_SKILL_FILE_SIZE,
        "shared skill exceeds the maximum size of {MAX_SKILL_FILE_SIZE} bytes"
    );
    String::from_utf8(bytes).context("skill share link `data` is not valid UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs::FakeFs;
    use gpui::TestAppContext;

    #[test]
    fn skill_share_link_round_trips() {
        let content =
            "---\nname: my-skill\ndescription: Does a thing.\n---\n\n## Steps\n\nDo the thing.\n";
        let link = encode_skill_share_link(content);
        let data = link
            .strip_prefix(&format!("{}?data=", SKILL_SHARE_LINK_PREFIX))
            .expect("link should start with the skill share prefix");
        // base64url (no-pad) output must not require percent-encoding.
        assert!(!data.contains('+') && !data.contains('/') && !data.contains('='));
        assert_eq!(decode_skill_share_link(&link).unwrap(), content);
    }

    #[test]
    fn decode_skill_share_link_rejects_non_skill_links() {
        assert!(decode_skill_share_link("zed-kask://settings/agent.skills").is_err());
        assert!(decode_skill_share_link("zed-kask://skill").is_err());
        assert!(decode_skill_share_link("zed-kask://skill?other=1").is_err());
        assert!(decode_skill_share_link("zed-kask://skill?data=!!!notbase64").is_err());
        // upstream-scheme links are not ours (D7).
        assert!(decode_skill_share_link("zed://skill?data=aGk").is_err());
    }

    // expect: Settings keeps project skills and the newest global catalog regardless
    // of whether the detached startup seed finishes before or after the agent scan.
    // [P5] Motivating: one disk-backed skill catalog, with no stale startup overwrite.
    // pre: the two publishers may complete in either order.
    // post: agent publication wins; startup supplies globals if the agent had none.
    #[gpui::test]
    async fn startup_skill_publication_respects_agent_refresh_order(cx: &mut TestAppContext) {
        let global = |name: &str| {
            parse_skill_frontmatter(
                Path::new(&format!("/skills/{name}/SKILL.md")),
                &format!("---\nname: {name}\ndescription: Global skill\n---\n"),
                SkillSource::Global,
            )
            .expect("valid global skill")
        };
        let project_skill = parse_skill_frontmatter(
            Path::new("/project/.agents/skills/local/SKILL.md"),
            "---\nname: local\ndescription: Project skill\n---\n",
            SkillSource::ProjectLocal {
                worktree_id: SkillScopeId(7),
                worktree_root_name: "project".into(),
            },
        )
        .expect("valid project skill");
        let project = ProjectSkillGroup {
            worktree_id: SkillScopeId(7),
            worktree_root_name: "project".into(),
            skills: vec![project_skill],
        };

        cx.update(|cx| SkillIndex::publish_seeded_globals(vec![global("seeded")], cx));
        cx.update(|cx| {
            assert_eq!(cx.global::<SkillIndex>().global_skills[0].name, "seeded");
            cx.set_global(SkillIndex::from_agent(
                vec![global("fresh")],
                vec![project.clone()],
            ));
            assert_eq!(cx.global::<SkillIndex>().global_skills[0].name, "fresh");
        });

        // The detached startup task finishes after the agent's disk refresh.
        cx.update(|cx| SkillIndex::publish_seeded_globals(vec![global("stale")], cx));
        cx.update(|cx| {
            let index = cx.global::<SkillIndex>();
            assert_eq!(index.global_skills[0].name, "fresh");
            assert_eq!(index.project_skills.len(), 1);
            assert_eq!(index.project_skills[0].skills[0].name, "local");
        });

        // A refresh with no globals must not suppress the startup seed, but
        // the seed must not erase the project's skill groups.
        cx.update(|cx| cx.set_global(SkillIndex::from_agent(Vec::new(), vec![project])));
        cx.update(|cx| SkillIndex::publish_seeded_globals(vec![global("seeded")], cx));
        cx.update(|cx| {
            let index = cx.global::<SkillIndex>();
            assert_eq!(index.global_skills[0].name, "seeded");
            assert_eq!(index.project_skills.len(), 1);
            assert_eq!(index.project_skills[0].skills[0].name, "local");
            assert!(index.agent_published);
        });
    }

    // expect: Startup fills shipped skills missing from a partial agent scan
    // without resurrecting unrelated globals or replacing newer descriptions.
    // [P5] Motivating: the disk-backed catalog stays complete and user edits win.
    // pre: the agent published before startup finished seeding shipped skills.
    // post: missing shipped entries appear; project groups and newer edits survive.
    #[gpui::test]
    async fn partial_agent_catalog_receives_missing_shipped_startup_skills(
        cx: &mut TestAppContext,
    ) {
        let shipped_name = shipped_skill_seed()
            .iter()
            .map(|(name, _)| *name)
            .find(|name| !is_core_skill(name))
            .expect("shipped non-core skill");
        let global = |name: &str, description: &str| {
            parse_skill_frontmatter(
                Path::new(&format!("/skills/{name}/SKILL.md")),
                &format!("---\nname: {name}\ndescription: {description}\n---\n"),
                SkillSource::Global,
            )
            .expect("valid global skill")
        };
        let project = ProjectSkillGroup {
            worktree_id: SkillScopeId(7),
            worktree_root_name: "project".into(),
            skills: Vec::new(),
        };
        cx.update(|cx| {
            cx.set_global(SkillIndex::from_agent(
                vec![global("user-skill", "Newer edit")],
                vec![project],
            ));
            SkillIndex::publish_seeded_globals(
                vec![
                    global("user-skill", "Stale startup copy"),
                    global(shipped_name, "Seeded copy"),
                    global("deleted-user-skill", "Stale only"),
                ],
                cx,
            );
            let index = cx.global::<SkillIndex>();
            assert_eq!(index.global_skills.len(), 2);
            assert!(
                index
                    .global_skills
                    .iter()
                    .any(|skill| skill.name == shipped_name)
            );
            assert!(
                index.global_skills.iter().any(|skill| {
                    skill.name == "user-skill" && skill.description == "Newer edit"
                })
            );
            assert_eq!(index.project_skills.len(), 1);
        });
    }

    #[gpui::test]
    async fn startup_does_not_promote_unverified_core_over_agent_edits(cx: &mut TestAppContext) {
        let core_name = shipped_skill_seed()
            .iter()
            .map(|(name, _)| *name)
            .find(|name| is_core_skill(name))
            .expect("shipped core skill");
        let user_name = shipped_skill_seed()
            .iter()
            .map(|(name, _)| *name)
            .find(|name| !is_core_skill(name))
            .expect("shipped non-core skill");
        let global = |name: &str, description: &str, core: bool| {
            parse_skill_frontmatter(
                Path::new(&format!("/skills/{name}/SKILL.md")),
                &format!("---\nname: {name}\ndescription: {description}\ncore: {core}\n---\n"),
                SkillSource::Global,
            )
            .expect("valid global skill")
        };
        cx.update(|cx| {
            cx.set_global(SkillIndex::from_agent(
                vec![
                    global(core_name, "Pre-seed core", true),
                    global(user_name, "Newer user edit", false),
                ],
                Vec::new(),
            ));
            SkillIndex::publish_seeded_globals(
                vec![
                    global(core_name, "Canonical core", true),
                    global(user_name, "Stale user edit", false),
                ],
                cx,
            );
            let globals = &cx.global::<SkillIndex>().global_skills;
            assert!(
                globals.iter().any(|skill| {
                    skill.name == core_name && skill.description == "Pre-seed core"
                })
            );
            assert!(globals.iter().any(|skill| {
                skill.name == user_name && skill.description == "Newer user edit"
            }));
            cx.set_global(SkillIndex::from_agent(
                vec![global(user_name, "Newer user edit", false)],
                Vec::new(),
            ));
            SkillIndex::publish_seeded_globals(
                vec![global(core_name, "Unverified core", true)],
                cx,
            );
            assert!(
                cx.global::<SkillIndex>()
                    .global_skills
                    .iter()
                    .all(|skill| skill.name != core_name)
            );
        });
    }

    // expect: A failed core overwrite never turns readable old disk bytes into a canonical Settings entry.
    // [P5] Motivating: Settings must not advertise an unverified core body.
    // pre: an installed core file remains readable but is not writable.
    // post: verification rejects the stale file and startup preserves the agent's catalog.
    #[cfg(unix)]
    #[gpui::test]
    async fn failed_core_seed_write_does_not_promote_readable_stale_content(
        cx: &mut TestAppContext,
    ) {
        use std::os::unix::fs::PermissionsExt;

        let (name, canonical) = shipped_skill_seed()
            .iter()
            .find(|(name, _)| is_core_skill(name))
            .expect("shipped core skill");
        let root = std::env::temp_dir().join(format!(
            "kask-core-seed-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let file = root.join(name).join(SKILL_FILE_NAME);
        std::fs::create_dir_all(file.parent().expect("core directory")).expect("create fixture");
        let stale = format!("---\nname: {name}\ndescription: Stale core\ncore: true\n---\n");
        std::fs::write(&file, &stale).expect("write stale core");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444))
            .expect("protect stale core");
        // RealFs::write reaches std::fs::write; exercise its denied-write
        // boundary without parking a real filesystem task in GPUI's fake scheduler.
        let write_error = std::fs::write(&file, canonical).expect_err("core overwrite denied");
        assert_eq!(write_error.kind(), std::io::ErrorKind::PermissionDenied);
        let disk = std::fs::read_to_string(&file).expect("stale core stays readable");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644))
            .expect("restore permissions");
        std::fs::remove_dir_all(&root).expect("clean fixture");
        assert_eq!(disk, stale, "the core write must have failed");
        assert_ne!(disk, *canonical);

        let fake = FakeFs::new(cx.executor());
        let stale_dir = Path::new("/skills").join(name);
        fake.create_dir(&stale_dir)
            .await
            .expect("fake core directory");
        let stale_path = stale_dir.join(SKILL_FILE_NAME);
        fake.insert_file(&stale_path, stale.into_bytes()).await;
        let authoritative =
            load_authoritative_global_skills(&(fake.clone() as Arc<dyn Fs>), Path::new("/skills"))
                .await;
        assert!(authoritative.iter().any(|result| {
            matches!(result, Err(error) if error.message.contains("unverified core"))
        }));
        let loaded = load_skills_from_directory(
            &(fake.clone() as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("readable stale skill");
        let verified = verify_core_skill_contents(fake.as_ref(), &loaded).await;
        assert!(!verified.contains(*name));
        cx.update(|cx| {
            SkillIndex::publish_verified_globals(loaded.clone(), &verified, cx);
            assert!(cx.global::<SkillIndex>().global_skills.is_empty());
            cx.set_global(SkillIndex::from_agent(
                vec![
                    parse_skill_frontmatter(
                        Path::new("/skills/user-skill/SKILL.md"),
                        "---\nname: user-skill\ndescription: User edit\n---\n",
                        SkillSource::Global,
                    )
                    .expect("user skill"),
                ],
                Vec::new(),
            ));
            SkillIndex::publish_verified_globals(loaded, &verified, cx);
            assert!(
                cx.global::<SkillIndex>()
                    .global_skills
                    .iter()
                    .all(|skill| skill.name != *name)
            );
        });
    }

    // expect: A verified installed core replaces stale agent metadata without losing project skills or user edits.
    // [P5] Motivating: the Settings catalog converges to the canonical shipped core after successful seeding.
    // pre: disk contains exactly the bundled core bytes; the agent published a partial catalog.
    // post: the core is promoted and the publication signals active project refresh.
    #[gpui::test]
    async fn verified_core_seed_promotes_and_signals_refresh(cx: &mut TestAppContext) {
        let (name, content) = shipped_skill_seed()
            .iter()
            .find(|(name, _)| is_core_skill(name))
            .expect("shipped core skill");
        let fs = FakeFs::new(cx.executor());
        let dir = Path::new("/skills").join(name);
        fs.create_dir(&dir).await.expect("core dir");
        let path = dir.join(SKILL_FILE_NAME);
        fs.insert_file(&path, content.as_bytes().to_vec()).await;
        let loaded = load_skills_from_directory(
            &(fs.clone() as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .expect("canonical core");
        let verified = verify_core_skill_contents(fs.as_ref(), &loaded).await;
        assert!(verified.contains(*name));
        let project = ProjectSkillGroup {
            worktree_id: SkillScopeId(7),
            worktree_root_name: "project".into(),
            skills: Vec::new(),
        };
        let user = parse_skill_frontmatter(
            Path::new("/skills/user-skill/SKILL.md"),
            "---\nname: user-skill\ndescription: Newer user edit\n---\n",
            SkillSource::Global,
        )
        .expect("user entry");
        let stale_core = parse_skill_frontmatter(
            &path,
            &format!("---\nname: {name}\ndescription: Pre-seed core\ncore: true\n---\n"),
            SkillSource::Global,
        )
        .expect("stale agent entry");
        cx.update(|cx| {
            cx.set_global(SkillIndex::from_agent(
                vec![user, stale_core],
                vec![project],
            ));
            SkillIndex::publish_verified_globals(loaded, &verified, cx);
            let index = cx.global::<SkillIndex>();
            assert!(index.is_startup_publication());
            assert_eq!(index.project_skills.len(), 1);
            assert!(index.global_skills.iter().any(|skill| skill.name == *name
                && skill.core
                && skill.description != "Pre-seed core"));
            assert_eq!(
                index
                    .global_skills
                    .iter()
                    .filter(|skill| skill.name == *name)
                    .count(),
                1
            );
            assert!(index.global_skills.iter().any(|skill| {
                skill.name == "user-skill" && skill.description == "Newer user edit"
            }));
        });
    }

    #[test]
    fn test_skill_source_precedence_is_total_and_ordered() {
        // Pin the hierarchy: project-local > global.
        // Every override and conflict-resolution site routes through this,
        // so the rest of the codebase relies on it being correct.
        let global = SkillSource::Global.precedence();
        let project = SkillSource::ProjectLocal {
            worktree_id: SkillScopeId(1),
            worktree_root_name: "my-project".into(),
        }
        .precedence();

        assert!(global < project, "project-local must shadow global");

        // Two project-local skills from different worktrees tie. The
        // "first wins" convention is enforced by the callers, but the
        // precedence itself must be equal so neither silently shadows
        // the other.
        let other_project = SkillSource::ProjectLocal {
            worktree_id: SkillScopeId(2),
            worktree_root_name: "other-project".into(),
        }
        .precedence();
        assert_eq!(project, other_project);
    }

    // zed-kask: A skill declaring `core: true` with a non-reserved name must
    // be refused at load time. This closes the backdoor where a hand-edited
    // skill claims core status to bypass ordinary user-skill edit/delete
    // controls and gain core-only precedence.
    // Project-local skills claiming a core name and status are rejected by
    // `parse_skill_frontmatter`; this pins the unregistered-name side.
    #[test]
    fn test_parse_refuses_core_true_on_non_reserved_name() {
        let content = r"---
name: my-impostor-skill
description: A skill falsely claiming core status.
core: true
---

Body.
";
        let result = parse_skill_frontmatter(
            Path::new("/skills/my-impostor-skill/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(
            result.is_err(),
            "a non-core skill declaring `core: true` must be refused at load time"
        );
        let message = result.unwrap_err().to_string();
        assert!(
            message.contains("not a registered core skill"),
            "error should name the violation; got: {message}"
        );
    }

    // zed-kask: A skill declaring `core: true` with a reserved (core) name
    // parses successfully — legitimate core skills carry `core: true`. This
    // pins that the enforcement does not reject the shipped core skills.
    #[test]
    fn test_parse_accepts_core_true_on_reserved_name() {
        let content = r"---
name: metacognition
description: The core self-reflection skill.
core: true
---

Body.
";
        let skill = parse_skill_frontmatter(
            Path::new("/skills/metacognition/SKILL.md"),
            content,
            SkillSource::Global,
        )
        .expect("a core skill with `core: true` and a reserved name must parse");
        assert!(skill.core, "core flag must be preserved");
    }

    // expect: A project cannot claim system-critical core status merely by
    // naming a reserved skill and setting `core: true` in its frontmatter.
    // [P2] Motivating: a trusted project still cannot mint a system skill.
    // pre: project-local SKILL.md uses a reserved name with core: true.
    // post: loading fails visibly; the same frontmatter remains valid globally.
    #[test]
    fn project_skill_cannot_claim_core_status() {
        let content =
            "---\nname: metacognition\ndescription: Project impostor\ncore: true\n---\nBody";
        let path = Path::new("/project/.agents/skills/metacognition/SKILL.md");
        let result = parse_skill_frontmatter(
            path,
            content,
            SkillSource::ProjectLocal {
                worktree_id: SkillScopeId(1),
                worktree_root_name: "project".into(),
            },
        );
        let message = result
            .expect_err("project skill must not claim core status")
            .to_string();
        assert!(
            message.contains("project-local"),
            "error must name the source: {message}"
        );
        assert!(parse_skill_frontmatter(path, content, SkillSource::Global).is_ok());
    }

    #[test]
    fn project_skill_with_core_name_without_core_status_remains_loadable() {
        let skill = parse_skill_frontmatter(
            Path::new("/project/.agents/skills/metacognition/SKILL.md"),
            "---\nname: metacognition\ndescription: Explicitly scoped project skill\n---\nBody",
            SkillSource::ProjectLocal {
                worktree_id: SkillScopeId(1),
                worktree_root_name: "project".into(),
            },
        )
        .expect("non-core project skill remains available by explicit scope");
        assert!(!skill.core);
    }

    #[test]
    fn test_parse_valid_skill() {
        let content = r#"---
name: my-skill
description: A test skill for testing purposes
---

# My Skill

## Instructions
Do the thing.
"#;

        let result = parse_skill_frontmatter(
            Path::new("/skills/my-skill/SKILL.md"),
            content,
            SkillSource::Global,
        );
        let skill = result.expect("Should parse successfully");

        assert_eq!(skill.name, "my-skill");
        assert_eq!(skill.description, "A test skill for testing purposes");
        assert_eq!(skill.directory_path, Path::new("/skills/my-skill"));
        // Default: skill is invocable by both model and user.
        assert!(!skill.disable_model_invocation);
    }

    #[test]
    fn test_parse_skill_file_content_returns_body() {
        let content = r#"---
name: my-skill
description: A test skill for testing purposes
---

# My Skill

Do the thing.
"#;

        let (metadata, body) = parse_skill_file_content(content)
            .expect("valid skill content should parse successfully");

        assert_eq!(metadata.name, "my-skill");
        assert_eq!(metadata.description, "A test skill for testing purposes");
        assert_eq!(body.trim(), "# My Skill\n\nDo the thing.");
    }

    #[test]
    fn test_parse_disable_model_invocation_true() {
        let content = r#"---
name: deploy
description: Deploy the application to production.
disable-model-invocation: true
---

Steps to deploy.
"#;

        let skill = parse_skill_frontmatter(
            Path::new("/skills/deploy/SKILL.md"),
            content,
            SkillSource::Global,
        )
        .expect("should parse");
        assert!(skill.disable_model_invocation);
    }

    #[test]
    fn test_parse_disable_model_invocation_explicit_false() {
        let content = r#"---
name: helper
description: A helper skill.
disable-model-invocation: false
---

Help.
"#;

        let skill = parse_skill_frontmatter(
            Path::new("/skills/helper/SKILL.md"),
            content,
            SkillSource::Global,
        )
        .expect("should parse");
        assert!(!skill.disable_model_invocation);
    }

    #[test]
    fn test_parse_missing_frontmatter() {
        let content = "# My Skill\n\nNo frontmatter here.";

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("must start with YAML frontmatter")
        );
    }

    #[test]
    fn test_parse_missing_closing_delimiter() {
        let content = r#"---
name: test
description: Test
# No closing delimiter
"#;

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("missing closing frontmatter delimiter")
        );
    }

    #[test]
    fn test_parse_empty_frontmatter_closing_on_next_line() {
        // An empty frontmatter (closer immediately after the opener) is a real
        // authoring case. Parsing should ultimately fail because the empty YAML
        // doc lacks `name` and `description`, but the error must be the proper
        // YAML/missing-field error rather than "missing closing frontmatter
        // delimiter" — the closer is right there.
        let content = "---\n---\nbody\n";

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        let err = result.unwrap_err();
        let err_chain = format!("{:?}", err);
        assert!(
            !err_chain.contains("missing closing frontmatter delimiter"),
            "Error should NOT be the missing-closer error since the closer is present: {}",
            err_chain
        );
        assert!(
            err_chain.contains("missing field")
                || err_chain.contains("name")
                || err_chain.contains("description")
                || err_chain.contains("Invalid YAML"),
            "Error should mention missing name/description field or invalid YAML: {}",
            err_chain
        );
    }

    #[test]
    fn test_parse_missing_name() {
        let content = r#"---
description: A test skill
---

Content here.
"#;

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        let err = result.unwrap_err();
        let err_chain = format!("{:?}", err);
        assert!(
            err_chain.contains("missing field")
                || err_chain.contains("name")
                || err_chain.contains("Invalid YAML"),
            "Error should mention missing name field or invalid YAML: {}",
            err_chain
        );
    }

    #[test]
    fn test_parse_missing_description() {
        let content = r#"---
name: test-skill
---

Content here.
"#;

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        let err = result.unwrap_err();
        let err_chain = format!("{:?}", err);
        assert!(
            err_chain.contains("missing field")
                || err_chain.contains("description")
                || err_chain.contains("Invalid YAML"),
            "Error should mention missing description field or invalid YAML: {}",
            err_chain
        );
    }

    #[test]
    fn test_parse_name_too_long() {
        let long_name = "a".repeat(65);
        let content = format!(
            r#"---
name: {long_name}
description: Test
---

Content.
"#
        );

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            &content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        let expected = format!("at most {MAX_SKILL_NAME_LEN} characters");
        assert!(result.unwrap_err().to_string().contains(&expected));
    }

    #[test]
    fn test_parse_name_invalid_chars() {
        let content = r#"---
name: My_Skill
description: Test
---

Content.
"#;

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("lowercase letters, numbers, and hyphens")
        );
    }

    #[test]
    fn test_slugify_basic() {
        assert_eq!(
            slugify_skill_name("My Cool Skill").as_deref(),
            Some("my-cool-skill")
        );
    }

    #[test]
    fn test_slugify_strips_invalid_chars() {
        // Punctuation is dropped; spaces between words still produce dashes.
        // `Hello,` → `hello`, then `␣` → `-`, then `World!` → `world`, etc.
        assert_eq!(
            slugify_skill_name("Hello, World! (v2)").as_deref(),
            Some("hello-world-v2")
        );
    }

    #[test]
    fn test_slugify_drops_punctuation_in_middle_no_spaces() {
        // Punctuation between alphanumerics is dropped entirely — it does
        // NOT become a dash. Only user-written spaces become dashes.
        assert_eq!(slugify_skill_name("foo!bar").as_deref(), Some("foobar"));
        assert_eq!(slugify_skill_name("foo?bar").as_deref(), Some("foobar"));
        assert_eq!(slugify_skill_name("foo%bar").as_deref(), Some("foobar"));
        assert_eq!(slugify_skill_name("100%sure").as_deref(), Some("100sure"));
        assert_eq!(
            slugify_skill_name("what's that").as_deref(),
            Some("whats-that")
        );
        // `&` is special-cased to become `and` — see
        // `test_slugify_ampersand_becomes_and` for the full coverage.
        assert_eq!(
            slugify_skill_name("don't&won't").as_deref(),
            Some("dont-and-wont")
        );
    }

    #[test]
    fn test_slugify_ampersand_becomes_and() {
        // No spaces around `&`.
        assert_eq!(
            slugify_skill_name("foo&bar").as_deref(),
            Some("foo-and-bar")
        );
        assert_eq!(
            slugify_skill_name("rock&roll").as_deref(),
            Some("rock-and-roll")
        );
        // Spaces around `&`: collapses to a single dash on each side.
        assert_eq!(
            slugify_skill_name("foo & bar").as_deref(),
            Some("foo-and-bar")
        );
        // Asymmetric spacing.
        assert_eq!(
            slugify_skill_name("foo& bar").as_deref(),
            Some("foo-and-bar")
        );
        assert_eq!(
            slugify_skill_name("foo &bar").as_deref(),
            Some("foo-and-bar")
        );
        // Leading/trailing `&`: the substituted spaces become leading/
        // trailing dashes which then get trimmed.
        assert_eq!(slugify_skill_name("&foo").as_deref(), Some("and-foo"));
        assert_eq!(slugify_skill_name("foo&").as_deref(), Some("foo-and"));
        // `&` alone slugifies to the word `and`, not to `None`.
        assert_eq!(slugify_skill_name("&").as_deref(), Some("and"));
        assert_eq!(slugify_skill_name(" & ").as_deref(), Some("and"));
        // Multiple `&`s with various spacing all collapse properly.
        assert_eq!(slugify_skill_name("&&").as_deref(), Some("and-and"));
        assert_eq!(
            slugify_skill_name("foo & & bar").as_deref(),
            Some("foo-and-and-bar")
        );
        // Mixed with other punctuation (other punctuation is still dropped).
        assert_eq!(slugify_skill_name("AT&T").as_deref(), Some("at-and-t"));
        assert_eq!(slugify_skill_name("Q&A!").as_deref(), Some("q-and-a"));
    }

    #[test]
    fn test_slugify_punctuation_surrounded_by_spaces() {
        // `foo ! bar` → `foo-bar`: the two spaces would each produce a
        // dash, but consecutive dashes are collapsed.
        assert_eq!(slugify_skill_name("foo ! bar").as_deref(), Some("foo-bar"));
        assert_eq!(slugify_skill_name("foo ? bar").as_deref(), Some("foo-bar"));
        assert_eq!(
            slugify_skill_name("100 % sure").as_deref(),
            Some("100-sure")
        );
        assert_eq!(
            slugify_skill_name("foo @ bar @ baz").as_deref(),
            Some("foo-bar-baz")
        );
    }

    #[test]
    fn test_slugify_punctuation_adjacent_to_space() {
        // `foo! bar` and `foo !bar` both produce `foo-bar` — the
        // punctuation contributes nothing, the single space contributes
        // the dash.
        assert_eq!(slugify_skill_name("foo! bar").as_deref(), Some("foo-bar"));
        assert_eq!(slugify_skill_name("foo !bar").as_deref(), Some("foo-bar"));
        assert_eq!(slugify_skill_name("foo? bar").as_deref(), Some("foo-bar"));
    }

    #[test]
    fn test_slugify_leading_and_trailing_punctuation() {
        // Punctuation at the edges is dropped; there's no leading/trailing
        // dash to trim because the punctuation never became a dash in the
        // first place.
        assert_eq!(slugify_skill_name("!foo").as_deref(), Some("foo"));
        assert_eq!(slugify_skill_name("foo!").as_deref(), Some("foo"));
        assert_eq!(slugify_skill_name("!!!foo!!!").as_deref(), Some("foo"));
        assert_eq!(slugify_skill_name("?foo?").as_deref(), Some("foo"));
        assert_eq!(slugify_skill_name("...foo...").as_deref(), Some("foo"));
    }

    #[test]
    fn test_slugify_only_punctuation_returns_none() {
        assert_eq!(slugify_skill_name("!!!"), None);
        assert_eq!(slugify_skill_name("?@$"), None);
        assert_eq!(slugify_skill_name("()[]{}"), None);
        assert_eq!(slugify_skill_name(".,;:"), None);
    }

    #[test]
    fn test_slugify_mixed_punctuation_spaces_and_dashes() {
        // A messy realistic input: combination of punctuation, spaces,
        // existing dashes, and casing.
        assert_eq!(
            slugify_skill_name("  -- Hello, World!! -- ").as_deref(),
            Some("hello-world")
        );
        assert_eq!(
            slugify_skill_name("C++ vs. Rust?").as_deref(),
            Some("c-vs-rust")
        );
        assert_eq!(
            slugify_skill_name("v1.2.3-beta").as_deref(),
            Some("v123-beta")
        );
    }

    #[test]
    fn test_slugify_underscores_are_dropped() {
        // Underscores aren't a valid skill-name character and aren't
        // separators — only spaces become dashes — so underscores get
        // dropped entirely.
        assert_eq!(slugify_skill_name("foo_bar").as_deref(), Some("foobar"));
        assert_eq!(slugify_skill_name("FOO_BAR").as_deref(), Some("foobar"));
        assert_eq!(
            slugify_skill_name("snake_case style").as_deref(),
            Some("snakecase-style")
        );
    }

    #[test]
    fn test_slugify_collapses_consecutive_dashes() {
        assert_eq!(
            slugify_skill_name("foo   ---  bar").as_deref(),
            Some("foo-bar")
        );
    }

    #[test]
    fn test_slugify_trims_leading_and_trailing_dashes() {
        assert_eq!(slugify_skill_name("---foo---").as_deref(), Some("foo"));
        assert_eq!(slugify_skill_name("  foo  ").as_deref(), Some("foo"));
    }

    #[test]
    fn test_slugify_lowercases() {
        assert_eq!(slugify_skill_name("FOO BAR").as_deref(), Some("foo-bar"));
        assert_eq!(
            slugify_skill_name("MyCoolSkill").as_deref(),
            Some("mycoolskill")
        );
    }

    #[test]
    fn test_slugify_strips_non_ascii_letters() {
        // Non-ASCII chars are replaced with `-`, then collapsed.
        assert_eq!(slugify_skill_name("abc\u{00e9}").as_deref(), Some("abc"));
        assert_eq!(slugify_skill_name("\u{4e2d}\u{6587}"), None);
    }

    #[test]
    fn test_slugify_returns_none_for_empty_or_unmappable() {
        assert_eq!(slugify_skill_name(""), None);
        assert_eq!(slugify_skill_name("   "), None);
        assert_eq!(slugify_skill_name("!!!"), None);
        assert_eq!(slugify_skill_name("---"), None);
    }

    #[test]
    fn test_slugify_truncates_long_inputs() {
        let input = "a".repeat(200);
        let slug = slugify_skill_name(&input).expect("should slugify");
        assert_eq!(slug.len(), MAX_SKILL_NAME_LEN);
        assert!(slug.chars().all(|c| c == 'a'));
    }

    #[test]
    fn test_slugify_truncation_does_not_leave_trailing_dash() {
        // The 64th byte lands on a `-`, which we must strip post-truncation.
        let mut input = "a".repeat(63);
        input.push_str(" extra");
        let slug = slugify_skill_name(&input).expect("should slugify");
        assert!(!slug.ends_with('-'));
        assert!(slug.len() <= MAX_SKILL_NAME_LEN);
    }

    #[test]
    fn test_slugify_output_passes_validate_name() {
        for input in [
            "My Cool Skill",
            "Hello, World!",
            "---foo---",
            "123 abc",
            "a".repeat(200).as_str(),
        ] {
            let slug = slugify_skill_name(input).expect("should slugify");
            validate_name(&slug).unwrap_or_else(|err| {
                panic!("slug {slug:?} from {input:?} failed validation: {err}")
            });
        }
    }

    #[test]
    fn test_parse_unicode_description_at_limit_loads_without_warning() {
        let description = "中".repeat(MAX_SKILL_DESCRIPTION_LEN);
        let content = format!(
            r#"---
name: test
description: {description}
---

Content.
"#
        );

        let skill = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            &content,
            SkillSource::Global,
        )
        .expect("descriptions at the character limit should load without a warning");

        assert_eq!(skill.description, description);
        assert!(skill.load_warnings.is_empty());
    }

    #[test]
    fn test_parse_description_too_long_loads_with_warning() {
        let long_desc = "中".repeat(MAX_SKILL_DESCRIPTION_LEN + 1);
        let content = format!(
            r#"---
name: test
description: {long_desc}
---

Content.
"#
        );

        let skill = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            &content,
            SkillSource::Global,
        )
        .expect("long descriptions should load with a warning");

        assert_eq!(skill.description, long_desc);
        assert_eq!(skill.load_warnings.len(), 1);
        assert_eq!(
            skill.load_warnings[0],
            SkillLoadWarning::DescriptionTooLong {
                actual_len: MAX_SKILL_DESCRIPTION_LEN + 1,
                max_len: MAX_SKILL_DESCRIPTION_LEN,
            }
        );
    }

    #[test]
    fn test_audience_frontmatter_field_round_trips() {
        let tagged = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            "---\nname: test\ndescription: A tagged skill.\naudience: platform\n---\n\nContent.\n",
            SkillSource::Global,
        )
        .expect("tagged skill should load");

        assert_eq!(tagged.audience.as_deref(), Some("platform"));
        assert!(tagged.load_warnings.is_empty());

        let untagged = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            "---\nname: test\ndescription: An untagged skill.\n---\n\nContent.\n",
            SkillSource::Global,
        )
        .expect("untagged skill should load");

        assert_eq!(untagged.audience, None);
    }

    #[test]
    fn test_parse_skill_file_content_rejects_description_too_long() {
        let long_desc = "中".repeat(MAX_SKILL_DESCRIPTION_LEN + 1);
        let content = format!(
            r#"---
name: test
description: {long_desc}
---

Content.
"#
        );

        let result = parse_skill_file_content(&content);
        assert!(result.is_err());
        let expected = format!("at most {MAX_SKILL_DESCRIPTION_LEN} characters");
        assert!(result.unwrap_err().to_string().contains(&expected));
    }

    #[test]
    fn test_parse_empty_description() {
        let content = r#"---
name: test
description: ""
---

Content.
"#;

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("cannot be empty"));
    }

    #[test]
    fn test_parse_file_too_large() {
        let large_content = format!(
            r#"---
name: test
description: Test skill
---

{}"#,
            "x".repeat(MAX_SKILL_FILE_SIZE + 1)
        );

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            &large_content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("exceeds maximum"));
    }

    #[test]
    fn test_parse_empty_body_after_frontmatter() {
        let content = r#"---
name: minimal-skill
description: A skill with no body content
---
"#;

        let result = parse_skill_frontmatter(
            Path::new("/skills/minimal/SKILL.md"),
            content,
            SkillSource::Global,
        );

        let skill = result.expect("Empty body should be allowed");
        assert_eq!(skill.name, "minimal-skill");
        assert_eq!(skill.description, "A skill with no body content");
    }

    #[test]
    fn test_parse_whitespace_only_body() {
        let content = "---\nname: whitespace-skill\ndescription: Test\n---\n\n   \n\n   \n";

        let result = parse_skill_frontmatter(
            Path::new("/skills/ws/SKILL.md"),
            content,
            SkillSource::Global,
        );

        let skill = result.expect("Whitespace-only body should be allowed");
        assert_eq!(skill.name, "whitespace-skill");
    }

    #[test]
    fn test_parse_skill_with_crlf_line_endings() {
        let content = "---\r\nname: crlf-skill\r\ndescription: A skill with CRLF line endings\r\n---\r\n\r\n# CRLF Skill\r\n\r\nDo the thing.\r\n";

        let result = parse_skill_frontmatter(
            Path::new("/skills/crlf-skill/SKILL.md"),
            content,
            SkillSource::Global,
        );
        let skill = result.expect("CRLF document should parse successfully");

        assert_eq!(skill.name, "crlf-skill");
        assert_eq!(skill.description, "A skill with CRLF line endings");
    }

    #[test]
    fn test_parse_skill_with_mixed_line_endings() {
        let content = "---\r\nname: mixed-skill\r\ndescription: Frontmatter uses CRLF, body uses LF\r\n---\r\n\n# Mixed Skill\n\nBody uses LF only.\n";

        let result = parse_skill_frontmatter(
            Path::new("/skills/mixed-skill/SKILL.md"),
            content,
            SkillSource::Global,
        );
        let skill = result.expect("Mixed line endings should parse successfully");

        assert_eq!(skill.name, "mixed-skill");
        assert_eq!(skill.description, "Frontmatter uses CRLF, body uses LF");
    }

    #[test]
    fn test_parse_rejects_closing_delimiter_with_trailing_chars() {
        // The only `---` after the opener has trailing junk on the same line,
        // so it isn't a valid closing delimiter and parsing must error.
        let content = "---\nname: foo\ndescription: bar\n---trailing-junk\nbody content\n";

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("missing closing frontmatter delimiter")
        );
    }

    #[test]
    fn test_parse_accepts_only_truly_terminated_closing_delimiter() {
        // The first `---trailing` appears inside a quoted YAML string and is
        // NOT alone on its line, so it must not be treated as the closer.
        // The real closer comes later as `\n---\n`.
        let content = "---\nname: skill-name\ndescription: A real description\nsummary: \"---trailing\"\n---\nbody content\n";

        let skill = parse_skill_frontmatter(
            Path::new("/skills/skill-name/SKILL.md"),
            content,
            SkillSource::Global,
        )
        .expect("Should pick the truly-terminated closing delimiter");

        assert_eq!(skill.name, "skill-name");
        assert_eq!(skill.description, "A real description");
    }

    #[test]
    fn test_parse_accepts_four_dashes_as_invalid_closer() {
        // A line of four dashes is NOT a valid closing delimiter; with no
        // valid closer following, parsing must error.
        let content = "---\nname: foo\ndescription: bar\n----\nbody content\n";

        let result = parse_skill_frontmatter(
            Path::new("/skills/test/SKILL.md"),
            content,
            SkillSource::Global,
        );
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("missing closing frontmatter delimiter")
        );
    }

    #[gpui::test]
    async fn test_load_skills_from_empty_directory(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree("/skills", serde_json::json!({})).await;

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await;
        assert!(results.is_empty());
    }

    #[gpui::test]
    async fn test_load_single_skill(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "my-skill": {
                    "SKILL.md": "---\nname: my-skill\ndescription: Test skill\n---\n\n# Instructions\nDo stuff."
                }
            }),
        )
        .await;

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await;

        assert_eq!(results.len(), 1);
        let skill = results[0].as_ref().expect("Should load successfully");
        assert_eq!(skill.name, "my-skill");
        assert_eq!(skill.description, "Test skill");
    }

    #[gpui::test]
    async fn test_load_symlinked_skill_directory(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/external/my-skill",
            serde_json::json!({
                "SKILL.md": "---\nname: my-skill\ndescription: Symlinked skill\n---\n\n# Instructions"
            }),
        )
        .await;
        fs.create_dir(Path::new("/skills")).await.unwrap();
        fs.create_symlink(
            Path::new("/skills/my-skill"),
            PathBuf::from("/external/my-skill"),
        )
        .await
        .unwrap();

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await;

        assert_eq!(results.len(), 1);
        let skill = results[0].as_ref().expect("Should load successfully");
        assert_eq!(skill.name, "my-skill");
        assert_eq!(skill.description, "Symlinked skill");
        assert_eq!(
            skill.skill_file_path,
            Path::new("/skills/my-skill/SKILL.md")
        );
    }

    #[gpui::test]
    async fn test_load_nested_skills(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "skill-one": {
                    "SKILL.md": "---\nname: skill-one\ndescription: First skill\n---\n\nContent one"
                },
                "skill-two": {
                    "SKILL.md": "---\nname: skill-two\ndescription: Second skill\n---\n\nContent two"
                }
            }),
        )
        .await;

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await;

        assert_eq!(results.len(), 2);
        let names: Vec<&str> = results
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .map(|s| s.name.as_str())
            .collect();
        assert!(names.contains(&"skill-one"));
        assert!(names.contains(&"skill-two"));
    }

    #[gpui::test]
    async fn test_load_skills_returns_results_sorted_by_path(cx: &mut TestAppContext) {
        // `apply_skill_overrides` resolves same-source name collisions
        // by keeping the first entry in iteration order. Without a
        // stable sort here, the result depends on `fs.read_dir`, which
        // is OS/filesystem-dependent. Assert the contract: results
        // come back sorted by skill file path regardless of insertion
        // order.
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "charlie": {
                    "SKILL.md": "---\nname: charlie\ndescription: C\n---\n\nC"
                },
                "alpha": {
                    "SKILL.md": "---\nname: alpha\ndescription: A\n---\n\nA"
                },
                "bravo": {
                    "SKILL.md": "---\nname: bravo\ndescription: B\n---\n\nB"
                },
                "delta": {
                    "SKILL.md": "No frontmatter, will fail"
                },
            }),
        )
        .await;

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await;

        assert_eq!(results.len(), 4);

        let paths: Vec<PathBuf> = results
            .iter()
            .map(|r| match r {
                Ok(skill) => skill.skill_file_path.clone(),
                Err(error) => error.path.clone(),
            })
            .collect();

        let mut expected = paths.clone();
        expected.sort();
        assert_eq!(paths, expected);
    }

    #[gpui::test]
    async fn test_load_ignores_non_skill_files(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "my-skill": {
                    "SKILL.md": "---\nname: my-skill\ndescription: Test\n---\n\nContent"
                },
                "not-a-skill.txt": "This is not a skill",
                "some-dir": {
                    "other-file.md": "Not a SKILL.md"
                }
            }),
        )
        .await;

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await;

        assert_eq!(results.len(), 1);
        let skill = results[0].as_ref().expect("Should load successfully");
        assert_eq!(skill.name, "my-skill");
    }

    #[gpui::test]
    async fn test_load_returns_errors_for_invalid_skills(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "valid-skill": {
                    "SKILL.md": "---\nname: valid-skill\ndescription: Valid\n---\n\nContent"
                },
                "invalid-skill": {
                    "SKILL.md": "No frontmatter here"
                }
            }),
        )
        .await;

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await;

        assert_eq!(results.len(), 2);

        let (successes, errors): (Vec<_>, Vec<_>) = results.iter().partition(|r| r.is_ok());

        assert_eq!(successes.len(), 1);
        assert_eq!(errors.len(), 1);

        let error = errors[0].as_ref().unwrap_err();
        assert!(error.path.to_string_lossy().contains("invalid-skill"));
    }

    #[gpui::test]
    async fn test_load_from_nonexistent_directory(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/nonexistent"),
            SkillSource::Global,
        )
        .await;

        assert!(results.is_empty());
    }

    #[gpui::test]
    async fn test_load_from_existing_non_directory(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_file(Path::new("/not-a-directory"), b"file".to_vec())
            .await;

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/not-a-directory"),
            SkillSource::Global,
        )
        .await;

        assert_eq!(results.len(), 1);
        let error = results[0].as_ref().unwrap_err();
        assert_eq!(error.path, Path::new("/not-a-directory"));
        assert!(error.message.contains("not a directory"));
    }

    #[gpui::test]
    async fn test_authoritative_load_preserves_non_directory_error(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_file(Path::new("/not-a-directory"), b"file".to_vec())
            .await;

        let results =
            load_authoritative_global_skills(&(fs as Arc<dyn Fs>), Path::new("/not-a-directory"))
                .await;

        assert!(results.iter().any(|result| matches!(
            result,
            Err(error) if error.path == Path::new("/not-a-directory")
                && error.message.contains("not a directory")
        )));
    }

    #[gpui::test]
    async fn test_source_filter_preserves_global_root_error(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.create_dir(Path::new("/authored")).await.unwrap();
        fs.create_dir(Path::new("/metacognition")).await.unwrap();
        fs.insert_file(Path::new("/metacognition/skills"), b"file".to_vec())
            .await;
        let global_dir = Path::new("/metacognition/skills");

        let results = load_global_skills_from_source(
            &(fs as Arc<dyn Fs>),
            global_dir,
            Some(Path::new("/authored")),
        )
        .await;

        assert!(results.iter().any(|result| matches!(
            result,
            Err(error) if error.path == global_dir
                && error.message.contains("not a directory")
        )));
    }

    #[test]
    fn test_skill_summary_from_skill() {
        let skill = Skill {
            name: "test-skill".to_string(),
            description: "A test description".to_string(),
            source: SkillSource::Global,
            directory_path: PathBuf::from("/skills/test-skill"),
            skill_file_path: PathBuf::from("/skills/test-skill/SKILL.md"),
            load_warnings: Vec::new(),
            disable_model_invocation: false,
            dependencies: Vec::new(),
            core: false,
            audience: None,
        };

        let summary = SkillSummary::from(&skill);
        assert_eq!(summary.name, "test-skill");
        assert_eq!(summary.description, "A test description");
        assert_eq!(summary.location, "/skills/test-skill/SKILL.md");
    }

    #[gpui::test]
    async fn test_nested_skill_md_inside_skill_resources_is_not_loaded(cx: &mut TestAppContext) {
        // We only look at immediate children of the skills root, so a
        // `SKILL.md` nested inside a skill's resources directory cannot
        // accidentally be picked up as a separate skill.
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "outer": {
                    "SKILL.md": "---\nname: outer\ndescription: Outer skill\n---\n\nBody",
                    "references": {
                        "SKILL.md": "---\nname: bogus-inner\ndescription: Should not load\n---\n\nBody"
                    },
                },
            }),
        )
        .await;

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await;

        let names: Vec<&str> = results
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, vec!["outer"]);
    }

    #[gpui::test]
    async fn test_load_oversized_skill_file_short_circuits(cx: &mut TestAppContext) {
        // A `SKILL.md` whose size exceeds `MAX_SKILL_FILE_SIZE` must be
        // rejected via metadata before we read its contents into memory.
        // Otherwise a stray multi-GB file dropped into a skill directory
        // would OOM the application before `parse_skill`'s size check fires.
        let fs = FakeFs::new(cx.executor());
        let oversized_body = "x".repeat(MAX_SKILL_FILE_SIZE + 1);
        let oversized_content = format!(
            "---\nname: huge\ndescription: Too big\n---\n\n{}",
            oversized_body
        );
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "huge": {
                    "SKILL.md": oversized_content,
                }
            }),
        )
        .await;

        let results = load_skills_from_directory(
            &(fs as Arc<dyn Fs>),
            Path::new("/skills"),
            SkillSource::Global,
        )
        .await;

        assert_eq!(results.len(), 1);
        let err = results[0].as_ref().expect_err("Oversized file must error");
        assert!(
            err.message.contains("exceeds maximum size"),
            "unexpected error message: {}",
            err.message
        );
    }

    #[gpui::test]
    async fn test_load_skill_frontmatter_parses_metadata_without_body(cx: &mut TestAppContext) {
        // `load_skill_frontmatter` should read just enough of the file to
        // parse the frontmatter and return a `Skill` with name/description/
        // disable_model_invocation populated. The body is intentionally not
        // surfaced; callers go through `read_skill_body` for that.
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "my-skill": {
                    "SKILL.md": "---\nname: my-skill\ndescription: A skill for tests\ndisable-model-invocation: true\n---\n\n# Body\n\nLots of body text here.\n"
                }
            }),
        )
        .await;

        let skill = load_skill_frontmatter(
            fs as Arc<dyn Fs>,
            PathBuf::from("/skills/my-skill/SKILL.md"),
            SkillSource::Global,
        )
        .await
        .expect("frontmatter should parse");

        assert_eq!(skill.name, "my-skill");
        assert_eq!(skill.description, "A skill for tests");
        assert!(skill.disable_model_invocation);
        assert_eq!(
            skill.skill_file_path,
            PathBuf::from("/skills/my-skill/SKILL.md")
        );
        assert_eq!(skill.directory_path, PathBuf::from("/skills/my-skill"));
    }

    #[gpui::test]
    async fn test_read_skill_body_returns_trimmed_body(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "my-skill": {
                    "SKILL.md": "---\nname: my-skill\ndescription: Test skill\n---\n\n# Instructions\n\nDo the thing.\n\n"
                }
            }),
        )
        .await;

        let body = read_skill_body(fs.as_ref(), Path::new("/skills/my-skill/SKILL.md"))
            .await
            .expect("body should load");

        // Trimmed: no leading blank line after the closing `---`, and no
        // trailing whitespace.
        assert_eq!(body, "# Instructions\n\nDo the thing.");
    }

    #[gpui::test]
    async fn test_read_skill_body_accepts_description_too_long(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        let long_desc = "a".repeat(MAX_SKILL_DESCRIPTION_LEN + 1);
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "long-description": {
                    "SKILL.md": format!("---\nname: long-description\ndescription: {long_desc}\n---\n\nBody")
                }
            }),
        )
        .await;

        let body = read_skill_body(fs.as_ref(), Path::new("/skills/long-description/SKILL.md"))
            .await
            .expect("body should load despite description-length warning");

        assert_eq!(body, "Body");
    }

    #[gpui::test]
    async fn test_read_skill_body_for_skill_without_body(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "empty": {
                    "SKILL.md": "---\nname: empty\ndescription: No body\n---\n"
                }
            }),
        )
        .await;

        let body = read_skill_body(fs.as_ref(), Path::new("/skills/empty/SKILL.md"))
            .await
            .expect("body should load");

        assert!(body.is_empty(), "expected empty body, got: {body:?}");
    }

    #[test]
    fn is_agents_skills_path_simple_positive() {
        assert!(is_agents_skills_path(Path::new(
            "foo/.agents/skills/my-skill/SKILL.md"
        )));
    }

    #[test]
    fn is_agents_skills_path_simple_negative() {
        assert!(!is_agents_skills_path(Path::new("foo/bar/baz")));
    }

    #[test]
    fn is_agents_skills_path_double_agents() {
        // `foo/.agents/.agents/skills` contains a `.agents/skills` pair at
        // depths 2-3. Any-depth matching catches it; this is intentional, so
        // a `.agents/skills` directory the user wasn't expecting to be
        // touched still prompts for confirmation.
        assert!(is_agents_skills_path(Path::new(
            "foo/.agents/.agents/skills"
        )));
    }

    #[test]
    fn is_agents_skills_path_agents_without_skills() {
        assert!(!is_agents_skills_path(Path::new("foo/.agents/other")));
    }

    #[test]
    fn is_agents_skills_path_at_start() {
        assert!(is_agents_skills_path(Path::new(".agents/skills")));
    }

    #[test]
    fn is_agents_skills_path_trailing_agents() {
        assert!(!is_agents_skills_path(Path::new("foo/.agents")));
    }

    #[test]
    fn is_agents_skills_path_deep_match() {
        // Any-depth matching: nested `.agents/skills` directories — e.g.
        // inside vendored sources — are flagged too. We prefer the extra
        // prompt over silently letting the agent edit something named
        // `.agents/skills`.
        assert!(is_agents_skills_path(Path::new("a/b/.agents/skills/x.txt")));
        assert!(is_agents_skills_path(Path::new(
            "some/random/place/.agents/skills/foo"
        )));
    }

    #[test]
    fn is_agents_skills_path_absolute() {
        // Absolute paths into a project-local `.agents/skills/` are caught
        // by the same consecutive-component match.
        assert!(is_agents_skills_path(Path::new(
            "/Users/foo/project/.agents/skills/my-skill/SKILL.md"
        )));
        assert!(!is_agents_skills_path(Path::new("/etc/hosts")));
    }

    #[test]
    fn is_agents_skills_path_case_insensitive() {
        // Filesystems on macOS/Windows are case-insensitive by default; the
        // classifier must agree.
        assert!(is_agents_skills_path(Path::new(".AGENTS/skills/foo")));
        assert!(is_agents_skills_path(Path::new(".agents/SKILLS/foo")));
        assert!(is_agents_skills_path(Path::new(
            "project/.AGENTS/SKILLS/foo"
        )));
    }

    #[test]
    fn validate_name_accepts_valid_names() {
        assert!(validate_name("draft-pr").is_ok());
        assert!(validate_name("a").is_ok());
        assert!(validate_name("skill1").is_ok());
        assert!(validate_name(&"a".repeat(MAX_SKILL_NAME_LEN)).is_ok());
    }

    #[test]
    fn validate_name_rejects_empty() {
        assert!(validate_name("").is_err());
    }

    #[test]
    fn validate_name_rejects_uppercase() {
        assert!(validate_name("Draft-PR").is_err());
    }

    #[test]
    fn validate_name_rejects_leading_and_trailing_hyphens() {
        assert!(validate_name("-draft").is_err());
        assert!(validate_name("draft-").is_err());
    }

    #[test]
    fn validate_name_rejects_invalid_chars() {
        assert!(validate_name("draft_pr").is_err());
        assert!(validate_name("draft pr").is_err());
        assert!(validate_name("draft.pr").is_err());
    }

    #[test]
    fn validate_name_rejects_too_long() {
        assert!(validate_name(&"a".repeat(MAX_SKILL_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn validate_description_accepts_valid() {
        assert!(validate_description("A useful skill").is_ok());
    }

    #[test]
    fn validate_description_rejects_empty_and_whitespace_only() {
        assert!(validate_description("").is_err());
        assert!(validate_description("   ").is_err());
        assert!(validate_description("\t\n ").is_err());
    }

    #[test]
    fn validate_description_rejects_too_long() {
        assert!(validate_description(&"a".repeat(MAX_SKILL_DESCRIPTION_LEN + 1)).is_err());
    }

    #[test]
    fn validate_description_length_is_measured_in_characters() {
        let description = "中".repeat(MAX_SKILL_DESCRIPTION_LEN);
        assert!(description.len() > MAX_SKILL_DESCRIPTION_LEN);
        assert!(validate_description(&description).is_ok());

        let description = "中".repeat(MAX_SKILL_DESCRIPTION_LEN + 1);
        assert!(validate_description(&description).is_err());
    }

    #[test]
    fn slugify_output_always_passes_validate_name() {
        for input in [
            "foo",
            "Foo Bar",
            "rock & roll",
            "---weird---",
            "a".repeat(200).as_str(),
        ] {
            if let Some(slug) = slugify_skill_name(input) {
                assert!(
                    validate_name(&slug).is_ok(),
                    "slug {slug:?} from {input:?} failed validate_name"
                );
            }
        }
    }

    #[test]
    fn gemba_evidence_contract_is_in_bundled_core_body() {
        assert!(is_core_skill(GEMBA_WALK_SKILL_NAME));
        let (_, body) = shipped_skill_seed()
            .iter()
            .find(|(name, _)| *name == GEMBA_WALK_SKILL_NAME)
            .expect("core gemba-walk seed exists");
        for heading in [
            "## Skill-change evidence contract",
            "### A. Evidence ladder",
            "### B. Read/write identity matrix",
            "### C. Stable-tree and cleanup receipts",
        ] {
            assert!(
                body.contains(heading),
                "bundled core body missing {heading}"
            );
        }
    }

    // zed-kask: Shipped skills (authored in .agents/skills/) must parse
    // cleanly via the strict `validate_description` path (hard-rejects
    // >1024-byte descriptions). This is a deliberate deviation from the
    // disk-loaded path (`parse_skill_file_content_for_loading`), which
    // accepts long descriptions with no warning — see
    // `test_parse_description_too_long_loads_with_warning`. The rationale:
    // shipped skills are authored by us and should meet the strict bar;
    // user-installed skills on disk get the lenient path. This test pins
    // that contract so a shipped skill with an over-long description can't
    // silently regress — it will fail this test AND fail the build-time
    // check in `build.rs`.
    #[test]
    fn shipped_skill_seed_all_parse_without_errors() {
        let seed = shipped_skill_seed();
        // Sanity: we ship more than a handful of skills.
        assert!(
            seed.len() > 10,
            "expected the shipped skill seed to include the kask catalog, got {}",
            seed.len()
        );
        // Every shipped skill must parse cleanly. If a skill is missing
        // from this list, check the test output for a parse warning.
        let known_skills = [
            "bug-hunt",
            "metacognition",
            "pragmatic-semantics",
            "pragmatic-cybernetics",
            "tdd",
        ];
        let parsed_names: std::collections::HashSet<&str> =
            seed.iter().map(|(name, _)| *name).collect();
        // Every authored skill ships to every install (operator ruling
        // 2026-09-26): the payload is exactly the `.agents/skills/` tree.
        let authored_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.agents/skills");
        let authored: std::collections::HashSet<String> = std::fs::read_dir(&authored_dir)
            .expect("authored skills directory")
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().join(SKILL_FILE_NAME).is_file())
            .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
            .collect();
        let payload: std::collections::HashSet<String> =
            parsed_names.iter().map(|name| name.to_string()).collect();
        assert_eq!(
            payload, authored,
            "the shipped payload must contain every authored skill and nothing else"
        );
        for name in known_skills {
            assert!(
                parsed_names.contains(name),
                "shipped skill '{name}' is missing from the seed payload — \
                 most likely cause: description exceeds {MAX_SKILL_DESCRIPTION_LEN} bytes \
                 (caught at build time) or the SKILL.md was removed from .agents/skills/."
            );
        }
        // Every shipped SKILL.md must parse cleanly (frontmatter valid,
        // description within the strict limit).
        for (name, content) in seed {
            let (metadata, _body) = extract_frontmatter(content)
                .unwrap_or_else(|e| panic!("shipped skill '{name}' failed to parse: {e}"));
            validate_name(&metadata.name)
                .unwrap_or_else(|e| panic!("shipped skill '{name}' has invalid name: {e}"));
            validate_description(&metadata.description)
                .unwrap_or_else(|e| panic!("shipped skill '{name}' has invalid description: {e}"));
        }
    }

    // Seeding materialises the shipped SKILL.md files to disk so the catalog
    // is built from disk (editable, no compiled-in runtime source). Pins:
    // - a missing skill is written;
    // - an existing USER (non-core) skill is never overwritten (user edits are
    //   sovereign). Core skills are always overwritten — that contract is
    //   pinned by `test_seed_shipped_skills_overwrites_core_skills`.
    #[gpui::test]
    async fn test_seed_shipped_skills_writes_missing_and_preserves_existing(
        cx: &mut TestAppContext,
    ) {
        let fs = FakeFs::new(cx.executor());
        fs.create_dir(Path::new("/skills")).await.unwrap();

        seed_shipped_skills(fs.as_ref(), Path::new("/skills")).await;

        // A known shipped USER (non-core) skill must be present on disk after
        // seeding. `hypothesis-testing` is non-core, so user edits to it are
        // sovereign and must survive re-seeding.
        let user_skill = Path::new("/skills/hypothesis-testing/SKILL.md");
        assert!(
            fs.is_file(user_skill).await,
            "shipped skill 'hypothesis-testing' should be seeded to disk"
        );

        // Overwrite the seeded file with a user edit, then re-seed. The
        // user edit must survive — seeding never clobbers existing files.
        fs.write(
            user_skill,
            b"---\nname: hypothesis-testing\ndescription: My custom edit\n---\n",
        )
        .await
        .unwrap();
        seed_shipped_skills(fs.as_ref(), Path::new("/skills")).await;
        let content = fs.load(user_skill).await.unwrap();
        assert!(
            content.contains("My custom edit"),
            "user edit to a shipped user skill must survive re-seeding; got: {content}"
        );
    }

    #[test]
    fn test_parse_skill_frontmatter_accepts_core_skill_with_reserved_name() {
        // A legitimate core skill (frontmatter `core: true`) bearing a
        // reserved name must pass — it is the only kind of skill allowed
        // to use a reserved name.
        let content =
            "---\nname: metacognition\ncore: true\ndescription: Legitimate core skill\n---\nbody\n";
        let skill = parse_skill_frontmatter(
            Path::new("/skills/metacognition/SKILL.md"),
            content,
            SkillSource::Global,
        )
        .expect("core skill with reserved name must be accepted");
        assert_eq!(skill.name, "metacognition");
        assert!(skill.core);
    }

    #[test]
    fn retired_review_package_is_rejected_with_a_teaching_error() {
        let content = "---\nname: algedonic-review\ndescription: Legacy package\n---\nbody\n";
        let error = parse_skill_frontmatter(
            Path::new("/skills/algedonic-review/SKILL.md"),
            content,
            SkillSource::Global,
        )
        .expect_err("a legacy package must not remain selectable");
        assert!(error.to_string().contains(GEMBA_WALK_SKILL_NAME));
        assert!(error.to_string().contains("retired migration alias"));
    }

    #[test]
    fn retired_review_skill_id_resolves_to_the_canonical_identity() {
        assert_eq!(
            canonical_skill_name(LEGACY_ALGEDONIC_REVIEW_SKILL_NAME),
            GEMBA_WALK_SKILL_NAME
        );
        assert_eq!(
            canonical_skill_name(GEMBA_WALK_SKILL_NAME),
            GEMBA_WALK_SKILL_NAME
        );
        assert_eq!(canonical_skill_name("another-skill"), "another-skill");
    }

    #[test]
    fn test_is_reserved_skill_name_covers_core_and_legacy_names() {
        // Core names are reserved, and the retired review ID remains reserved
        // so a project-local package cannot shadow its migration alias.
        assert!(is_reserved_skill_name("metacognition"));
        assert!(is_reserved_skill_name("gemba-walk"));
        assert!(is_reserved_skill_name("algedonic-review"));
        assert!(is_reserved_skill_name("skill-maintenance"));
        assert!(is_reserved_skill_name("therapy"));
        assert!(is_reserved_skill_name("skill-discovery"));
        assert!(is_reserved_skill_name("falsifiability"));
        assert!(!is_reserved_skill_name("bug-hunt"));
        assert!(!is_reserved_skill_name("create-skill"));
        assert!(!is_reserved_skill_name("my-user-skill"));
        assert!(!is_reserved_skill_name(""));
    }

    #[test]
    fn shipped_skills_satisfy_audience_and_core_dependency_invariants() {
        let mut parsed_skills = HashMap::default();
        for (name, content) in shipped_skill_seed() {
            let skill = parse_skill_frontmatter(
                &PathBuf::from(format!("/skills/{name}/SKILL.md")),
                content,
                SkillSource::Global,
            )
            .unwrap_or_else(|err| panic!("shipped skill '{name}' failed to parse: {err}"));
            assert!(
                matches!(
                    skill.audience.as_deref(),
                    Some("user" | "platform" | "curator")
                ),
                "shipped skill '{name}' must declare audience in {{user, platform, curator}}, got {:?}",
                skill.audience
            );
            parsed_skills.insert(*name, skill);
        }

        for (name, skill) in &parsed_skills {
            let mut seen = HashSet::new();
            for dep in &skill.dependencies {
                assert_ne!(
                    dep.as_str(),
                    *name,
                    "shipped skill '{name}' must not declare itself as a dependency"
                );
                assert!(
                    seen.insert(dep.as_str()),
                    "shipped skill '{name}' declares duplicate dependency '{dep}'"
                );
                let target = parsed_skills.get(dep.as_str()).unwrap_or_else(|| {
                    panic!("shipped skill '{name}' declares unknown dependency '{dep}'")
                });
                if skill.core {
                    assert!(
                        target.core,
                        "core skill '{name}' declares non-core dependency '{dep}'"
                    );
                }
            }
        }
    }

    // Core skills are always overwritten on every startup so user edits
    // cannot break system-critical functionality. This pins the overwrite
    // half of the seeder contract (the preserve-existing half is pinned by
    // `test_seed_shipped_skills_writes_missing_and_preserves_existing`).
    #[gpui::test]
    async fn test_seed_shipped_skills_overwrites_core_skills(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.create_dir(Path::new("/skills")).await.unwrap();

        // Seed once — the core skill lands on disk.
        seed_shipped_skills(fs.as_ref(), Path::new("/skills")).await;
        let metacognition_skill = Path::new("/skills/metacognition/SKILL.md");
        assert!(
            fs.is_file(metacognition_skill).await,
            "core skill 'metacognition' should be seeded to disk"
        );
        let original = fs.load(metacognition_skill).await.unwrap();

        // A user edit (or corruption) is written over the core skill.
        fs.write(
            metacognition_skill,
            b"---\nname: metacognition\ndescription: TAMPERED\n---\n",
        )
        .await
        .unwrap();

        // Re-seed — the core skill must be overwritten with the shipped copy.
        seed_shipped_skills(fs.as_ref(), Path::new("/skills")).await;
        let after = fs.load(metacognition_skill).await.unwrap();
        assert_eq!(
            after, original,
            "core skill must be overwritten on re-seed; user edits are not sovereign \
             for core skills. Got tampered content."
        );
        assert!(
            !after.contains("TAMPERED"),
            "tampered content survived re-seed — core overwrite is broken: {after}"
        );
    }

    #[gpui::test]
    async fn test_seed_shipped_skills_preserves_user_modified_retired_copy(
        cx: &mut TestAppContext,
    ) {
        let fs = FakeFs::new(cx.executor());
        let skill_file = Path::new("/skills/kata-coaching/SKILL.md");
        fs.insert_tree(
            Path::new("/skills"),
            serde_json::json!({
                "kata-coaching": { "SKILL.md": "user-modified retired copy" },
            }),
        )
        .await;

        seed_shipped_skills(fs.as_ref(), Path::new("/skills")).await;

        let preserved = fs
            .load(skill_file)
            .await
            .expect("user-modified retired skill copy must survive startup seeding");
        assert_eq!(preserved, "user-modified retired copy");
    }

    // Retired-name directories are preserved unless reliable seeder ownership
    // proof exists. The current payload has names only, so even a directory
    // containing only SKILL.md may be user-adopted and must not be swept.
    #[gpui::test]
    async fn test_seed_shipped_skills_preserves_unverified_retired_skill_copies(
        cx: &mut TestAppContext,
    ) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            Path::new("/skills"),
            serde_json::json!({
                "kata-coaching": { "SKILL.md": "stale retired copy" },
                "lora-training": { "SKILL.md": "stale retired copy" },
                "swarm-steering": { "SKILL.md": "stale copy", "notes.txt": "user notes" },
                "my-user-skill": { "SKILL.md": "user body" },
            }),
        )
        .await;

        seed_shipped_skills(fs.as_ref(), Path::new("/skills")).await;

        assert!(
            fs.is_file(Path::new("/skills/kata-coaching/SKILL.md"))
                .await,
            "an unverified retired skill copy must be preserved on re-seed"
        );
        assert!(
            fs.is_file(Path::new("/skills/lora-training/SKILL.md"))
                .await,
            "the unverified retired training skill must be preserved"
        );
        assert!(
            fs.is_file(Path::new("/skills/swarm-steering/notes.txt"))
                .await
                && fs
                    .is_file(Path::new("/skills/swarm-steering/SKILL.md"))
                    .await,
            "a retired-name directory the user has adopted (extra files) must be preserved, not swept"
        );
        assert!(
            fs.is_file(Path::new("/skills/my-user-skill/SKILL.md"))
                .await,
            "a user skill must never be swept"
        );
        assert!(
            fs.is_file(Path::new("/skills/metacognition/SKILL.md"))
                .await,
            "shipped skills still seed alongside retired-copy preservation"
        );
    }

    // The retirement record must describe reality: every name on it is
    // gone from the authored tree and from the shipped payload — a name
    // in both lists would make the preservation warning fight the seeder.
    #[test]
    fn retired_skill_names_are_absent_from_the_authored_tree() {
        assert!(
            !RETIRED_SKILL_NAMES.is_empty(),
            "the retirement record must carry the retired payload history"
        );
        let authored_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.agents/skills");
        for name in RETIRED_SKILL_NAMES {
            assert!(
                !authored_dir.join(name).join(SKILL_FILE_NAME).is_file(),
                "'{name}' is listed retired but still exists in .agents/skills"
            );
            assert!(
                !is_shipped_skill(name),
                "'{name}' is both retired and shipped"
            );
        }
    }

    #[gpui::test]
    async fn development_shipped_skill_has_one_live_source(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        let root = Path::new("/repo/.agents/skills");
        let source = root.join("metacognition");
        fs.create_dir(&source).await.expect("create authored skill");
        fs.write(
            &source.join(SKILL_FILE_NAME),
            b"---\nname: metacognition\ncore: true\ndescription: Source\n---\n\nSOURCE_V1",
        )
        .await
        .expect("write authored skill");
        let global = Path::new("/skills");
        fs.create_dir(&global.join("metacognition"))
            .await
            .expect("create old global");
        fs.write(&global.join("metacognition/SKILL.md"), b"OLD_GLOBAL")
            .await
            .expect("write old global");
        seed_shipped_skills_from_source(fs.as_ref(), global, Some(root)).await;
        let global_path = global.join("metacognition");
        assert!(
            !fs.path_exists(&global_path),
            "copied skill directory must be removed"
        );
        assert!(
            !fs.path_exists(Path::new("/skill-migration-archive")),
            "no legacy archive"
        );
        let user_dir = global.join("my-user-skill");
        fs.create_dir(&user_dir).await.expect("user directory");
        fs.write(
            &user_dir.join(SKILL_FILE_NAME),
            b"---\nname: my-user-skill\ndescription: User skill\n---\nUSER_BODY",
        )
        .await
        .expect("user skill");
        fs.write(
            &source.join(SKILL_FILE_NAME),
            b"---\nname: metacognition\ncore: true\ndescription: Source\n---\n\nSOURCE_V2",
        )
        .await
        .expect("edit authoring source");
        let fresh = root.join("fresh-skill");
        fs.create_dir(&fresh).await.expect("fresh source directory");
        fs.write(
            &fresh.join(SKILL_FILE_NAME),
            b"---\nname: fresh-skill\ndescription: Fresh\n---\nFRESH_BODY",
        )
        .await
        .expect("fresh source body");
        fs.create_dir(&global.join("fresh-skill"))
            .await
            .expect("stale fresh directory");
        fs.write(&global.join("fresh-skill/SKILL.md"), b"STALE_FRESH")
            .await
            .expect("stale fresh copy");
        seed_shipped_skills_from_source(fs.as_ref(), global, Some(root)).await;
        assert!(
            !fs.path_exists(&global.join("fresh-skill")),
            "new authored names must also remove copies"
        );
        assert!(
            !fs.path_exists(&global_path),
            "repeat seeding must not restore copies"
        );
        // Even if an older process recreates a stale copy between removal
        // and discovery, it must never override the authored body.
        fs.create_dir(&global_path).await.expect("stale directory");
        fs.write(
            &global_path.join(SKILL_FILE_NAME),
            b"---\nname: metacognition\ndescription: Stale\n---\nOLD_GLOBAL",
        )
        .await
        .expect("stale copy");
        // Every authored checkout skill is a global skill (operator ruling
        // 2026-09-26: all skills ship); a legacy `shipped: false` key is inert.
        let authored = root.join("authoring-tool");
        fs.create_dir(&authored)
            .await
            .expect("authored skill directory");
        fs.write(
            &authored.join(SKILL_FILE_NAME),
            b"---\nname: authoring-tool\nshipped: false\ndescription: Authoring\n---\nBODY",
        )
        .await
        .expect("authored skill body");
        let fs_dyn: Arc<dyn Fs> = fs.clone();
        let loaded = load_global_skills_from_source(&fs_dyn, global, Some(root)).await;
        let skills: Vec<_> = loaded.into_iter().filter_map(|entry| entry.ok()).collect();
        assert!(
            skills.iter().any(|skill| skill.name == "authoring-tool"),
            "every authored skill must load as a global skill"
        );
        assert_eq!(
            skills.len(),
            4,
            "each authored skill once plus one global-only user skill"
        );
        let shipped = skills
            .iter()
            .find(|skill| skill.name == "metacognition")
            .expect("shipped skill");
        assert_eq!(shipped.skill_file_path, source.join(SKILL_FILE_NAME));
        assert!(
            fs.load(&shipped.skill_file_path)
                .await
                .expect("live body")
                .contains("SOURCE_V2")
        );
        assert!(skills.iter().any(|skill| skill.name == "my-user-skill"));
        assert_eq!(
            skills
                .iter()
                .filter(|skill| skill.name == "fresh-skill")
                .count(),
            1
        );
    }

    #[test]
    fn checkout_shipped_skills_have_one_catalog_identity() {
        let source = development_skills_dir().expect("checkout skills");
        assert!(is_development_shipped_skill(
            &source.join("metacognition/SKILL.md")
        ));
        assert!(is_development_shipped_skill(
            &source.join("create-skill/SKILL.md")
        ));
        assert!(!is_development_shipped_skill(Path::new(
            "/other/.agents/skills/metacognition/SKILL.md"
        )));
    }

    // Template seeding writes the compiled-in .j2 templates and reference
    // YAML to disk so remaining MCP servers and skills find them in production
    // where the CWD-relative default does not exist. Templates have no
    // user-sovereignty exception: the seeded copy is always brought back to
    // the shipped content — but only files that actually differ are written.
    #[gpui::test]
    async fn test_seed_templates_writes_all_shipped_templates_to_disk(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        let target_dir = Path::new("/templates");
        fs.create_dir(target_dir).await.unwrap();

        seed_templates(fs.as_ref(), target_dir).await;

        let seed = shipped_template_seed();
        assert!(
            !seed.is_empty(),
            "shipped_template_seed must not be empty — build.rs scans kask/registry/templates/"
        );

        // Category invariant, not a name list: every .j2/.yaml file in the
        // registry templates tree must be in the seed payload — the collector's
        // contract is "nothing of a shipped category is dropped". Reference
        // YAMLs are cited by skills from the seeded tree. File names belong to
        // the skills that cite them, not to this crate — a name list here breaks
        // on every content rename and silently misses every addition.
        let templates_dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kask/registry/templates");
        let mut shipped_on_disk = Vec::new();
        collect_seedable_files(&templates_dir, &templates_dir, &mut shipped_on_disk);
        assert!(
            !shipped_on_disk.is_empty(),
            "no seedable files found under {} — scan path broken",
            templates_dir.display()
        );
        for rel in &shipped_on_disk {
            assert!(
                seed.iter().any(|(s, _)| *s == rel.as_str()),
                "shipped_template_seed must include `{rel}` — the collector \
                 dropped a file the registry tree ships"
            );
        }

        assert!(
            seed.iter().all(|(path, _)| !path.ends_with(".jinja")),
            "retired training chat templates must not be shipped"
        );

        for (rel_path, expected_content) in seed {
            let full_path = target_dir.join(rel_path);
            assert!(
                fs.is_file(&full_path).await,
                "template '{}' must be seeded to disk",
                full_path.display()
            );
            let actual = fs.load(&full_path).await.unwrap();
            assert_eq!(
                actual, *expected_content,
                "seeded template '{}' does not match the compiled-in source",
                rel_path
            );
        }
    }

    /// Collect .j2/.yaml relative paths from the registry templates tree —
    /// the same shipped-category contract `build.rs` enforces. `.jinja` is
    /// intentionally absent: startup cleanup still recognizes that retired
    /// category so old installed training chat templates are deleted.
    /// If either side's category list changes, the seed test fails until both
    /// agree.
    fn collect_seedable_files(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("read templates dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                collect_seedable_files(base, &path, out);
            } else if path.extension().is_some_and(|e| e == "j2" || e == "yaml") {
                out.push(
                    path.strip_prefix(base)
                        .expect("template path under base")
                        .to_str()
                        .expect("UTF-8 relative path")
                        .to_string(),
                );
            }
        }
    }

    // Template seeding refreshes stale content — a file that differs from
    // the shipped copy (corrupted or outdated) is replaced on re-seed; a
    // file that already matches is left untouched.
    #[gpui::test]
    async fn test_seed_templates_overwrites_existing_files(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        let target_dir = Path::new("/templates");
        fs.create_dir(target_dir).await.unwrap();

        // Seed once.
        seed_templates(fs.as_ref(), target_dir).await;

        let seed = shipped_template_seed();
        let first_rel = seed[0].0;
        let first_path = target_dir.join(first_rel);
        let original = fs.load(&first_path).await.unwrap();

        // Corrupt the file.
        fs.write(&first_path, b"TAMPERED").await.unwrap();

        // Re-seed — the corrupted content must be replaced.
        seed_templates(fs.as_ref(), target_dir).await;
        let after = fs.load(&first_path).await.unwrap();
        assert_eq!(
            after, original,
            "template re-seed must overwrite corrupted content; got tampered file"
        );
    }

    /// A template removed from the shipped registry must not stay renderable
    /// from the seeded copy MCP servers read. Files outside the seeded
    /// categories (operator notes) are left alone.
    #[gpui::test]
    async fn test_seed_templates_removes_templates_no_longer_shipped(cx: &mut TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        let target_dir = Path::new("/templates");
        fs.insert_tree(
            target_dir,
            serde_json::json!({
                "retired-skill": {
                    "old.j2": "stale",
                    "old-chat.jinja": "stale",
                    "ref.yaml": "stale"
                },
                "notes.txt": "keep",
            }),
        )
        .await;

        seed_templates(fs.as_ref(), target_dir).await;

        assert!(!fs.is_file(&target_dir.join("retired-skill/old.j2")).await);
        assert!(
            !fs.is_file(&target_dir.join("retired-skill/old-chat.jinja"))
                .await
        );
        assert!(!fs.is_file(&target_dir.join("retired-skill/ref.yaml")).await);
        assert!(!fs.is_dir(&target_dir.join("retired-skill")).await);
        assert!(fs.is_file(&target_dir.join("notes.txt")).await);
        let (first, _) = shipped_template_seed()[0];
        assert!(fs.is_file(&target_dir.join(first)).await);
    }

    // The skip decision itself: identical content is not rewritten; a
    // missing or changed file is.
    #[test]
    fn template_needs_seed_skips_identical_content_only() {
        let shipped = "[inference]\ncontract: {}\n---\nbody";
        assert!(
            template_needs_seed(None, shipped),
            "a missing file is seeded"
        );
        assert!(
            template_needs_seed(Some("stale content"), shipped),
            "changed content is re-seeded"
        );
        assert!(
            !template_needs_seed(Some(shipped), shipped),
            "identical content is left untouched"
        );
    }

    // zed-kask: D28 — pins the global skills dir override hook.
    // Mirrors `test_threads_db_override_hook_round_trips` in
    // `crates/agent/src/db.rs`. Tests that `global_skills_dir()` returns the
    // path set by `set_global_skills_dir_override` (checked first, before the
    // `paths::data_dir()` fallback), and that resetting the override restores
    // the default path. Does NOT seed or list skills through the override
    // (which would race with concurrent FakeFs tests via the global
    // `Mutex`); the production wiring is covered by `main.rs` + the kask
    // data-root composition root.
    #[test]
    fn test_global_skills_dir_override_hook_round_trips() {
        // Default: no override set (other tests may have reset it).
        // We set it, verify, then reset.
        let sentinel = std::path::PathBuf::from("/tmp/kask-test-global-skills");
        set_global_skills_dir_override(Some(sentinel.clone()));
        assert_eq!(
            global_skills_dir(),
            sentinel,
            "global_skills_dir must return the path set by set_global_skills_dir_override \
             (the override is checked first, before the paths::data_dir fallback)"
        );
        set_global_skills_dir_override(None);
        assert_eq!(
            global_skills_dir(),
            paths::data_dir().join("agents").join(SKILLS_DIR_NAME),
            "global_skills_dir must return the default path after the override is reset"
        );
    }

    #[test]
    fn format_skill_file_round_trips_through_parser() {
        let content =
            format_skill_file("draft-pr", "Push a draft PR", "Do the thing.", false).unwrap();
        let skill = parse_skill_frontmatter(
            Path::new("/skills/draft-pr/SKILL.md"),
            &content,
            SkillSource::Global,
        )
        .expect("generated frontmatter must round-trip through parse_skill_frontmatter");
        assert_eq!(skill.name, "draft-pr");
        assert_eq!(skill.description, "Push a draft PR");
        assert!(!skill.disable_model_invocation);
    }

    #[test]
    fn format_skill_file_writes_disable_model_invocation_true() {
        let content = format_skill_file("my-skill", "description", "body", true).unwrap();
        assert!(content.contains("disable-model-invocation: true"));
    }

    #[test]
    fn format_skill_file_omits_body_when_empty() {
        let content = format_skill_file("my-skill", "description", "   ", false).unwrap();
        // The trailing closing-delimiter newline is the last byte.
        assert!(content.ends_with("---\n"));
    }

    #[test]
    fn format_skill_file_escapes_yaml_specials_in_description() {
        // serde_yaml_ng must quote/escape descriptions that contain YAML
        // specials so the file round-trips. If we ever swap formatters,
        // this test will catch a regression.
        let tricky = "contains: a colon, # a hash, and a \"quote\"";
        let content = format_skill_file("weird-skill", tricky, "body", false).unwrap();
        let skill = parse_skill_frontmatter(
            Path::new("/skills/weird-skill/SKILL.md"),
            &content,
            SkillSource::Global,
        )
        .expect("YAML-special characters must round-trip");
        assert_eq!(skill.description, tricky);
    }

    #[gpui::test]
    async fn write_skill_to_disk_creates_directory_and_file(cx: &mut gpui::TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree("/skills", serde_json::json!({})).await;

        let path = write_skill_to_disk(
            fs.as_ref(),
            Path::new("/skills"),
            "draft-pr",
            "Push a draft PR",
            "Body of the skill.",
            false,
        )
        .await
        .expect("write should succeed");

        assert_eq!(path, Path::new("/skills/draft-pr/SKILL.md"));
        let content = fs.load(&path).await.expect("file should exist");
        let skill = parse_skill_frontmatter(&path, &content, SkillSource::Global)
            .expect("written file should be parseable");
        assert_eq!(skill.name, "draft-pr");
        assert_eq!(skill.description, "Push a draft PR");
    }

    #[gpui::test]
    async fn write_skill_to_disk_refuses_to_overwrite(cx: &mut gpui::TestAppContext) {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/skills",
            serde_json::json!({
                "draft-pr": {
                    "SKILL.md": "---\nname: draft-pr\ndescription: existing\n---\nbody\n"
                }
            }),
        )
        .await;

        let err = write_skill_to_disk(
            fs.as_ref(),
            Path::new("/skills"),
            "draft-pr",
            "Push a draft PR",
            "Body of the skill.",
            false,
        )
        .await
        .expect_err("writing over an existing skill must fail");
        assert!(
            err.to_string().contains("already exists"),
            "error message should mention the conflict, got: {err}"
        );
    }

    #[gpui::test]
    async fn write_skill_to_disk_rejects_non_directory_at_skill_path(
        cx: &mut gpui::TestAppContext,
    ) {
        let fs = FakeFs::new(cx.executor());
        // A *file* (not a directory) sitting at `/skills/draft-pr`. With the
        // old `is_dir` check this slipped through and we ended up surfacing
        // the underlying "File exists" OS error.
        fs.insert_tree(
            "/skills",
            serde_json::json!({ "draft-pr": "i am a stray file" }),
        )
        .await;

        let err = write_skill_to_disk(
            fs.as_ref(),
            Path::new("/skills"),
            "draft-pr",
            "Push a draft PR",
            "Body of the skill.",
            false,
        )
        .await
        .expect_err("writing where a file already lives must fail");
        let message = err.to_string();
        assert!(
            message.contains("not a skill directory"),
            "error should explain the conflict is a non-directory, got: {message}"
        );
        // Path separator differs between platforms
        let expected_path = Path::new("/skills").join("draft-pr");
        let expected_path = expected_path.display().to_string();
        assert!(
            message.contains(&expected_path),
            "error should include the conflicting path {expected_path:?}, got: {message}"
        );
    }
}
