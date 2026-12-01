//! Consolidation service — cluster + LLM-synthesize + re-embed chunks.
//!
//! Extracted from `CorpusServer::corpus_consolidate_chunks` in `tools/corpus.rs`.
//! 5-phase pipeline: cluster → concurrent LLM consolidation → build TaggedChunks
//! with ontology merging → re-embed → write.

use std::sync::Arc;

use hkask_mcp_server::server::McpToolError;
use hkask_types::InferencePort;
use hkask_types::corpus::{ChunkOntology, ExpertiseLevel, TaggedChunk};
use hkask_types::template::LLMParameters;
use serde_json::json;

use crate::batch::{ADAPTIVE_CONCURRENCY_FLOOR, AdaptiveLimiter};
use crate::render_docproc_template;

const CONSOLIDATED_PREFIX: &str = "corpus:researcher:consolidated:";

/// Input for [`ConsolidationService::consolidate`].
pub(crate) struct ChunkConsolidationRequest {
    pub tagged_jsonl: String,
    pub output: String,
    pub db_path: String,
    pub passphrase: String,
    pub prefix: String,
    pub threshold: f64,
    pub concurrency: usize,
    pub max_chunks_per_cluster: usize,
    pub dry_run: bool,
}

/// Cluster + LLM-synthesize + re-embed chunks.
///
/// Holds the shared inference router. Each call to [`consolidate`] runs the
/// full 5-phase consolidation pipeline.
pub struct ConsolidationService {
    inference_router: Arc<dyn InferencePort>,
    index: Arc<crate::index::PassageIndex>,
    writer: hkask_types::WebID,
    #[cfg(test)]
    pub(crate) after_snapshot: Option<Arc<(tokio::sync::Notify, tokio::sync::Notify)>>,
}

impl ConsolidationService {
    pub(crate) fn new(
        inference_router: Arc<dyn InferencePort>,
        index: Arc<crate::index::PassageIndex>,
        writer: hkask_types::WebID,
    ) -> Self {
        Self {
            inference_router,
            index,
            writer,
            #[cfg(test)]
            after_snapshot: None,
        }
    }

