//! Template rendering — owned, `mtime`-checked MiniJinja registry for docproc
//! prompt templates, backed by `hkask-templates`.
//!
//! Templates live in `registry/templates/docproc/` as headerless Jinja2 files.
//! `HKASK_TEMPLATE_ROOT` names the host-seeded registry; neither the working
//! directory nor the build checkout is a deployment fallback.

use hkask_templates::{
    RenderPolicy, TemplateError, TemplateName, TemplateRegistryCache, TemplateRoot, UndefinedPolicy,
};

static DOCPROC_REGISTRY: TemplateRegistryCache =
    TemplateRegistryCache::new(RenderPolicy::raw_lenient());

/// Load a docproc template from `HKASK_TEMPLATE_ROOT/templates/docproc/<name>.j2`
/// and render it with `hkask_templates::TemplateRegistry` (`Lenient` undefined
/// behavior, raw/headerless).
///
/// Never caches failed loads or syntax errors; reloads automatically on file
/// `mtime`/length change with zero `Box::leak`.
pub(crate) fn render_docproc_template(
    template_name: &str,
    vars: &std::collections::HashMap<&str, String>,
) -> Result<String, TemplateError> {
    let basename = TemplateName::parse_basename(template_name)?;
    let root = TemplateRoot::from_env("HKASK_TEMPLATE_ROOT")?;
    let relative = TemplateName::parse(&format!("templates/docproc/{}.j2", basename.as_str()))?;
    let registry = DOCPROC_REGISTRY.get_or_init(root);

    registry
        .render_named_non_blank(&relative, vars)
        .inspect_err(|err| {
            tracing::warn!(
                target: "hkask.mcp.docproc.template",
                name = %template_name,
                error = %err,
                "Docproc template render failed"
            );
        })
}

// ── One-shot rendering (Strict, no cache) ───────────────────────────────────

/// Render a MiniJinja template from source with `Strict` undefined behavior.
/// Creates a fresh `Environment` per call — no caching, no loader.
pub(crate) fn render_one_shot(
    name: &str,
    source: &str,
    ctx: &impl serde::Serialize,
) -> Result<String, crate::McpToolError> {
    hkask_templates::render_one_shot(name, source, UndefinedPolicy::Strict, ctx).map_err(|err| {
        let stage = match &err {
            TemplateError::Syntax { .. } => "parse",
            _ => "render",
        };
        crate::McpToolError::unavailable(format!("Template {stage} failed for '{name}': {err}"))
    })
}

#[cfg(test)]
mod tests {
    //! The docproc convention: the corpus server renders these templates
    //! RAW (see `render_docproc_template` — no header stripping), so they
    //! are deliberately headerless. A docproc template that later grows an
    //! `[inference]` contract header (the dominant convention elsewhere in
    //! the registry) would leak verbatim into corpus inference prompts
    //! with no error anywhere. This guard pins the convention at the
    //! registry source the host seeds from.

    #[test]
    fn docproc_templates_stay_headerless() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../registry/templates/docproc");
        let entries = std::fs::read_dir(&base)
            .unwrap_or_else(|e| panic!("docproc registry dir unreadable: {e}"));

        let mut checked = 0usize;
        let mut violations = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.extension().is_some_and(|ext| ext == "j2") {
                continue;
            }
            checked += 1;
            let content = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{} unreadable: {e}", path.display()));

            // First content line: skip blanks and Jinja comments the same
            // way the registry loader does (a `{#` comment may span lines
            // until its closing `#}`).
            let mut rest = content.trim_start();
            loop {
                let first = rest.lines().next().unwrap_or("").trim_start();
                if first.starts_with("{#") {
                    match rest.find("#}") {
                        Some(close) => rest = rest[close + 2..].trim_start(),
                        None => break, // unterminated comment: nothing follows
                    }
                } else if first.is_empty() {
                    match rest.find('\n') {
                        Some(nl) => rest = rest[nl + 1..].trim_start(),
                        None => break,
                    }
                } else {
                    break;
                }
            }
            let first = rest.lines().next().unwrap_or("").trim();
            if first == "[inference]" || first == "---" {
                violations.push(format!(
                    "{}: first content line `{first}` — docproc templates are rendered raw and must stay headerless",
                    path.display()
                ));
            }
        }
        assert!(
            checked > 0,
            "docproc registry scan found no templates — scan path broken"
        );
        assert!(
            violations.is_empty(),
            "{} docproc template(s) carry a header the raw renderer would leak:\n{}",
            violations.len(),
            violations.join("\n")
        );
    }
}
