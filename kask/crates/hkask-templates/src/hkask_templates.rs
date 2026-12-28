#![forbid(unsafe_code)]
//! Unified MiniJinja template registry for hKask and zed-kask.
//!
//! Consolidates template root resolution, path-traversal defense, line-ending
//! normalization, `[inference]` frontmatter splitting, owned-storage caching
//! with `mtime` invalidation (including tracked `{% include %}` fragments,
//! zero `Box::leak`), and explicit `Strict` / `Lenient` undefined-variable
//! policies.
//!
//! ## Reference models
//!
//! - **Template syntax & rendering:** Jinja2 template dialect as implemented
//!   by the workspace-pinned `minijinja` crate.
//! - **Contract header syntax & `[inference]` splitting:** TOML v1.0.0
//!   (`contract.input` / `contract.output` terminated by a lone `---` line);
//!   the `[inference]` frontmatter protocol itself is a project-local design
//!   (unanchored in `zk-ref-open`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::Serialize;

/// Errors surfaced when resolving, loading, compiling, or rendering a template.
#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    #[error("{env_var} is not configured; required templates must be deployed by the host")]
    RootNotConfigured { env_var: &'static str },

    #[error("template root '{path}' is missing or not a directory")]
    RootInvalid {
        path: PathBuf,
        #[source]
        source: Option<std::io::Error>,
    },

    #[error("invalid template name '{name}': {reason}")]
    InvalidName { name: String, reason: &'static str },

    #[error("template path '{path}' escapes the configured template root")]
    TraversalRejected { path: PathBuf },

    #[error("template not found: tried '{template_ref}' and '{template_ref}.j2' under '{root}'")]
    NotFound { template_ref: String, root: PathBuf },

    #[error("failed to read template '{path}': {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("template '{name}' has invalid syntax: {source}")]
    Syntax {
        name: String,
        #[source]
        source: minijinja::Error,
    },

    #[error("template '{name}' failed to render: {source}")]
    Render {
        name: String,
        #[source]
        source: minijinja::Error,
    },

    #[error("template '{name}' rendered blank output")]
    BlankOutput { name: String },
}

/// How MiniJinja handles undefined variables during rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndefinedPolicy {
    /// Any undefined variable fails rendering immediately.
    Strict,
    /// Undefined variables evaluate to empty / falsy (for templates using `| default(...)`).
    Lenient,
}

impl UndefinedPolicy {
    fn to_minijinja(self) -> minijinja::UndefinedBehavior {
        match self {
            Self::Strict => minijinja::UndefinedBehavior::Strict,
            Self::Lenient => minijinja::UndefinedBehavior::Lenient,
        }
    }
}

/// Whether leading `[inference]` metadata headers are stripped before rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderPolicy {
    /// Render the file verbatim (e.g. headerless `docproc/*.j2` templates).
    Raw,
    /// Strip a leading `[inference] ... ---` contract header (skill templates).
    StripInferenceHeader,
}

/// Whether `{% include %}` directives resolve against the template root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncludePolicy {
    /// Disallow includes.
    Disabled,
    /// Resolve `{% include %}` names against the canonicalized `TemplateRoot`,
    /// applying the registry's `HeaderPolicy` and traversal checks.
    RegistryRoot,
}

/// Explicit rendering policy for a [`TemplateRegistry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderPolicy {
    pub undefined: UndefinedPolicy,
    pub header: HeaderPolicy,
    pub includes: IncludePolicy,
}

impl RenderPolicy {
    pub const fn raw_strict() -> Self {
        Self {
            undefined: UndefinedPolicy::Strict,
            header: HeaderPolicy::Raw,
            includes: IncludePolicy::Disabled,
        }
    }

    pub const fn raw_lenient() -> Self {
        Self {
            undefined: UndefinedPolicy::Lenient,
            header: HeaderPolicy::Raw,
            includes: IncludePolicy::Disabled,
        }
    }

    pub const fn registry_with_includes() -> Self {
        Self {
            undefined: UndefinedPolicy::Lenient,
            header: HeaderPolicy::StripInferenceHeader,
            includes: IncludePolicy::RegistryRoot,
        }
    }
}

/// Canonicalized, existing directory that bounds template lookups.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TemplateRoot {
    canonical: PathBuf,
}

