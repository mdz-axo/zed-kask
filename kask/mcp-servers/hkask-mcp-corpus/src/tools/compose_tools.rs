//! Compose and rewrite tools — LLM-based prose generation.
//!
//! These tools generate prose in a specified style using exemplar retrieval
//! and centroid validation. When a `config_path` is provided, the cognition
//! config (Jinja2 system prompt template, embedding model, retrieval
//! parameters, validation thresholds) is loaded from a YAML file — this is
//! how mashup and style-synthesizer configs are used. When no `config_path`
//! is provided, a generic inline config is constructed from the tool
//! parameters.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::{McpToolError, Parameters, execute_tool, tool, tool_router};

/// The configured embedding model, resolved the way `corpus_embed` and
/// `corpus_query` resolve it: an explicitly blank setting is a refusal
/// naming the setting, not a silent return to the code default.
fn embedding_model() -> Result<String, McpToolError> {
    crate::default_embedding_model().ok_or_else(crate::helpers::no_embedding_model)
}

/// Resolve the generation model from the environment — fail-visible: an
/// unset model is a typed error naming the setting, never an empty string
/// handed to the provider (the operator's no-hidden-models spec).
fn generation_model() -> Result<String, McpToolError> {
    let model = hkask_inference::InferenceConfig::from_env().default_model;
    if model.trim().is_empty() {
        return Err(McpToolError::permission_denied(
            "no generation model configured — set kask.models.default_model (injected as HKASK_DEFAULT_MODEL); kask never falls back to a hidden code constant",
        ));
    }
    Ok(model)
}

/// Load a `CognitionConfig` from a YAML file, applying path containment.
fn load_cognition_config(
    config_path: &str,
    author: &str,
) -> Result<crate::compose::CognitionConfig, McpToolError> {
    // config_path is LLM-reachable, so apply path containment (CWE-22/200)
    // to prevent traversal outside the project root or kask data dir.
    let resolved_path = hkask_mcp_server::server::contain_for_read(config_path)?;
    let yaml_str = std::fs::read_to_string(&resolved_path).map_err(|e| {
        McpToolError::invalid_argument(format!(
            "Failed to read cognition config at {}: {e}",
            resolved_path.display()
        ))
    })?;

    let mut config: crate::compose::CognitionConfig =
        serde_yaml_ng::from_str(&yaml_str).map_err(|e| {
            McpToolError::invalid_argument(format!(
                "Failed to parse cognition config at {}: {e}",
                resolved_path.display()
            ))
        })?;

    // The author from the tool call takes precedence over the YAML's author
    // field — the YAML declares the style, the tool call selects which
    // exemplar's corpus to compose against.
    if !author.is_empty() {
        config.author = author.to_string();
    }

    Ok(config)
}

/// Build a `CognitionConfig` inline with the caller-validated embedding
/// model (see `resolve_cognition_config` — the fail-visible gate).
fn inline_cognition_config_with(
    author: &str,
    embed_model: String,
) -> crate::compose::CognitionConfig {
    crate::compose::CognitionConfig {
        author: author.to_string(),
        jinja2_template: None,
        embedding: crate::compose::EmbeddingSection {
            model: embed_model,
            dim: hkask_storage::embedding_dim(),
            centroid_entity_ref: crate::compose::style_centroid_ref(author, None),
            retrieval: Default::default(),
        },
        validation: crate::compose::ValidationSection {
            centroid_distance_max: crate::compose::DEFAULT_CENTROID_DISTANCE_MAX,
        },
    }
}

