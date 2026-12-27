//! Strict model-facing passage-tagging protocol.
//!
//! This module owns deployed-template rendering and response correlation only.
//! Callers retain model invocation, ontology enrichment, persistence, recall,
//! and degradation policy.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use hkask_templates::{
    RenderPolicy, TemplateError, TemplateName, TemplateRegistry, TemplateRegistryCache,
    TemplateRoot,
};
use hkask_types::corpus::ExpertiseLevel;
use serde::Deserialize;
use thiserror::Error;

const TEMPLATE_NAME: &str = "tag-passages-batch";
const TEMPLATE_DIR: &str = "templates/docproc";
const MIN_CANDIDATE_TERMS: usize = 3;
const MAX_CANDIDATE_TERMS: usize = 5;
const MAX_CORRELATION_ID_LEN: usize = 32;

/// Owned-storage, `mtime`-checked template registry cache for the deployed root
/// (zero `Box::leak`). Explicit alternate roots (used by isolated tests)
/// construct a short-lived registry directly.
static DEPLOYED_REGISTRY: TemplateRegistryCache =
    TemplateRegistryCache::new(RenderPolicy::raw_strict());

/// One passage with a caller-generated, batch-local correlation identifier.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Passage {
    pub correlation_id: String,
    pub text: String,
}

impl Passage {
    pub fn new(correlation_id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            correlation_id: correlation_id.into(),
            text: text.into(),
        }
    }
}

/// Whether expertise is deterministic caller metadata or a model judgment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpertiseMode {
    ServerDerived,
    ModelAssigned,
}

/// Validated request used by the deployed tagging template and response parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassageTaggingRequest {
    passages: Vec<Passage>,
    expertise_mode: ExpertiseMode,
}

impl PassageTaggingRequest {
    /// Build a request whose short identifiers and policy can be validated
    /// before any model call.
    pub fn new(
        passages: Vec<Passage>,
        expertise_mode: ExpertiseMode,
    ) -> Result<Self, PassageTaggingError> {
        if passages.is_empty() {
            return Err(PassageTaggingError::InvalidRequest(
                "at least one passage is required".to_string(),
            ));
        }
        let mut ids = HashSet::with_capacity(passages.len());
        for passage in &passages {
            validate_correlation_id(&passage.correlation_id)?;
            if passage.text.trim().is_empty() {
                return Err(PassageTaggingError::InvalidRequest(format!(
                    "passage '{}' has blank text",
                    passage.correlation_id
                )));
            }
            if !ids.insert(passage.correlation_id.clone()) {
                return Err(PassageTaggingError::InvalidRequest(format!(
                    "duplicate correlation ID '{}'",
                    passage.correlation_id
                )));
            }
        }
        Ok(Self {
            passages,
            expertise_mode,
        })
    }

    pub fn passages(&self) -> &[Passage] {
        &self.passages
    }

    pub fn expertise_mode(&self) -> ExpertiseMode {
        self.expertise_mode
    }
}

/// One validated model result, returned in request order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassageTag {
    pub correlation_id: String,
    pub candidate_terms: Vec<String>,
    pub expertise: Option<ExpertiseLevel>,
}

