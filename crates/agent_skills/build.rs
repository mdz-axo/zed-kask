//! Build script — bundle the kask SKILL.md files as a one-time seed payload.
//!
//! Scans `../../.agents/skills/*/SKILL.md` (the kask skill catalog authored
//! in this repo) and emits a static `SHIPPED_SKILL_SEED_ENTRIES: &[(&str, &str)]`
//! array of `(name, content)` pairs, sorted by name.
//!
//! This payload is **seed-only**: in a development checkout, shipped skills
//! load directly from the authored files and old global copies are removed.
//! Without the checkout, `seed_shipped_skills` materialises the compiled
//! payload in the global skills directory. Discovery reads one disk source
//! for each skill; it never reads this payload directly.
//!
//! The SKILL.md files are the *interface* (frontmatter parsed for discovery);
//! the *implementation* (YAML manifests + Jinja2 templates) is seeded to disk
//! separately by the skill seeding path.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::PathBuf;

/// Maximum allowed description length in bytes. Mirrors
/// `agent_skills::MAX_SKILL_DESCRIPTION_LEN`. Duplicated here because build
/// scripts can't depend on the crate they build. If this value changes,
/// update `MAX_SKILL_DESCRIPTION_LEN` in `agent_skills.rs` too.
const MAX_SKILL_DESCRIPTION_LEN: usize = 1024;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    // crates/agent_skills → repo root
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("Could not locate repo root from agent_skills manifest dir");

    let skills_dir = repo_root.join(".agents/skills");
    let mut entries = Vec::new();
    if skills_dir.is_dir() {
        for entry in fs::read_dir(&skills_dir).expect("read .agents/skills") {
            let entry = entry.expect("dir entry");
            let skill_md = entry.path().join("SKILL.md");
            if skill_md.is_file() {
                let name = entry
                    .file_name()
                    .to_str()
                    .expect("UTF-8 skill directory name")
                    .to_string();
                entries.push((name, skill_md));
            }
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    // Validate every embedded skill's description at build time. A shipped
    // SKILL.md with an over-long description is a build-time bug — it would
    // be silently dropped from the catalog at runtime by
    // `parse_embedded_global_skill` (which calls `validate_description`).
    // Failing the build here turns a silent runtime WARN into a loud
    // compile error, catching the regression before it ships.
    let mut failures = Vec::new();
    let mut core_names = Vec::new();
    let mut dependencies_by_skill: Vec<(String, Vec<String>)> = Vec::new();

    for (name, path) in &entries {
        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => {
                failures.push(format!("{name}: failed to read SKILL.md: {e}"));
                continue;
            }
        };
        match validate_embedded_skill_frontmatter(name, &content) {
            Ok((frontmatter, deps)) => {
                // The core list is DERIVED from the same frontmatter the
                // validator already parsed — the frontmatter is the single
                // source of truth; the constant is generated, never
                // hand-maintained.
                if extract_raw_yaml_scalar(frontmatter, "core").as_deref() == Some("true") {
                    core_names.push(name.clone());
                }
                dependencies_by_skill.push((name.clone(), deps));
            }
            Err(msg) => failures.push(format!("{name}: {msg}")),
        }
    }

    // Validate dependency existence, uniqueness, no self-dependencies, and
    // core delegation closure (Rule 3: all delegation targets of a core skill
    // must also be core).
    let known_names: HashSet<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    let core_set: HashSet<&str> = core_names.iter().map(|name| name.as_str()).collect();
    for (skill_name, deps) in &dependencies_by_skill {
        let is_core = core_set.contains(skill_name.as_str());
        let mut seen = HashSet::new();
        for dep in deps {
            if dep == skill_name {
                failures.push(format!(
                    "{skill_name}: skill cannot declare itself in `dependencies:`"
                ));
                continue;
            }
            if !seen.insert(dep.as_str()) {
                failures.push(format!(
                    "{skill_name}: duplicate dependency `{dep}` in `dependencies:`"
                ));
                continue;
            }
            if !known_names.contains(dep.as_str()) {
                failures.push(format!(
                    "{skill_name}: declared dependency `{dep}` does not exist in .agents/skills/"
                ));
            } else if is_core && !core_set.contains(dep.as_str()) {
                failures.push(format!(
                    "{skill_name}: core skill declares non-core dependency `{dep}` \
                     (all delegation targets of a core skill must also be core)"
                ));
            }
        }
    }

    if !failures.is_empty() {
        panic!(
            "Shipped skill seed validation failed ({} failure(s)):\n  - {}\n\
             Fix the offending SKILL.md frontmatter (description <= {MAX_SKILL_DESCRIPTION_LEN} bytes, \
             valid audience in {{user, platform, curator}}, valid dependencies, and core delegation closure).",
            failures.len(),
            failures.join("\n  - "),
        );
    }

    let mut code = String::new();
    code.push_str(
        "// Auto-generated by build.rs — seed payload for shipped kask SKILL.md files.\n",
    );
    code.push_str("// Do not edit manually. Regenerated on every build.\n\n");
    code.push_str("pub(crate) static SHIPPED_SKILL_SEED_ENTRIES: &[(&str, &str)] = &[\n");
    for (name, path) in &entries {
        let abs = path.to_str().expect("UTF-8 SKILL.md path");
        code.push_str(&format!("    ({name:?}, include_str!({abs:?})),\n"));
    }
    code.push_str("];\n");

    // The core-skill list, derived from the shipped `core: true` frontmatter.
    // Generated on every build — never hand-maintained. Consumers go through
    // `is_core_skill` / `is_reserved_skill_name`.
    code.push_str("\n/// Core skills, derived at build time from the shipped SKILL.md\n");
    code.push_str("/// frontmatter (`core: true`) — the frontmatter is the single source of\n");
    code.push_str("/// truth for which skills are core.\n");
    code.push_str("pub const CORE_SKILL_NAMES: &[&str] = &[\n");
    for name in &core_names {
        code.push_str(&format!("    \"{name}\",\n"));
    }
    code.push_str("];\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::write(out_dir.join("embedded_global_skills.rs"), code)
        .expect("write generated embedded_global_skills.rs");

    // ── Template seed payload ──
    // Scan kask/registry/templates/ recursively for .j2 templates and .yaml
    // reference files, and embed them as (relative_path, content) pairs.
    // Seeded to disk at startup by `agent_skills::seed_templates`.
    // Reference YAMLs are cited by skills from the seeded tree; without
    // seeding, production agents (no source checkout) follow those
    // citations into files that were never written.
    let templates_dir = repo_root.join("kask/registry/templates");
    let mut template_entries = Vec::new();
    if templates_dir.is_dir() {
        collect_template_files(&templates_dir, &templates_dir, &mut template_entries);
    }
    template_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut template_code = String::new();
    template_code
        .push_str("// Auto-generated by build.rs — seed payload for kask registry templates.\n");
    template_code.push_str("// Do not edit manually. Regenerated on every build.\n\n");
    template_code.push_str(
        "pub(crate) static SHIPPED_TEMPLATE_SEED_ENTRIES: &[(&str, &str)] = &[
",
    );
    for (rel, path) in &template_entries {
        let rel_posix = rel.replace('\\', "/");
        let abs = path.to_str().expect("UTF-8 template path");
        template_code.push_str(&format!("    ({rel_posix:?}, include_str!({abs:?})),\n"));
    }
    template_code.push_str(
        "];
",
    );

    fs::write(out_dir.join("embedded_templates.rs"), template_code)
        .expect("write generated embedded_templates.rs");

    // Rebuild when templates change.
    if templates_dir.is_dir() {
        println!("cargo:rerun-if-changed={}", templates_dir.display());
        for (_, path) in &template_entries {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }

    // Rebuild when the skill set changes or any SKILL.md is touched.
    println!("cargo:rerun-if-changed={}", skills_dir.display());
    for (_, path) in &entries {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

/// Recursively collect `.j2` prompt templates and `.yaml` reference files
/// from a directory, computing paths relative to the base directory.
fn collect_template_files(base: &PathBuf, dir: &PathBuf, out: &mut Vec<(String, PathBuf)>) {
    for entry in fs::read_dir(dir).expect("read template directory") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_template_files(base, &path, out);
        } else if path.extension().is_some_and(|e| e == "j2" || e == "yaml") {
            let rel = path
                .strip_prefix(base)
                .expect("template path under base")
                .to_str()
                .expect("UTF-8 template relative path")
                .to_string();
            out.push((rel, path));
        }
    }
}

/// Validate a shipped SKILL.md's frontmatter at build time. Mirrors the
/// runtime checks in `parse_skill_file_content_for_loading` so a build break
/// here corresponds exactly to a runtime load failure there. Only checks the
/// fields that discovery hard-rejects on: name and description. Returns the
/// extracted frontmatter block on success (the caller derives the core-skill
/// list from it).
fn validate_embedded_skill_frontmatter<'a>(
    name: &str,
    content: &'a str,
) -> Result<(&'a str, Vec<String>), String> {
    let content = content.trim_start();
    if !content.starts_with("---") {
        return Err("SKILL.md must start with YAML frontmatter (---)".into());
    }
    // Extract the frontmatter block (between the first and second `---` lines).
    let after_opener = &content[3..];
    let newline_idx = after_opener
        .find('\n')
        .ok_or_else(|| "SKILL.md frontmatter has no closing ---".to_string())?;
    let rest = &after_opener[newline_idx + 1..];
    let closer_idx = rest
        .find("\n---")
        .ok_or_else(|| "SKILL.md frontmatter has no closing ---".to_string())?;
    let frontmatter = &rest[..closer_idx];

    // Parse the `name:` field and confirm it matches the directory name.
    // (Mirrors `validate_name`.)
    let parsed_name = extract_yaml_scalar(frontmatter, "name")
        .ok_or_else(|| "SKILL.md frontmatter missing `name:` field".to_string())?;
    if parsed_name != name {
        return Err(format!(
            "SKILL.md `name: {parsed_name}` does not match directory name `{name}`"
        ));
    }
    if parsed_name.is_empty() {
        return Err("Skill name cannot be empty".into());
    }
    if parsed_name.len() > 64 {
        return Err(format!(
            "Skill name must be at most 64 characters (got {})",
            parsed_name.len()
        ));
    }
    if parsed_name.starts_with('-') || parsed_name.ends_with('-') {
        return Err("Skill name must not start or end with a hyphen".into());
    }
    if !parsed_name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("Skill name must contain only lowercase letters, numbers, and hyphens".into());
    }

    // Parse the `description:` field and check its Unicode character length.
    // (Mirrors `validate_description` in `agent_skills.rs`.)
    let description = extract_yaml_description(frontmatter)?;
    if description.trim().is_empty() {
        return Err("Skill description cannot be empty".into());
    }
    let desc_len = description.chars().count();
    if desc_len > MAX_SKILL_DESCRIPTION_LEN {
        return Err(format!(
            "Skill description is {desc_len} characters, must be at most \
             {MAX_SKILL_DESCRIPTION_LEN} characters"
        ));
    }

    // Validate the `core` field if present. Must be a bare `true` or `false`
    // (unquoted). `serde_yaml_ng` (used at runtime by
    // `parse_skill_file_content_for_loading`) rejects quoted booleans like
    // `core: "true"` with `invalid type: string, expected a boolean`, so
    // the build-time check must reject them too — otherwise a build passes
    // with a `core:` value that silently drops the skill from the catalog at
    // runtime.
    if let Some(raw_core) = extract_raw_yaml_scalar(frontmatter, "core") {
        let trimmed = raw_core.trim();
        if trimmed.starts_with('"') || trimmed.starts_with('\'') {
            return Err(format!(
                "SKILL.md `core:` field must be an unquoted boolean \
                 (true or false), got quoted value `{trimmed}`"
            ));
        }
        if trimmed != "true" && trimmed != "false" {
            return Err(format!(
                "SKILL.md `core:` field must be `true` or `false` (got `{trimmed}`)"
            ));
        }
    }

    // Validate `audience:` on every shipped skill. Must be one of the three
    // closed purpose classes: user, platform, or curator.
    let audience = extract_yaml_scalar(frontmatter, "audience").ok_or_else(|| {
        "SKILL.md frontmatter missing `audience:` field (expected `user`, `platform`, or `curator`)"
            .to_string()
    })?;
    if !matches!(audience.as_str(), "user" | "platform" | "curator") {
        return Err(format!(
            "SKILL.md `audience:` must be `user`, `platform`, or `curator` (got `{audience}`)"
        ));
    }

    // Parse optional `dependencies:` list for cross-skill validation.
    let dependencies = extract_yaml_string_list(frontmatter, "dependencies")?;

    Ok((frontmatter, dependencies))
}