/// Resolve cognition config: load from YAML if config_path is provided,
/// otherwise construct inline. Fail-visible: an inline config REQUIRES a
/// configured embedding model — empty is a typed error naming the setting,
/// never a hidden constant (the operator's no-hidden-models spec).
fn resolve_cognition_config(
    config_path: Option<&str>,
    author: &str,
) -> Result<crate::compose::CognitionConfig, McpToolError> {
    match config_path {
        Some(path) if !path.trim().is_empty() => load_cognition_config(path, author),
        _ => Ok(inline_cognition_config_with(author, embedding_model()?)),
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComposeRequest {
    pub prompt: String,
    pub author: String,
    pub db_path: String,
    /// Optional path to a cognition config YAML (e.g. a mashup or style
    /// synthesizer config). When provided, the Jinja2 template, embedding
    /// model, retrieval parameters, and validation thresholds are loaded
    /// from the file. When omitted, a generic inline config is used.
    #[serde(default)]
    pub config_path: Option<String>,
    #[serde(default)]
    pub no_validate: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RewriteRequest {
    pub content: String,
    pub author: String,
    pub db_path: String,
    #[serde(default = "default_composite")]
    pub dimension: String,
    /// Optional path to a cognition config YAML. When provided, the Jinja2
    /// template and validation thresholds are loaded from the file.
    #[serde(default)]
    pub config_path: Option<String>,
}

fn default_composite() -> String {
    "composite".to_string()
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CentroidRequest {
    pub author: String,
    pub db_path: String,
    /// Optional contained UTF-8 file: one existing entity ref per nonblank line.
    /// Repeated refs count once; missing eligible refs fail without storing a centroid.
    #[serde(default)]
    pub refs_file: Option<String>,
    /// Optional quality dimension, stored at style:{author}:{dimension}:centroid.
    /// Omit to retain style:{author}:centroid. This is not the vector size.
    #[serde(default)]
    pub dimension: Option<String>,
}

fn normalize_dimension(dimension: &str) -> Result<String, McpToolError> {
    let dimension = dimension.trim().to_lowercase();
    if dimension.is_empty() || dimension.contains(':') {
        return Err(McpToolError::invalid_argument(
            "dimension must be nonblank and contain no ':' namespace separator",
        ));
    }
    Ok(dimension)
}

fn load_centroid_refs(refs_file: &str) -> Result<Vec<String>, McpToolError> {
    let path = hkask_mcp_server::server::contain_for_read(refs_file)?;
    let text = std::fs::read_to_string(&path).map_err(|error| {
        McpToolError::invalid_argument(format!(
            "Failed to read refs_file {}: {error}",
            path.display()
        ))
    })?;
    let refs: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect();
    if refs.is_empty() {
        return Err(McpToolError::invalid_argument(
            "refs_file contains no entity refs",
        ));
    }
    Ok(refs)
}

#[tool_router(router = compose_router, vis = "pub")]
impl crate::CorpusServer {
    #[tool(
        description = "Generate prose in an author's style using exemplar retrieval and centroid validation. When config_path is provided, loads a cognition config YAML (mashup or style synthesizer) for the Jinja2 system prompt and validation thresholds. The db_path connects to the corpus memory DB for exemplar retrieval; the DB passphrase resolves server-side and is never model-supplied."
    )]
    pub async fn corpus_compose(
        &self,
        Parameters(params): Parameters<ComposeRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "corpus_compose", async {
            let db_passphrase = crate::helpers::resolve_corpus_passphrase()?;
            let db_path = crate::helpers::existing_db_read_only(&params.db_path)?;
            let config = resolve_cognition_config(params.config_path.as_deref(), &params.author)?;
            // After the config gate: with every model unset, the embedding
            // refusal is the contract (containment's unset-models pin);
            // the generation gate fires only when the embedding model is
            // configured and the generation model is not.
            let gen_model = generation_model()?;

            let request = crate::compose::ComposeRequest {
                prompt: params.prompt,
                db_path: PathBuf::from(db_path),
                db_passphrase,
                cognition: config,
                inference: self.inference_router.clone(),
                generation_model: gen_model,
                no_validate: params.no_validate,
                read_only: true,
                // Read-only opens never consult the registry; a fresh empty
                // one keeps this request independent of any other operation.
                registry: hkask_storage::DatabaseRegistry::new(),
            };

            let result = crate::compose::ComposeService::compose(request)
                .await
                .map_err(|error| {
                    McpToolError::new(error.kind, format!("Compose failed: {}", error.message))
                })?;

            Ok(json!({
                "prose": result.generated_prose,
                "centroid_missing": result.centroid_missing,
                "exemplar_count": result.exemplar_count,
                "method_signals_missing": result.method_signals_missing,
                "excluded_model_mismatch": result.excluded_model_mismatch,
                "condensed_cliques": result
                    .condensed_cliques
                    .iter()
                    .map(|clique| json!({
                        "representative": clique.representative,
                        "members": clique.member_entity_refs,
                        "salience": clique.salience,
                    }))
                    .collect::<Vec<_>>(),
                "centroid_distance": result.validation.as_ref().map(|v| v.distance),
                "style_passed": result.validation.map(|v| v.passed),
            }))
        })
        .await
    }

    #[tool(
        description = "Compute and store a style centroid from existing embeddings. By default averages the style:{author}: prefix and stores style:{author}:centroid. Optional path-contained refs_file selects newline-delimited entity refs without copying embeddings; duplicate refs count once and missing eligible refs fail. Optional quality dimension stores style:{author}:{dimension}:centroid for corpus_rewrite. Derived :centroid and :rule: refs are excluded. Build before compose/rewrite: absent validation centroids surface as centroid_missing. Embedding model: kask.models.embedding_model; vector size: HKASK_EMBEDDING_DIM (default 1024), independent of quality dimension."
    )]
    pub async fn corpus_centroid(
        &self,
        Parameters(params): Parameters<CentroidRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "corpus_centroid", async {
            let db_passphrase = crate::helpers::resolve_corpus_passphrase()?;
            let embed_model = embedding_model()?;

            let dimension = params
                .dimension
                .as_deref()
                .map(normalize_dimension)
                .transpose()?;
            let entity_refs = params
                .refs_file
                .as_deref()
                .map(load_centroid_refs)
                .transpose()?;
            // Caller-input validation (dimension, refs) precedes the
            // resource check — a refs error must not read as a DB problem
            // (error-precedence pinned by
            // centroid_refs_file_containment_and_empty_selection).
            let db_path = crate::helpers::existing_db(&params.db_path)?;
            let scope = self.db_scopes.begin(&db_path).await;
            let result = crate::compose::ComposeService::style_centroid(
                crate::compose::CentroidComputeRequest {
                    db_path: PathBuf::from(db_path),
                    db_passphrase,
                    author: params.author.clone(),
                    dimension,
                    entity_refs,
                    model: embed_model,
                    dim: hkask_storage::embedding_dim(),
                    registry: scope.registry().clone(),
                },
            )
            .map_err(|error| {
                McpToolError::new(
                    error.kind,
                    format!("Centroid computation failed: {}", error.message),
                )
            })?;

            Ok(json!({
                "author": params.author,
                "centroid_entity_ref": result.centroid_entity_ref,
                "passage_count": result.passage_count,
                "stored": result.stored,
            }))
        })
        .await
    }

    #[tool(
        description = "Rewrite a passage or code snippet in an author's style, optimized for a specific quality dimension (gentle/schriver/hopper/lovelace/composite). Validates against style:{author}:{dimension}:centroid; an absent centroid surfaces as centroid_missing with null distance/pass, never a successful validation. When config_path is provided, uses its Jinja2 prompt and validation thresholds but selects the requested dimension centroid."
    )]
    pub async fn corpus_rewrite(
        &self,
        Parameters(params): Parameters<RewriteRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "corpus_rewrite", async {
            let db_passphrase = crate::helpers::resolve_corpus_passphrase()?;
            let db_path = crate::helpers::existing_db_read_only(&params.db_path)?;
            let dimension = normalize_dimension(&params.dimension)?;
            let prompt = rewrite_prompt(params.config_path.is_some(), &dimension, &params.content);

            let mut config =
                resolve_cognition_config(params.config_path.as_deref(), &params.author)?;
            let gen_model = generation_model()?;
            config.embedding.centroid_entity_ref =
                crate::compose::style_centroid_ref(&params.author, Some(&dimension));
            let centroid_entity_ref = config.embedding.centroid_entity_ref.clone();

            let request = crate::compose::ComposeRequest {
                prompt,
                db_path: PathBuf::from(db_path),
                db_passphrase,
                cognition: config,
                inference: self.inference_router.clone(),
                generation_model: gen_model,
                no_validate: false,
                read_only: true,
                // Read-only opens never consult the registry; a fresh empty
                // one keeps this request independent of any other operation.
                registry: hkask_storage::DatabaseRegistry::new(),
            };

            let result = crate::compose::ComposeService::compose(request)
                .await
                .map_err(|error| {
                    McpToolError::new(error.kind, format!("Rewrite failed: {}", error.message))
                })?;

            Ok(json!({
                "rewritten": result.generated_prose,
                "dimension": dimension,
                "centroid_entity_ref": centroid_entity_ref,
                "centroid_missing": result.centroid_missing,
                "author": params.author,
                "exemplar_count": result.exemplar_count,
                "method_signals_missing": result.method_signals_missing,
                "excluded_model_mismatch": result.excluded_model_mismatch,
                "condensed_cliques": result
                    .condensed_cliques
                    .iter()
                    .map(|clique| json!({
                        "representative": clique.representative,
                        "members": clique.member_entity_refs,
                        "salience": clique.salience,
                    }))
                    .collect::<Vec<_>>(),
                "centroid_distance": result.validation.as_ref().map(|v| v.distance),
                "style_passed": result.validation.map(|v| v.passed),
            }))
        })
        .await
    }
}