impl TemplateRoot {
    /// Open and canonicalize an existing template root directory.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, TemplateError> {
        let path = path.as_ref();
        let canonical = path
            .canonicalize()
            .map_err(|source| TemplateError::RootInvalid {
                path: path.to_path_buf(),
                source: Some(source),
            })?;
        if !canonical.is_dir() {
            return Err(TemplateError::RootInvalid {
                path: canonical,
                source: None,
            });
        }
        Ok(Self { canonical })
    }

    /// Resolve a template root from an environment variable (e.g. `HKASK_TEMPLATE_ROOT`).
    pub fn from_env(env_var: &'static str) -> Result<Self, TemplateError> {
        let raw = std::env::var_os(env_var)
            .filter(|value| !value.is_empty())
            .ok_or(TemplateError::RootNotConfigured { env_var })?;
        Self::open(raw)
    }

    pub fn as_path(&self) -> &Path {
        &self.canonical
    }

    /// Resolve an exact relative [`TemplateName`] inside this root, verifying
    /// that symlink resolution cannot escape the canonical root.
    pub fn resolve(&self, name: &TemplateName) -> Result<PathBuf, TemplateError> {
        let candidate = self.canonical.join(&name.0);
        let canonical = candidate
            .canonicalize()
            .map_err(|source| TemplateError::Read {
                path: candidate,
                source,
            })?;
        if !canonical.starts_with(&self.canonical) {
            return Err(TemplateError::TraversalRejected { path: canonical });
        }
        Ok(canonical)
    }

    /// Resolve a template reference, trying `template_ref` as-is and then
    /// `{template_ref}.j2` if it does not already end with `.j2`.
    pub fn resolve_ref(&self, template_ref: &str) -> Result<PathBuf, TemplateError> {
        let name = TemplateName::parse(template_ref)?;
        if let Some(path) = self.try_resolve_existing(&name)? {
            return Ok(path);
        }
        if !template_ref.ends_with(".j2") {
            let with_ext = TemplateName::parse(&format!("{template_ref}.j2"))?;
            if let Some(path) = self.try_resolve_existing(&with_ext)? {
                return Ok(path);
            }
        }
        Err(TemplateError::NotFound {
            template_ref: template_ref.to_string(),
            root: self.canonical.clone(),
        })
    }

    fn try_resolve_existing(&self, name: &TemplateName) -> Result<Option<PathBuf>, TemplateError> {
        let candidate = self.canonical.join(&name.0);
        let canonical = match candidate.canonicalize() {
            Ok(path) => path,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(TemplateError::Read {
                    path: candidate,
                    source,
                });
            }
        };
        if !canonical.starts_with(&self.canonical) {
            return Err(TemplateError::TraversalRejected { path: canonical });
        }
        if !canonical.is_file() {
            return Ok(None);
        }
        Ok(Some(canonical))
    }
}

/// Validated relative template name (rejects path traversal and absolute paths).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TemplateName(String);