    /// Consolidate semantically related chunks via LLM synthesis.
    ///
    /// Clusters chunks within each source file by cosine similarity > threshold,
    /// then uses the inference router to synthesize each multi-chunk cluster into
    /// a single comprehensive passage. Re-embeds consolidated text and stores the
    /// new embedding. Writes consolidated tagged chunks JSONL with provenance.
    #[must_use = "result must be used"]
    pub async fn consolidate(
        &self,
        request: ChunkConsolidationRequest,
    ) -> Result<serde_json::Value, McpToolError> {
        let ChunkConsolidationRequest {
            tagged_jsonl,
            output,
            db_path,
            passphrase,
            prefix,
            threshold,
            concurrency,
            max_chunks_per_cluster,
            dry_run,
        } = request;

        // Register both namespaces before reading the source embedding snapshot.
        // A purge/clear during snapshot loading or clustering must cancel this run,
        // not allow a fresh permit to publish content from the older snapshot.
        let write = self.index.begin_durable(
            &db_path,
            &passphrase,
            crate::index::PublicationScope::Prefixes(vec![
                prefix.clone(),
                CONSOLIDATED_PREFIX.to_string(),
            ]),
            self.writer,
        )?;
        let input =
            crate::services::cluster::load_clusters(&tagged_jsonl, &db_path, &passphrase, &prefix)?;
        if input.dropped_malformed > 0 {
            tracing::warn!(
                dropped = input.dropped_malformed,
                "tagged_jsonl contained malformed lines; consolidating the parseable subset"
            );
        }
        #[cfg(test)]
        if let Some(pause) = &self.after_snapshot {
            pause.0.notify_one();
            pause.1.notified().await;
        }
        let threshold = threshold as f32;
        let all_clusters = input.cluster_by_source(threshold, max_chunks_per_cluster);
        let chunks = input.chunks;
        write.ensure_active()?;

        let total_members: usize = all_clusters.iter().map(|c| c.len()).sum();
        let absorbed = total_members - all_clusters.len();
        let singletons = all_clusters.iter().filter(|c| c.len() == 1).count();
        let multi = all_clusters.len() - singletons;

        let stats = json!({
            "original": chunks.len(),
            "clusters": all_clusters.len(),
            "singletons": singletons,
            "multi_chunk": multi,
            "absorbed": absorbed,
            "dropped_malformed_lines": input.dropped_malformed,
            "reduction_pct": (absorbed as f64 / chunks.len().max(1) as f64) * 100.0,
        });

        if dry_run {
            return Ok(stats);
        }

        // Phase 2: LLM consolidation of multi-chunk clusters
        let multi_indices: Vec<usize> = all_clusters
            .iter()
            .enumerate()
            .filter(|(_, c)| c.len() > 1)
            .map(|(i, _)| i)
            .collect();

        let results: Arc<std::sync::Mutex<Vec<Option<String>>>> = Arc::new(std::sync::Mutex::new(
            (0..all_clusters.len()).map(|_| None).collect(),
        ));

        let limiter = AdaptiveLimiter::new(concurrency, ADAPTIVE_CONCURRENCY_FLOOR);
        let router = Arc::clone(&self.inference_router);
        // Synthesis runs on the configured default generation model
        // (kask.models.default_model, injected as HKASK_DEFAULT_MODEL). The
        // former first choice, HKASK_QA_MODEL, was a variable the host never
        // injected (mcp-tool-review CO2-15). Unset here means the port's own
        // task model; the result names which was requested.
        let model_override = std::env::var("HKASK_DEFAULT_MODEL")
            .ok()
            .filter(|model| !model.trim().is_empty());
        let synthesis_model = model_override.clone();

        let mut handles = Vec::with_capacity(multi_indices.len());
        for &ci in &multi_indices {
            let router = Arc::clone(&router);
            let limiter = limiter.clone();
            let results = Arc::clone(&results);
            let model_override = model_override.clone();
            let cluster = &all_clusters[ci];

            let texts: Vec<String> = cluster
                .iter()
                .map(|&idx| chunks[idx].text.clone())
                .collect();
            let source = chunks[cluster[0]].source.clone();
            let concepts: Vec<String> = cluster
                .iter()
                .flat_map(|&idx| chunks[idx].concepts.iter().cloned())
                .collect::<std::collections::HashSet<String>>()
                .into_iter()
                .collect();

            // Render the synthesis prompt from the registry template
            // (registry/templates/docproc/consolidate-chunks.j2) BEFORE the
            // spawn: the template is required, and a missing template refuses
            // the run before the first model call — no inline prompt fallback
            // (the OCR template policy, CO2-31).
            let mut passages = String::new();
            for (i, text) in texts.iter().enumerate() {
                passages.push_str(&format!("[Passage {}]\n{}\n\n", i + 1, text));
            }
            let mut vars = std::collections::HashMap::new();
            vars.insert("passage_count", texts.len().to_string());
            vars.insert("source", source);
            vars.insert("concepts", concepts.join(", "));
            vars.insert("passages", passages.clone());
            let combined = render_docproc_template("consolidate-chunks", &vars);
            if combined.is_empty() {
                return Err(McpToolError::failed_precondition(
                    "Required consolidation template consolidate-chunks is missing or invalid; check HKASK_TEMPLATE_ROOT and host template deployment, then restart the corpus server — synthesis refuses rather than falling back to an inline prompt (CO2-31)",
                ));
            }

            let handle = tokio::spawn(async move {
                let slot = limiter.acquire().await;

                let params = LLMParameters {
                    temperature: 0.3,
                    top_p: 0.95,
                    frequency_penalty: 0.0,
                    presence_penalty: 0.0,
                    top_k: 0,
                    min_p: 0.0,
                    typical_p: 0.0,
                    thinking_allowed: false,
                    ..Default::default()
                };

                let response = router
                    .generate_with_model(&combined, &params, model_override.as_deref(), None)
                    .await;
                // The ONE outcome classifier: CircuitOpen pauses the limiter,
                // any other failure halves it.
                slot.report_inference_outcome(&response);
                if let Ok(ref result) = response {
                    crate::helpers::record_usage(result);
                }
                match response {
                    Ok(response) => {
                        let text = response.text.trim().to_string();
                        let mut results = results.lock().unwrap_or_else(|e| e.into_inner());
                        results[ci] = Some(text);
                    }
                    Err(error) => {
                        tracing::warn!(
                            target: "hkask.mcp.docproc.consolidation",
                            cluster = ci,
                            %error,
                            "synthesis call failed — the cluster keeps its highest-salience member's text"
                        );
                        let mut results = results.lock().unwrap_or_else(|e| e.into_inner());
                        results[ci] = Some("__FALLBACK__".to_string());
                    }
                }
            });
            handles.push(handle);
        }

        for handle in handles {
            if let Err(join_err) = handle.await {
                tracing::warn!(
                    target: "hkask.mcp.docproc.consolidation",
                    error = %join_err,
                    "consolidation batch task join failed"
                );
            }
        }

        // Phase 3: Build consolidated TaggedChunks (collect data, then drop guard)
        let consolidated_texts: Vec<Option<String>> =
            results.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // A multi-chunk cluster whose synthesis did not return text (a refused
        // or failed call, or a joined-out task) keeps its first member's text:
        // counted, never presented as a synthesis.
        let synthesis_failures = multi_indices
            .iter()
            .filter(|&&ci| {
                consolidated_texts[ci]
                    .as_deref()
                    .is_none_or(|text| text == "__FALLBACK__")
            })
            .count();
        let mut consolidated: Vec<TaggedChunk> = Vec::with_capacity(all_clusters.len());
        let mut reembed_texts: Vec<(String, String, String, Option<String>)> = Vec::new();

        for (ci, cluster) in all_clusters.iter().enumerate() {
            if cluster.len() == 1 {
                consolidated.push(chunks[cluster[0]].clone());
            } else {
                let llm_text = consolidated_texts[ci].as_deref().unwrap_or("__FALLBACK__");
                let source = &chunks[cluster[0]].source;
                let entity_ref = format!("{CONSOLIDATED_PREFIX}{source}:{ci}");

                let text = if llm_text == "__FALLBACK__" {
                    chunks[cluster[0]].text.clone()
                } else {
                    llm_text.to_string()
                };

                let concepts: Vec<String> = cluster
                    .iter()
                    .flat_map(|&idx| chunks[idx].concepts.iter().cloned())
                    .collect::<std::collections::HashSet<String>>()
                    .into_iter()
                    .collect();

                let salience = cluster
                    .iter()
                    .map(|&idx| chunks[idx].salience)
                    .fold(0.0f32, f32::max);
                let consolidated_from: Vec<String> = cluster
                    .iter()
                    .map(|&idx| chunks[idx].entity_ref.clone())
                    .collect();

                // Dublin Core + PKO metadata for the consolidated chunk
                let mut ontology = ChunkOntology {
                    dc_type: hkask_bridge_ontology::dc_bibo::DOCUMENT.to_string(),
                    dc_subject: concepts,
                    dc_source: source.clone(),
                    pko_extracted_from: consolidated_from.clone(),
                    method_signals: None,
                };

                // Merge ontology tags from all cluster members
                let dimensions: Vec<String> = cluster
                    .iter()
                    .flat_map(|&idx| chunks[idx].dimensions.iter().cloned())
                    .collect::<std::collections::HashSet<String>>()
                    .into_iter()
                    .collect();
                let dc_type = chunks[cluster[0]].dc_type.clone();
                let dc_subject: Vec<String> = cluster
                    .iter()
                    .flat_map(|&idx| chunks[idx].dc_subject.iter().cloned())
                    .collect::<std::collections::HashSet<String>>()
                    .into_iter()
                    .collect();
                // Preserve member candidates, but derive inherited anchors
                // again through the same shared resolver. The synthesized text
                // remains Unverified and must be reclassified before QA.
                let canonical_terms = hkask_bridge_ontology::term_resolution::canonicalize_terms(
                    cluster
                        .iter()
                        .flat_map(|&idx| chunks[idx].candidate_terms.iter()),
                );
                let candidate_terms = canonical_terms.candidate_terms;
                let ontology_tags = canonical_terms.ontology_tags;
                let concepts = canonical_terms.concepts;
                // Take highest expertise level (researcher > analyst > practitioner).
                // Uses ExpertiseLevel::rank() and from_rank() so the enum
                // invariant is preserved — no string matching needed.
                let expertise_level = cluster
                    .iter()
                    .map(|&idx| chunks[idx].expertise_level.rank())
                    .max()
                    .map(ExpertiseLevel::from_rank)
                    .unwrap_or_default();

                // Merged origin provenance (task c1d65229): a synthesis of
                // multiple members carries Brave if ANY member is Brave-derived
                // (license-conservative — the merged text includes Brave
                // content), else the members' uniform origin, else unrecorded.
                let origin_provider = if cluster.iter().any(|&idx| {
                    chunks[idx]
                        .origin_provider
                        .as_deref()
                        .is_some_and(hkask_types::corpus::is_brave_origin)
                }) {
                    Some(hkask_types::corpus::BRAVE_ORIGIN.to_string())
                } else {
                    let first = cluster
                        .first()
                        .and_then(|&idx| chunks[idx].origin_provider.clone());
                    let uniform = cluster
                        .iter()
                        .all(|&idx| chunks[idx].origin_provider == first);
                    if uniform { first } else { None }
                };

                // Build ontology annotation prefix for consistent re-embedding.
                // Consolidated chunks must use the same [ns: concepts] prefix as
                // original chunks to maintain a consistent embedding space.
                let annotation: String = if ontology_tags.is_empty() {
                    "[unclassified] ".to_string()
                } else {
                    let parts: Vec<String> = ontology_tags
                        .iter()
                        .map(|(ns, concepts)| format!("{ns}: {}", concepts.join(", ")))
                        .collect();
                    format!("[{}] ", parts.join(" | "))
                };
                reembed_texts.push((
                    entity_ref.clone(),
                    text.clone(),
                    format!("{}{}", annotation, text),
                    origin_provider.clone(),
                ));

                let word_count = text.split_whitespace().count();
                // Synthesis changes the text; source-passage metrics are stale.
                ontology.method_signals =
                    Some(hkask_memory::salience::compute_method_signals(&text));
                consolidated.push(TaggedChunk {
                    // Merged source tags do not classify the newly synthesized text.
                    classification: hkask_types::corpus::ClassificationOutcome::Unverified,
                    entity_ref,
                    source: source.clone(),
                    text,
                    word_count,
                    dimensions,
                    dc_type,
                    dc_subject,
                    candidate_terms,
                    ontology_tags,
                    concepts,
                    expertise_level,
                    salience,
                    origin_provider,
                    consolidated_from,
                    ontology: Some(ontology),
                });
            }
        }

        // Phase 4: Re-embed consolidated chunks
        let mut embedded_count = 0usize;
        let mut embed_failures = 0usize;
        if !reembed_texts.is_empty() {
            // Same effective setting as corpus_embed/query (PM 2026-09-04).
            match crate::default_embedding_model() {
                Some(emb_model) => {
                    for batch in reembed_texts.chunks(50) {
                        let texts: Vec<String> =
                            batch.iter().map(|(_, _, text, _)| text.clone()).collect();
                        match self
                            .inference_router
                            .embed_with_dimensions(
                                &emb_model,
                                &texts,
                                Some(crate::embedding_dim() as u32),
                            )
                            .await
                        {
                            Ok(result) => {
                                let vectors = result.vectors;
                                if let Err(error) =
                                    crate::index::validate_vectors(&vectors, batch.len())
                                {
                                    tracing::warn!(%error, "Invalid consolidated embedding response");
                                    embed_failures += batch.len();
                                    continue;
                                }
                                let batch_items: Vec<crate::index::DurableBatchItem<'_>> = batch
                                    .iter()
                                    .zip(vectors.iter())
                                    .map(|((entity_ref, text, _, origin), vector)| {
                                        crate::index::DurableBatchItem {
                                            entity_ref: hkask_storage::EntityRef::from(entity_ref),
                                            text,
                                            embedding: vector,
                                            model: &emb_model,
                                            origin_provider: origin.as_deref(),
                                        }
                                    })
                                    .collect();
                                self.index
                                    .publish_durable_batch(&write, &batch_items, true)?;
                                embedded_count += batch_items.len();
                            }
                            Err(e) => {
                                tracing::warn!(
                                    model = %emb_model,
                                    batch_len = batch.len(),
                                    error = %e,
                                    "Embedding call failed for consolidated chunk batch — \
                                     these chunks will not be findable by semantic search"
                                );
                                embed_failures += batch.len();
                            }
                        }
                    }
                }
                None => {
                    embed_failures += reembed_texts.len();
                    tracing::warn!(
                        reason = "no embedding model configured — set \
                                  kask.models.embedding_model (injected as \
                                  HKASK_EMBEDDING_MODEL); kask never falls \
                                  back to a hidden code constant",
                        chunks = reembed_texts.len(),
                        "re-embed phase skipped — consolidated chunks are \
                         not similarity-reachable until an embedding model \
                         is set"
                    );
                }
            }
        }

        // Even an unsuccessful re-embed must surface concurrent invalidation.
        write.ensure_active()?;

        // Phase 5: Write output
        let mut out = String::new();
        for chunk in &consolidated {
            out.push_str(
                &serde_json::to_string(chunk)
                    .map_err(|e| McpToolError::internal(format!("Serialize: {e}")))?,
            );
            out.push('\n');
        }
        crate::helpers::write_contained(&output, &out)?;

        let result = json!({
            "original": chunks.len(),
            "consolidated": consolidated.len(),
            "multi_chunk_clusters": multi,
            "absorbed": absorbed,
            "synthesis_model": synthesis_model,
            "synthesis_failures": synthesis_failures,
            "reembedded": embedded_count,
            "embed_failures": embed_failures,
            "reduction_pct": (1.0 - consolidated.len() as f64 / chunks.len().max(1) as f64) * 100.0,
        });

        Ok(result)
    }
}