/// The rewrite prompt. A supplied cognition config's `jinja2_template` is the
/// prompt contract for config-supplied rewrites, so the doc-excellence
/// dimension guidance is prepended only when no config is supplied (the four
/// doc dimensions pass no config). Prepending it under a config fights the
/// template's own contract — config-supplied restyles returned restructured
/// prose (invented headings, tables, glossaries) until the guidance was
/// skipped (observed 2026-10-11).
fn rewrite_prompt(config_supplied: bool, dimension: &str, content: &str) -> String {
    if config_supplied {
        return content.to_string();
    }
    let dimension_guidance = dimension_guidance(dimension);
    format!("{dimension_guidance}\n\nText to rewrite:\n\n{content}")
}

/// Doc-excellence guidance per quality dimension, prepended to config-less
/// rewrites only.
fn dimension_guidance(dimension: &str) -> &'static str {
    match dimension {
        "gentle" => {
            "Rewrite this text to maximize agent-correctness. Docs ARE code — ensure every statement is actionable and unambiguous. Remove any stale references or outdated information."
        }
        "schriver" => {
            "Rewrite this text for maximum findability. Use scannable headings, descriptive hyperlinks, and front-load key concepts. A reader must find their answer within 30 seconds."
        }
        "hopper" => {
            "Rewrite this text for maximum accessibility. Make it comprehensible on first reading with zero prior context. Use plain language, active voice, and short sentences."
        }
        "lovelace" => {
            "Rewrite this text for maximum precision. Make every specification independently verifiable — a reader must be able to write a test from this text alone."
        }
        _ => {
            "Rewrite this text for all four dimensions of documentation excellence: agent-correctness (Gentle), findability (Schriver), accessibility (Hopper), and precision (Lovelace)."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// expect: A config-supplied rewrite prompt carries no dimension guidance.
    /// [P8] Motivating: the config template is the prompt contract; pre: content
    /// plus config; post: prompt equals the content verbatim.
    #[test]
    fn config_supplied_rewrite_prompt_carries_no_dimension_guidance() {
        let content = "Keep this prose exactly as structured.";
        assert_eq!(rewrite_prompt(true, "composite", content), content);
        let without_config = rewrite_prompt(false, "composite", content);
        assert!(
            without_config.starts_with(
                "Rewrite this text for all four dimensions of documentation excellence"
            )
        );
        assert!(without_config.contains(content));
    }
}