/// Typed failures at the shared model-protocol boundary.
#[derive(Debug, Error)]
pub enum PassageTaggingError {
    #[error("invalid passage-tagging request: {0}")]
    InvalidRequest(String),
    #[error(
        "HKASK_TEMPLATE_ROOT is not configured; required passage-tagging template must be deployed by the host"
    )]
    TemplateRootNotConfigured,
    #[error("template root does not exist or is not a directory: {0}")]
    MissingTemplateRoot(PathBuf),
    #[error("template path escapes the deployed template root: {0}")]
    TemplateTraversal(PathBuf),
    #[error("failed to read required template {path}: {source}")]
    TemplateRead {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("required template has invalid syntax: {0}")]
    TemplateSyntax(#[source] minijinja::Error),
    #[error("required template failed to render: {0}")]
    TemplateRender(#[source] minijinja::Error),
    #[error("required template rendered blank output")]
    BlankTemplateOutput,
    #[error("invalid passage-tagging response: {0}")]
    InvalidResponse(String),
}

fn map_template_error(err: TemplateError, fallback_path: &Path) -> PassageTaggingError {
    match err {
        TemplateError::RootNotConfigured { .. } => PassageTaggingError::TemplateRootNotConfigured,
        TemplateError::RootInvalid { path, .. } => PassageTaggingError::MissingTemplateRoot(path),
        TemplateError::InvalidName { .. } => {
            PassageTaggingError::TemplateTraversal(fallback_path.to_path_buf())
        }
        TemplateError::TraversalRejected { path } => PassageTaggingError::TemplateTraversal(path),
        TemplateError::NotFound { root, template_ref } => PassageTaggingError::TemplateRead {
            path: root.join(template_ref),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "template not found"),
        },
        TemplateError::Read { path, source } => PassageTaggingError::TemplateRead { path, source },
        TemplateError::Syntax { source, .. } => PassageTaggingError::TemplateSyntax(source),
        TemplateError::Render { source, .. } => PassageTaggingError::TemplateRender(source),
        TemplateError::BlankOutput { .. } => PassageTaggingError::BlankTemplateOutput,
    }
}

/// Resolve the host-deployed template root and render the fixed tagging template.
pub fn render_deployed_tagging_prompt(
    request: &PassageTaggingRequest,
) -> Result<String, PassageTaggingError> {
    let root = TemplateRoot::from_env("HKASK_TEMPLATE_ROOT")
        .map_err(|err| map_template_error(err, Path::new(TEMPLATE_NAME)))?;
    render_with_root(root, TEMPLATE_NAME, request, true)
}

/// Render the fixed deployed tagging template at an explicit host-resolved
/// root, with owned `mtime`-checked caching.
///
/// The host process (the editor) threads the root from settings because the
/// env-var seam (`HKASK_TEMPLATE_ROOT`) only reaches MCP server child
/// processes — it is never set in the host process itself.
pub fn render_deployed_tagging_prompt_at(
    template_root: &Path,
    request: &PassageTaggingRequest,
) -> Result<String, PassageTaggingError> {
    render_named_template(template_root, TEMPLATE_NAME, request, true)
}

fn render_named_template(
    template_root: &Path,
    template_name: &str,
    request: &PassageTaggingRequest,
    cache_deployed: bool,
) -> Result<String, PassageTaggingError> {
    let fallback_path = template_root.join(template_name);
    let _ = TemplateName::parse_basename(template_name)
        .map_err(|err| map_template_error(err, &fallback_path))?;
    let root =
        TemplateRoot::open(template_root).map_err(|err| map_template_error(err, template_root))?;
    render_with_root(root, template_name, request, cache_deployed)
}

fn render_with_root(
    root: TemplateRoot,
    template_name: &str,
    request: &PassageTaggingRequest,
    cache_deployed: bool,
) -> Result<String, PassageTaggingError> {
    let fallback_path = root.as_path().join(template_name);
    let basename = TemplateName::parse_basename(template_name)
        .map_err(|err| map_template_error(err, &fallback_path))?;
    let relative = TemplateName::parse(&format!("{TEMPLATE_DIR}/{}.j2", basename.as_str()))
        .map_err(|err| map_template_error(err, &fallback_path))?;

    let registry = if cache_deployed {
        DEPLOYED_REGISTRY.get_or_init(root)
    } else {
        std::sync::Arc::new(TemplateRegistry::new(root, RenderPolicy::raw_strict()))
    };

    let context = serde_json::json!({
        "passages": request.passages,
        "expertise_mode": request.expertise_mode,
    });
    registry
        .render_named_non_blank(&relative, &context)
        .map_err(|err| map_template_error(err, &fallback_path))
}

#[derive(Debug, Deserialize)]
struct WireTag(String, Vec<String>, Option<String>);