impl TemplateName {
    /// Validate a relative template path (e.g. `"essentialist/essentialist-flow"`
    /// or `"templates/docproc/tag-passages-batch.j2"`).
    pub fn parse(raw: &str) -> Result<Self, TemplateError> {
        if raw.is_empty() {
            return Err(TemplateError::InvalidName {
                name: raw.to_string(),
                reason: "name must not be empty",
            });
        }
        if raw.contains('\0') {
            return Err(TemplateError::InvalidName {
                name: raw.to_string(),
                reason: "name must not contain NUL bytes",
            });
        }
        if raw.contains('\\') {
            return Err(TemplateError::InvalidName {
                name: raw.to_string(),
                reason: "name must not contain backslashes",
            });
        }
        let path = Path::new(raw);
        if path.is_absolute() {
            return Err(TemplateError::InvalidName {
                name: raw.to_string(),
                reason: "name must be relative",
            });
        }
        for component in path.components() {
            match component {
                Component::Normal(_) => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(TemplateError::InvalidName {
                        name: raw.to_string(),
                        reason: "path traversal is not permitted",
                    });
                }
                Component::CurDir => {
                    return Err(TemplateError::InvalidName {
                        name: raw.to_string(),
                        reason: "dot segments are not permitted",
                    });
                }
            }
        }
        Ok(Self(raw.to_string()))
    }

    /// Validate a single file basename (rejects `/` in addition to traversal).
    pub fn parse_basename(raw: &str) -> Result<Self, TemplateError> {
        if raw.contains('/') {
            return Err(TemplateError::InvalidName {
                name: raw.to_string(),
                reason: "basename must not contain path separators",
            });
        }
        Self::parse(raw)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Normalize `\r\n` and bare `\r` line endings to `\n` without allocating when
/// the input is already LF-only.
pub fn normalize_line_endings(input: &str) -> Cow<'_, str> {
    if !input.contains('\r') {
        return Cow::Borrowed(input);
    }
    Cow::Owned(input.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Split a template into its optional `[inference]` metadata header and its
/// renderable body.
///
/// Leading `{# … #}` Jinja comments are skipped before checking for
/// `[inference]`. The header is terminated by a lone `---` line.
pub fn split_inference_frontmatter(content: &str) -> (Option<&str>, &str) {
    let mut working = content;
    loop {
        let Some(first_line) = working.lines().next() else {
            return (None, content);
        };
        if !first_line.trim().starts_with("{#") {
            break;
        }
        let Some(close_pos) = working.find("#}") else {
            return (None, working);
        };
        working = working[close_pos + 2..].trim_start_matches(['\r', '\n']);
    }

    let Some(first_line) = working.lines().next() else {
        return (None, working);
    };
    if first_line.trim() == "[inference]" {
        let after_marker = working
            .get(first_line.len()..)
            .unwrap_or("")
            .trim_start_matches(['\r', '\n']);
        let mut offset = 0usize;
        for line in after_marker.split_inclusive('\n') {
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed == "---" {
                let header = &after_marker[..offset];
                let body = &after_marker[offset + line.len()..];
                return (Some(header), body);
            }
            offset += line.len();
        }
    }
    (None, working)
}

/// Strip a leading `[inference] ... ---` header and trim surrounding whitespace.
pub fn strip_inference_frontmatter(content: &str) -> String {
    split_inference_frontmatter(content).1.trim().to_string()
}

/// Bind a MiniJinja `{% include %}` loader scoped to `root`.
///
/// Names that fail [`TemplateName::parse`] or escape `root` after
/// canonicalization resolve to `Ok(None)` (not-found).
pub fn bind_registry_loader(
    env: &mut minijinja::Environment<'_>,
    root: &TemplateRoot,
    header: HeaderPolicy,
) {
    bind_tracked_registry_loader(env, root, header, None);
}

fn bind_tracked_registry_loader(
    env: &mut minijinja::Environment<'_>,
    root: &TemplateRoot,
    header: HeaderPolicy,
    include_stamps: Option<Arc<Mutex<HashMap<PathBuf, FileStamp>>>>,
) {
    let root = root.clone();
    env.set_loader(move |name| {
        let Ok(parsed) = TemplateName::parse(name) else {
            return Ok(None);
        };
        let Ok(canonical) = root.resolve(&parsed) else {
            return Ok(None);
        };
        let Ok((stamp, content)) = read_file_with_stamp(&canonical) else {
            return Ok(None);
        };
        if let Some(stamps) = &include_stamps {
            let mut guard = stamps
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.insert(canonical, stamp);
        }
        let normalized = normalize_line_endings(&content);
        let body = match header {
            HeaderPolicy::Raw => normalized.into_owned(),
            HeaderPolicy::StripInferenceHeader => strip_inference_frontmatter(&normalized),
        };
        Ok(Some(body))
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    path: PathBuf,
    mtime: Option<SystemTime>,
    len: u64,
}

impl FileStamp {
    fn from_metadata(path: &Path, meta: &std::fs::Metadata) -> Self {
        Self {
            path: path.to_path_buf(),
            mtime: meta.modified().ok(),
            len: meta.len(),
        }
    }

    fn stat(path: &Path) -> Result<Self, TemplateError> {
        let meta = std::fs::metadata(path).map_err(|source| TemplateError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(Self::from_metadata(path, &meta))
    }
}

/// Read metadata and UTF-8 bytes from the same open file handle so the cached
/// stamp and source cannot disagree across a concurrent overwrite.
fn read_file_with_stamp(path: &Path) -> Result<(FileStamp, String), TemplateError> {
    let mut file = std::fs::File::open(path).map_err(|source| TemplateError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let meta = file.metadata().map_err(|source| TemplateError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let mut content = String::with_capacity(meta.len().min(1024 * 1024) as usize);
    file.read_to_string(&mut content)
        .map_err(|source| TemplateError::Read {
            path: path.to_path_buf(),
            source,
        })?;
    Ok((FileStamp::from_metadata(path, &meta), content))
}

struct CachedEntry {
    stamp: FileStamp,
    /// Normalized raw source (with any `[inference]` header intact) so callers
    /// that validate contracts can inspect the exact cached snapshot.
    raw_source: String,
}

struct CachedEnvironment {
    env: minijinja::Environment<'static>,
    entries: HashMap<String, CachedEntry>,
}

/// Owned-storage, `mtime`-checked MiniJinja template registry.
///
/// Templates are stored via `add_template_owned` (zero `Box::leak`) and
/// reloaded automatically whenever a template file or any tracked `{% include %}`
/// fragment changes on disk. Failed reads or syntax errors are never cached.
pub struct TemplateRegistry {
    root: TemplateRoot,
    policy: RenderPolicy,
    include_stamps: Arc<Mutex<HashMap<PathBuf, FileStamp>>>,
    cache: Mutex<CachedEnvironment>,
}

impl TemplateRegistry {
    /// Construct a new registry over `root` with the given [`RenderPolicy`].
    pub fn new(root: TemplateRoot, policy: RenderPolicy) -> Self {
        let include_stamps = Arc::new(Mutex::new(HashMap::new()));
        let env = build_environment(&root, policy, Arc::clone(&include_stamps));
        Self {
            root,
            policy,
            include_stamps,
            cache: Mutex::new(CachedEnvironment {
                env,
                entries: HashMap::new(),
            }),
        }
    }

    pub fn root(&self) -> &TemplateRoot {
        &self.root
    }

    pub fn policy(&self) -> RenderPolicy {
        self.policy
    }

    /// Clear all cached templates and tracked include stamps so the next render
    /// re-reads from disk.
    pub fn clear_cache(&self) {
        let mut guard = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.env.clear_templates();
        guard.entries.clear();
        self.include_stamps
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// Read and line-ending-normalize a raw template source from the registry
    /// (without stripping frontmatter).
    pub fn load_raw_source(&self, template_ref: &str) -> Result<(PathBuf, String), TemplateError> {
        let canonical = self.root.resolve_ref(template_ref)?;
        let (_stamp, raw) = read_file_with_stamp(&canonical)?;
        Ok((canonical, normalize_line_endings(&raw).into_owned()))
    }

    /// Render a template resolved via `template_ref` (trying `template_ref`
    /// as-is, then `{template_ref}.j2`) with `ctx`.
    pub fn render<S: Serialize>(
        &self,
        template_ref: &str,
        ctx: &S,
    ) -> Result<String, TemplateError> {
        let canonical = self.root.resolve_ref(template_ref)?;
        self.render_canonical(&canonical, template_ref, ctx, |_| Ok::<(), ()>(()))
            .map_err(|err| match err {
                RenderWithCheckError::Template(t) => t,
                RenderWithCheckError::Check(()) => unreachable!(),
            })
    }

    /// Render a template resolved via `template_ref`, invoking `check_raw` on
    /// the exact cached normalized source (including any `[inference]` header)
    /// before rendering — avoiding double disk reads and validation/render TOCTOU.
    pub fn render_with_source_check<S, E, F>(
        &self,
        template_ref: &str,
        ctx: &S,
        check_raw: F,
    ) -> Result<String, RenderWithCheckError<E>>
    where
        S: Serialize,
        F: FnOnce(&str) -> Result<(), E>,
    {
        let canonical = self
            .root
            .resolve_ref(template_ref)
            .map_err(RenderWithCheckError::Template)?;
        self.render_canonical(&canonical, template_ref, ctx, check_raw)
    }

    /// Render a template identified by a validated [`TemplateName`].
    pub fn render_named<S: Serialize>(
        &self,
        name: &TemplateName,
        ctx: &S,
    ) -> Result<String, TemplateError> {
        let canonical = self.root.resolve(name)?;
        self.render_canonical(&canonical, name.as_str(), ctx, |_| Ok::<(), ()>(()))
            .map_err(|err| match err {
                RenderWithCheckError::Template(t) => t,
                RenderWithCheckError::Check(()) => unreachable!(),
            })
    }

    /// Render a template identified by a validated [`TemplateName`], trim
    /// surrounding whitespace, and return [`TemplateError::BlankOutput`] if empty.
    pub fn render_named_non_blank<S: Serialize>(
        &self,
        name: &TemplateName,
        ctx: &S,
    ) -> Result<String, TemplateError> {
        let rendered = self.render_named(name, ctx)?.trim().to_string();
        if rendered.is_empty() {
            return Err(TemplateError::BlankOutput {
                name: name.as_str().to_string(),
            });
        }
        Ok(rendered)
    }

    fn includes_stale(&self) -> bool {
        if self.policy.includes != IncludePolicy::RegistryRoot {
            return false;
        }
        let snapshot: Vec<(PathBuf, FileStamp)> = {
            let guard = self
                .include_stamps
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.is_empty() {
                return false;
            }
            guard
                .iter()
                .map(|(path, stamp)| (path.clone(), stamp.clone()))
                .collect()
        };
        snapshot
            .into_iter()
            .any(|(path, stamp)| FileStamp::stat(&path).ok().as_ref() != Some(&stamp))
    }

    fn render_canonical<S, E, F>(
        &self,
        canonical: &Path,
        display_name: &str,
        ctx: &S,
        check_raw: F,
    ) -> Result<String, RenderWithCheckError<E>>
    where
        S: Serialize,
        F: FnOnce(&str) -> Result<(), E>,
    {
        let current_stamp = FileStamp::stat(canonical).map_err(RenderWithCheckError::Template)?;
        let includes_stale = self.includes_stale();
        let cache_key = canonical.to_string_lossy().into_owned();

        let needs_load = if includes_stale {
            true
        } else {
            let guard = self
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.entries.get(&cache_key).map(|entry| &entry.stamp) != Some(&current_stamp)
        };

        let fresh_load = if needs_load {
            let (stamp, raw) =
                read_file_with_stamp(canonical).map_err(RenderWithCheckError::Template)?;
            let normalized = normalize_line_endings(&raw).into_owned();
            let body = match self.policy.header {
                HeaderPolicy::Raw => normalized.clone(),
                HeaderPolicy::StripInferenceHeader => strip_inference_frontmatter(&normalized),
            };
            // Validate syntax before touching the shared cache so a broken edit
            // never poisons or wipes working templates.
            validate_syntax(display_name, &body, self.policy.undefined)
                .map_err(RenderWithCheckError::Template)?;
            Some((stamp, normalized, body))
        } else {
            None
        };

        // Hold the cache mutex across insertion, optional source check, and
        // render so another thread cannot evict this entry before `get_template`.
        let mut guard = self
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some((stamp, normalized, body)) = fresh_load {
            if includes_stale
                || (self.policy.includes == IncludePolicy::RegistryRoot
                    && !guard.entries.is_empty()
                    && guard.entries.contains_key(&cache_key))
            {
                guard.env.clear_templates();
                guard.entries.clear();
                self.include_stamps
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clear();
            }
            guard
                .env
                .add_template_owned(cache_key.clone(), body)
                .map_err(|source| {
                    RenderWithCheckError::Template(TemplateError::Syntax {
                        name: display_name.to_string(),
                        source,
                    })
                })?;
            guard.entries.insert(
                cache_key.clone(),
                CachedEntry {
                    stamp,
                    raw_source: normalized,
                },
            );
        }

        if let Some(entry) = guard.entries.get(&cache_key) {
            check_raw(&entry.raw_source).map_err(RenderWithCheckError::Check)?;
        }

        let tmpl = guard.env.get_template(&cache_key).map_err(|source| {
            RenderWithCheckError::Template(TemplateError::Render {
                name: display_name.to_string(),
                source,
            })
        })?;
        tmpl.render(minijinja::Value::from_serialize(ctx))
            .map_err(|source| {
                RenderWithCheckError::Template(TemplateError::Render {
                    name: display_name.to_string(),
                    source,
                })
            })
    }
}

/// Error returned by [`TemplateRegistry::render_with_source_check`], keeping
/// caller-supplied validation errors distinct from template I/O or render errors.
#[derive(Debug)]
pub enum RenderWithCheckError<E> {
    Template(TemplateError),
    Check(E),
}

/// Process-global cache for a single [`TemplateRegistry`] keyed by its
/// [`TemplateRoot`]. Replaces per-consumer `OnceLock<Mutex<Option<...>>>`
/// boilerplate and swaps cleanly if the root changes (e.g. across tests).
pub struct TemplateRegistryCache {
    policy: RenderPolicy,
    slot: Mutex<Option<Arc<TemplateRegistry>>>,
}

impl TemplateRegistryCache {
    pub const fn new(policy: RenderPolicy) -> Self {
        Self {
            policy,
            slot: Mutex::new(None),
        }
    }

    pub fn get_or_init(&self, root: TemplateRoot) -> Arc<TemplateRegistry> {
        let mut guard = self
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = guard.as_ref()
            && existing.root() == &root
        {
            return Arc::clone(existing);
        }
        let created = Arc::new(TemplateRegistry::new(root, self.policy));
        *guard = Some(Arc::clone(&created));
        created
    }
}

fn build_environment(
    root: &TemplateRoot,
    policy: RenderPolicy,
    include_stamps: Arc<Mutex<HashMap<PathBuf, FileStamp>>>,
) -> minijinja::Environment<'static> {
    let mut env = minijinja::Environment::new();
    env.set_undefined_behavior(policy.undefined.to_minijinja());
    if policy.includes == IncludePolicy::RegistryRoot {
        bind_tracked_registry_loader(&mut env, root, policy.header, Some(include_stamps));
    }
    env
}

fn validate_syntax(
    name: &str,
    body: &str,
    undefined: UndefinedPolicy,
) -> Result<(), TemplateError> {
    let mut env = minijinja::Environment::new();
    env.set_undefined_behavior(undefined.to_minijinja());
    env.add_template(name, body)
        .map_err(|source| TemplateError::Syntax {
            name: name.to_string(),
            source,
        })
}

/// Render an in-memory MiniJinja template in a fresh `Environment` with no cache
/// and no filesystem loader.
pub fn render_one_shot<S: Serialize>(
    name: &str,
    source: &str,
    undefined: UndefinedPolicy,
    ctx: &S,
) -> Result<String, TemplateError> {
    let normalized = normalize_line_endings(source);
    let mut env = minijinja::Environment::new();
    env.set_undefined_behavior(undefined.to_minijinja());
    env.add_template_owned(name.to_string(), normalized.into_owned())
        .map_err(|source| TemplateError::Syntax {
            name: name.to_string(),
            source,
        })?;
    let tmpl = env
        .get_template(name)
        .map_err(|source| TemplateError::Syntax {
            name: name.to_string(),
            source,
        })?;
    tmpl.render(minijinja::Value::from_serialize(ctx))
        .map_err(|source| TemplateError::Render {
            name: name.to_string(),
            source,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn template_name_rejects_traversal_and_absolute_paths() {
        assert!(TemplateName::parse("").is_err());
        assert!(TemplateName::parse("../secret.j2").is_err());
        assert!(TemplateName::parse("a/../../secret.j2").is_err());
        assert!(TemplateName::parse("/etc/passwd").is_err());
        assert!(TemplateName::parse("a\\b.j2").is_err());
        assert!(TemplateName::parse("./a.j2").is_err());
        assert!(TemplateName::parse("a\0b.j2").is_err());
        assert!(TemplateName::parse("skill/flow.j2").is_ok());

        assert!(TemplateName::parse_basename("a/b").is_err());
        assert!(TemplateName::parse_basename("tag-passages-batch").is_ok());
    }

    #[test]
    fn normalize_line_endings_converts_crlf_and_cr() {
        assert!(matches!(normalize_line_endings("a\nb\n"), Cow::Borrowed(_)));
        assert_eq!(normalize_line_endings("a\r\nb\rc\n").as_ref(), "a\nb\nc\n");
    }

    #[test]
    fn frontmatter_splitter_handles_comments_and_crlf() {
        let raw = "{# goal: test #}\r\n[inference]\r\ncontract:\r\n  input:\r\n    x: string\r\n---\r\nHello {{ x }}";
        let normalized = normalize_line_endings(raw);
        let (header, body) = split_inference_frontmatter(&normalized);
        assert!(header.expect("header").contains("contract:"));
        assert_eq!(body.trim(), "Hello {{ x }}");
    }

    #[test]
    fn registry_reloads_on_file_change_and_never_poisons_on_syntax_error() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("greet.j2");
        std::fs::write(&file, "Hello {{ name }}").unwrap();

        let root = TemplateRoot::open(dir.path()).unwrap();
        let registry = TemplateRegistry::new(root, RenderPolicy::raw_strict());

        let first = registry.render("greet", &json!({"name": "world"})).unwrap();
        assert_eq!(first, "Hello world");

        // Broken edit returns Syntax error and does NOT poison the cache.
        std::fs::write(&file, "Hello {% if %}").unwrap();
        let err = registry
            .render("greet", &json!({"name": "world"}))
            .unwrap_err();
        assert!(matches!(err, TemplateError::Syntax { .. }));

        // Fixing the file recovers immediately on the next call.
        std::fs::write(&file, "Updated {{ name }}!").unwrap();
        let recovered = registry.render("greet", &json!({"name": "world"})).unwrap();
        assert_eq!(recovered, "Updated world!");
    }

    #[test]
    fn registry_reloads_when_included_fragment_changes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("shared")).unwrap();
        let frag = dir.path().join("shared/frag.j2");
        std::fs::write(&frag, "V1").unwrap();
        std::fs::write(
            dir.path().join("main.j2"),
            "TOP {% include 'shared/frag.j2' %}",
        )
        .unwrap();

        let registry = TemplateRegistry::new(
            TemplateRoot::open(dir.path()).unwrap(),
            RenderPolicy::registry_with_includes(),
        );

        assert_eq!(registry.render("main", &json!({})).unwrap(), "TOP V1");

        // Edit ONLY the included fragment (parent `main.j2` untouched).
        std::fs::write(&frag, "V2_UPDATED").unwrap();
        assert_eq!(
            registry.render("main", &json!({})).unwrap(),
            "TOP V2_UPDATED"
        );
    }

    #[test]
    fn render_named_non_blank_rejects_whitespace_only_output() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("empty.j2"), "   \n  ").unwrap();
        let registry = TemplateRegistry::new(
            TemplateRoot::open(dir.path()).unwrap(),
            RenderPolicy::raw_strict(),
        );
        let name = TemplateName::parse("empty.j2").unwrap();
        let err = registry
            .render_named_non_blank(&name, &json!({}))
            .unwrap_err();
        assert!(matches!(err, TemplateError::BlankOutput { .. }));
    }

    #[test]
    fn strict_vs_lenient_policies_behave_as_declared() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("opt.j2"),
            "{{ required }}:{{ opt | default('fallback') }}",
        )
        .unwrap();

        let strict = TemplateRegistry::new(
            TemplateRoot::open(dir.path()).unwrap(),
            RenderPolicy::raw_strict(),
        );
        let lenient = TemplateRegistry::new(
            TemplateRoot::open(dir.path()).unwrap(),
            RenderPolicy::raw_lenient(),
        );

        assert!(strict.render("opt", &json!({})).is_err());
        assert_eq!(
            lenient.render("opt", &json!({"required": "ok"})).unwrap(),
            "ok:fallback"
        );
    }

    #[test]
    fn registry_with_includes_strips_headers_and_blocks_traversal() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("shared")).unwrap();
        std::fs::write(
            dir.path().join("shared/frag.j2"),
            "[inference]\ncontract:\n  input: {}\n---\nFRAGMENT_BODY",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("main.j2"),
            "[inference]\ncontract:\n  input: {}\n---\nTOP {% include 'shared/frag.j2' %}",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("escape.j2"),
            "{% include '../../Cargo.toml' %}",
        )
        .unwrap();

        let registry = TemplateRegistry::new(
            TemplateRoot::open(dir.path()).unwrap(),
            RenderPolicy::registry_with_includes(),
        );

        let rendered = registry.render("main", &json!({})).unwrap();
        assert_eq!(rendered, "TOP FRAGMENT_BODY");
        assert!(registry.render("escape", &json!({})).is_err());
    }

    #[test]
    fn render_one_shot_enforces_strict_mode() {
        assert_eq!(
            render_one_shot(
                "t",
                "Hi {{ who }}\r\nLine 2",
                UndefinedPolicy::Strict,
                &json!({"who": "kask"})
            )
            .unwrap(),
            "Hi kask\nLine 2"
        );
        assert!(
            render_one_shot("t", "Hi {{ missing }}", UndefinedPolicy::Strict, &json!({})).is_err()
        );
    }
}