/// Extract an optional YAML string list (`key: [a, b]` or block `- a\n- b`)
/// from frontmatter. Returns an empty Vec if the key is absent.
fn extract_yaml_string_list(frontmatter: &str, key: &str) -> Result<Vec<String>, String> {
    let lines: Vec<&str> = frontmatter.lines().collect();
    let prefix = format!("{key}:");
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with(&prefix) {
            continue;
        }
        let rest = trimmed[prefix.len()..].trim();
        if rest.is_empty() {
            // Block sequence form: indented `- item` lines.
            let mut items = Vec::new();
            for cont in &lines[i + 1..] {
                let cont_trimmed = cont.trim();
                if cont_trimmed.is_empty() {
                    continue;
                }
                if !cont.starts_with(' ') && !cont.starts_with('\t') {
                    break;
                }
                if let Some(item) = cont_trimmed.strip_prefix('-') {
                    let unquoted = unquote_yaml_item(item.trim());
                    if !unquoted.is_empty() {
                        items.push(unquoted);
                    }
                } else {
                    break;
                }
            }
            return Ok(items);
        }
        if rest.starts_with('[') && rest.ends_with(']') {
            let inner = rest[1..rest.len() - 1].trim();
            if inner.is_empty() {
                return Ok(Vec::new());
            }
            let items = inner
                .split(',')
                .map(|s| unquote_yaml_item(s.trim()))
                .filter(|s| !s.is_empty())
                .collect();
            return Ok(items);
        }
        return Err(format!(
            "SKILL.md `{key}:` must be a YAML list (`[a, b]` or block `- a`), got `{rest}`"
        ));
    }
    Ok(Vec::new())
}