/// Validate and correlate one model response. The outer array and three-field
/// tuple are mandatory; singleton objects and positional compatibility are not
/// accepted.
pub fn parse_tagging_response(
    request: &PassageTaggingRequest,
    response: &str,
) -> Result<Vec<PassageTag>, PassageTaggingError> {
    let extracted = hkask_types::json_extract::extract_json_from_response(response);
    let wire: Vec<WireTag> = serde_json::from_str(&extracted).map_err(|error| {
        PassageTaggingError::InvalidResponse(format!(
            "expected an array of three-field tuples: {error}"
        ))
    })?;
    if wire.len() != request.passages.len() {
        return Err(PassageTaggingError::InvalidResponse(format!(
            "expected {} results, got {}",
            request.passages.len(),
            wire.len()
        )));
    }

    let expected: HashSet<&str> = request
        .passages
        .iter()
        .map(|passage| passage.correlation_id.as_str())
        .collect();
    let mut correlated = HashMap::with_capacity(wire.len());
    for WireTag(correlation_id, candidate_terms, expertise) in wire {
        if !expected.contains(correlation_id.as_str()) {
            return Err(PassageTaggingError::InvalidResponse(format!(
                "unknown correlation ID '{correlation_id}'"
            )));
        }
        if correlated.contains_key(&correlation_id) {
            return Err(PassageTaggingError::InvalidResponse(format!(
                "duplicate correlation ID '{correlation_id}'"
            )));
        }
        let candidate_terms = validate_candidate_terms(candidate_terms)?;
        let expertise = validate_expertise(expertise, request.expertise_mode)?;
        correlated.insert(
            correlation_id.clone(),
            PassageTag {
                correlation_id,
                candidate_terms,
                expertise,
            },
        );
    }

    request
        .passages
        .iter()
        .map(|passage| {
            correlated.remove(&passage.correlation_id).ok_or_else(|| {
                PassageTaggingError::InvalidResponse(format!(
                    "omitted correlation ID '{}'",
                    passage.correlation_id
                ))
            })
        })
        .collect()
}

fn validate_correlation_id(id: &str) -> Result<(), PassageTaggingError> {
    if id.is_empty()
        || id.len() > MAX_CORRELATION_ID_LEN
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(PassageTaggingError::InvalidRequest(format!(
            "correlation ID '{id}' must be 1-{MAX_CORRELATION_ID_LEN} ASCII letters, digits, '-' or '_'"
        )));
    }
    Ok(())
}

fn validate_candidate_terms(
    candidate_terms: Vec<String>,
) -> Result<Vec<String>, PassageTaggingError> {
    let candidate_terms: Vec<String> = candidate_terms
        .into_iter()
        .map(|term| term.trim().to_string())
        .collect();
    let unique: HashSet<&str> = candidate_terms.iter().map(String::as_str).collect();
    if !(MIN_CANDIDATE_TERMS..=MAX_CANDIDATE_TERMS).contains(&candidate_terms.len())
        || candidate_terms.iter().any(String::is_empty)
        || unique.len() != candidate_terms.len()
    {
        return Err(PassageTaggingError::InvalidResponse(format!(
            "candidate terms must contain {MIN_CANDIDATE_TERMS}-{MAX_CANDIDATE_TERMS} unique nonblank strings"
        )));
    }
    Ok(candidate_terms)
}

fn validate_expertise(
    expertise: Option<String>,
    mode: ExpertiseMode,
) -> Result<Option<ExpertiseLevel>, PassageTaggingError> {
    match (mode, expertise.as_deref()) {
        (ExpertiseMode::ServerDerived, None) => Ok(None),
        (ExpertiseMode::ServerDerived, Some(_)) => Err(PassageTaggingError::InvalidResponse(
            "expertise must be null in server-derived mode".to_string(),
        )),
        (ExpertiseMode::ModelAssigned, Some("practitioner")) => {
            Ok(Some(ExpertiseLevel::Practitioner))
        }
        (ExpertiseMode::ModelAssigned, Some("analyst")) => Ok(Some(ExpertiseLevel::Analyst)),
        (ExpertiseMode::ModelAssigned, Some("researcher")) => Ok(Some(ExpertiseLevel::Researcher)),
        (ExpertiseMode::ModelAssigned, _) => Err(PassageTaggingError::InvalidResponse(
            "expertise must be practitioner, analyst, or researcher in model-assigned mode"
                .to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(mode: ExpertiseMode) -> PassageTaggingRequest {
        PassageTaggingRequest::new(
            vec![
                Passage::new("p0", "first passage"),
                Passage::new("p1", "second passage"),
            ],
            mode,
        )
        .expect("valid request")
    }

    /// expect: "Passage tags remain attached to their requested passages even when the model reorders results."
    /// [P3] Motivating: Generative Space — reusable semantic metadata stays correlated with its source passage.
    /// [P1] Constraining: exact identifiers prevent one passage from receiving another passage's tags.
    /// pre: the response contains every requested identifier exactly once.
    /// post: results are returned in request order with tags selected by identifier, not position.
    #[test]
    fn reordered_results_correlate_by_exact_id() {
        let request = request(ExpertiseMode::ServerDerived);
        let response = r#"[["p1",["second","passage","result"],null],["p0",["first","passage","result"],null]]"#;
        let tags = parse_tagging_response(&request, response).expect("response correlates");
        assert_eq!(
            tags.iter()
                .map(|tag| tag.correlation_id.as_str())
                .collect::<Vec<_>>(),
            vec!["p0", "p1"]
        );
        assert_eq!(tags[0].candidate_terms[0], "first");
        assert_eq!(tags[1].candidate_terms[0], "second");
    }

    #[test]
    fn exact_id_set_and_tuple_shape_are_mandatory() {
        let request = request(ExpertiseMode::ServerDerived);
        for response in [
            r#"[["p0",["a","b","c"],null],["invented",["a","b","c"],null]]"#,
            r#"[["p0",["a","b","c"],null],["p0",["a","b","c"],null]]"#,
            r#"[["p0",["a","b","c"],null]]"#,
            r#"{"correlation_id":"p0"}"#,
            r#"[[[],["a","b","c"],null],[[],["a","b","c"],null]]"#,
        ] {
            assert!(
                parse_tagging_response(&request, response).is_err(),
                "{response}"
            );
        }
    }

    #[test]
    fn candidate_terms_and_expertise_obey_request_policy() {
        let server = request(ExpertiseMode::ServerDerived);
        assert!(
            parse_tagging_response(
                &server,
                r#"[["p0",["a","b"],null],["p1",["d","e","f"],null]]"#
            )
            .is_err()
        );
        assert!(
            parse_tagging_response(
                &server,
                r#"[["p0",["a","b","c"],"analyst"],["p1",["d","e","f"],null]]"#
            )
            .is_err()
        );

        let model = request(ExpertiseMode::ModelAssigned);
        let tags = parse_tagging_response(
            &model,
            r#"[["p0",["a","b","c"],"researcher"],["p1",["d","e","f"],"analyst"]]"#,
        )
        .expect("valid model expertise");
        assert_eq!(tags[0].expertise, Some(ExpertiseLevel::Researcher));
        assert!(
            parse_tagging_response(
                &model,
                r#"[["p0",["a","b","c"],null],["p1",["d","e","f"],"analyst"]]"#
            )
            .is_err()
        );
    }

    fn write_template(root: &Path, source: &str) {
        let directory = root.join(TEMPLATE_DIR);
        std::fs::create_dir_all(&directory).expect("create template directory");
        std::fs::write(directory.join(format!("{TEMPLATE_NAME}.j2")), source)
            .expect("write template");
    }

    #[test]
    fn required_template_failures_are_typed() {
        let render_tagging_prompt = |root: &Path, request: &PassageTaggingRequest| {
            render_named_template(root, TEMPLATE_NAME, request, false)
        };
        let missing = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            render_tagging_prompt(
                &missing.path().join("absent"),
                &request(ExpertiseMode::ServerDerived)
            ),
            Err(PassageTaggingError::MissingTemplateRoot(_))
        ));
        assert!(matches!(
            render_tagging_prompt(missing.path(), &request(ExpertiseMode::ServerDerived)),
            Err(PassageTaggingError::TemplateRead { .. })
        ));

        let syntax = tempfile::tempdir().expect("tempdir");
        write_template(syntax.path(), "{% if %}");
        assert!(matches!(
            render_tagging_prompt(syntax.path(), &request(ExpertiseMode::ServerDerived)),
            Err(PassageTaggingError::TemplateSyntax(_))
        ));

        let undefined = tempfile::tempdir().expect("tempdir");
        write_template(undefined.path(), "{{ missing_variable }}");
        assert!(matches!(
            render_tagging_prompt(undefined.path(), &request(ExpertiseMode::ServerDerived)),
            Err(PassageTaggingError::TemplateRender(_))
        ));

        let blank = tempfile::tempdir().expect("tempdir");
        write_template(blank.path(), "{# blank #}");
        assert!(matches!(
            render_tagging_prompt(blank.path(), &request(ExpertiseMode::ServerDerived)),
            Err(PassageTaggingError::BlankTemplateOutput)
        ));
    }

    #[test]
    fn template_name_traversal_is_rejected() {
        let root = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            render_named_template(
                root.path(),
                "../secret",
                &request(ExpertiseMode::ServerDerived),
                false,
            ),
            Err(PassageTaggingError::TemplateTraversal(_))
        ));
    }

    /// The host-threaded variant must render the same deployed template the
    /// env-resolved path uses — the editor process never has the env var
    /// set, so in-process tagging depends entirely on this entry point.
    #[test]
    fn explicit_root_variant_renders_the_deployed_template() {
        let root = tempfile::tempdir().expect("tempdir");
        write_template(root.path(), "SENTINEL-ROOT {{ passages[0].text }}");
        let request = request(ExpertiseMode::ModelAssigned);
        for attempt in 0..2 {
            let rendered =
                render_deployed_tagging_prompt_at(root.path(), &request).expect("render");
            assert!(
                rendered.starts_with("SENTINEL-ROOT"),
                "attempt {attempt}: prompt must come from the explicit root's template"
            );
            assert!(
                rendered.contains("first passage"),
                "attempt {attempt}: passage text reaches the template"
            );
        }
    }

    /// expect: "The deployed tagging template's ID instructions hold for every caller's ID vocabulary, not just one's."
    /// Root-cause pin for a cross-caller ID-vocabulary failure
    /// ("invalid passage-tagging response: unknown correlation ID
    /// 'item-0'"): the shared template claimed every ID is an
    /// "item-<number>" string while another caller sends
    /// "chunk-<number>" (the corpus caller sends "item-<number>"), so a
    /// model obeying the template prose over the rendered headers returned
    /// an ID the validator correctly rejected. The template must state the
    /// echo contract caller-neutrally.
    /// pre: the deployed template renders a request whose IDs use the
    /// caller's chunk-<number> shape.
    /// post: the rendered prompt carries the actual IDs and carries no
    /// caller-specific ID-shape claim that contradicts them.
    #[test]
    fn deployed_template_id_instructions_are_caller_neutral() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../registry");
        let request = PassageTaggingRequest::new(
            vec![
                Passage::new("chunk-0", "first delegation chunk"),
                Passage::new("chunk-1", "second delegation chunk"),
            ],
            ExpertiseMode::ModelAssigned,
        )
        .expect("valid request");
        let rendered =
            render_deployed_tagging_prompt_at(&root, &request).expect("deployed template renders");
        assert!(
            rendered.contains("--- Passage chunk-0 ---")
                && rendered.contains("--- Passage chunk-1 ---"),
            "the rendered prompt must show the caller's actual IDs"
        );
        assert!(
            !rendered.contains("item-<number>"),
            "the shared template must not claim a caller-specific ID shape: a model \
             obeying the old 'item-<number>' prose over the rendered \
             chunk-<number> headers"
        );
    }
}