fn unquote_yaml_item(item: &str) -> String {
    if ((item.starts_with('"') && item.ends_with('"'))
        || (item.starts_with('\'') && item.ends_with('\'')))
        && item.len() >= 2
    {
        item[1..item.len() - 1].to_string()
    } else {
        item.to_string()
    }
}

/// Extract a simple YAML scalar value (`key: value`) from frontmatter.
/// Handles quoted strings (`key: "value"`) by stripping the quotes and
/// unescaping `\"` and `\\`. Does not handle block scalars — use
/// `extract_yaml_description` for those.
fn extract_yaml_scalar(frontmatter: &str, key: &str) -> Option<String> {
    extract_raw_yaml_scalar(frontmatter, key).map(|raw| {
        let value = raw.trim();
        if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
            value[1..value.len() - 1]
                .replace("\\\"", "\"")
                .replace("\\\\", "\\")
        } else {
            value.to_string()
        }
    })
}

/// Extract the raw (unstripped, quote-preserving) value of a simple YAML
/// scalar (`key: value`) from frontmatter. Used by validators that need to
/// distinguish quoted from unquoted values (e.g. `core:` must be a bare
/// boolean, not a quoted string).
fn extract_raw_yaml_scalar(frontmatter: &str, key: &str) -> Option<String> {
    for line in frontmatter.lines() {
        let line = line.trim_start();
        let prefix = format!("{key}:");
        if line.starts_with(&prefix) {
            return Some(line[prefix.len()..].trim().to_string());
        }
    }
    None
}

/// Extract the `description:` field from frontmatter, handling both scalar
/// (`description: "..."`) and block-scalar (`description: >\n  ...`) forms.
/// For block scalars, joins the indented continuation lines with spaces
/// (matching YAML `>` folding semantics) and returns the logical value.
fn extract_yaml_description(frontmatter: &str) -> Result<String, String> {
    let lines: Vec<&str> = frontmatter.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("description:") {
            continue;
        }
        let value = trimmed["description:".len()..].trim();
        // Scalar form: `description: "..."` or `description: ...`
        if !value.is_empty() && value != ">" && value != "|" {
            if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
                return Ok(value[1..value.len() - 1]
                    .replace("\\\"", "\"")
                    .replace("\\\\", "\\"));
            }
            return Ok(value.to_string());
        }
        // Block scalar form: `description: >` followed by indented lines.
        let mut folded = String::new();
        for cont in &lines[i + 1..] {
            if !cont.starts_with("  ") {
                break;
            }
            let unindented = &cont[2..];
            if !folded.is_empty() {
                folded.push(' ');
            }
            folded.push_str(unindented);
        }
        return Ok(folded.trim().to_string());
    }
    Err("SKILL.md frontmatter missing `description:` field".into())
}
