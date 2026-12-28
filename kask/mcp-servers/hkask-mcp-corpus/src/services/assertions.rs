//! Assertion extraction service — concurrent h_mem extraction from corpus chunks.
//!
//! Extracted from `CorpusServer::extract_passages_batch` in `tools/semantic.rs`.
//! Opens the DB once, shares it across concurrent tasks, and stores assertions as
//! h_mems with ontology-aware confidence capping.

use std::sync::Arc;

use hkask_mcp_server::server::McpToolError;
use hkask_memory::text_chunking::SourceSpan;
use hkask_types::HMemOntology;
use hkask_types::InferencePort;
use hkask_types::Visibility;
use serde_json::json;

use crate::batch::{AdaptiveLimiter, MAX_RETRIES, retry_with_backoff};
use crate::helpers::read_jsonl;
use crate::tools::semantic::{
    EvidenceStatus, abstract_namespace_tag_key, assertion_confidence, assertion_evidence,
    read_ontology_namespaces, read_ontology_tags,
};
use crate::{extract_json_from_response, owner_webid, render_docproc_template};

/// Input for [`AssertionsService::extract`].
pub(crate) struct AssertionsRequest {
    pub chunks_jsonl: String,
    pub tagged_jsonl: Option<String>,
    pub max_assertions: usize,
    pub db_path: String,
    pub passphrase: String,
    pub owner: String,
    pub concurrency: usize,
    /// The process composition root's shared pool registry.
    pub registry: hkask_storage::DatabaseRegistry,
}

/// Concurrent h_mem extraction from corpus chunks.
///
/// Holds the shared inference router. Each call to [`extract`] opens the
/// memory DB, loads ontology context, and processes chunks concurrently with
/// 3-attempt retry and confidence capping.
pub(crate) struct AssertionsService {
    inference_router: Arc<dyn InferencePort>,
}

/// DOLCE-Lite-Plus has no pinned licensed source in the bridge. A model may
/// still emit a retired URI despite the prompt change; do not persist it as
/// though it were an ontology predicate.
fn retired_dlp_predicate(predicate: &str) -> bool {
    predicate
        .split_once(':')
        .is_some_and(|(prefix, _)| prefix.eq_ignore_ascii_case("dlp"))
}

impl AssertionsService {
    pub fn new(inference_router: Arc<dyn InferencePort>) -> Self {
        Self { inference_router }
    }

    /// Batch extract h_mems from chunks JSONL with concurrent LLM calls.
    ///
    /// Opens the DB once and shares it across all concurrent tasks via `Arc<MemoryStore>`.
    /// Each chunk gets a 3-attempt retry with backoff. Assertions are stored as h_mems
    /// with `entity = chunk.entity_ref`.
    ///
    /// When `tagged_jsonl` is provided, ontology tags from the tagging step are
    /// read and injected into the extraction prompt per-chunk, so the LLM uses
    /// the appropriate predicates (GOLEM for narrative, schema.org for expository).
    #[must_use = "result must be used"]
    pub async fn extract(
        &self,
        request: AssertionsRequest,
    ) -> Result<serde_json::Value, McpToolError> {
        let AssertionsRequest {
            chunks_jsonl: chunks_path,
            tagged_jsonl,
            max_assertions,
            db_path,
            passphrase,
            owner,
            concurrency,
            registry,
        } = request;

        let chunks_values = read_jsonl::<serde_json::Value>(&chunks_path, "chunks_jsonl")?;

        // Parse chunks: each line has entity_ref, text, and optional normalized-source provenance.
        let mut chunks: Vec<(String, String, Option<SourceSpan>)> = Vec::new();
        let mut skipped_invalid_rows = 0usize;
        for (i, v) in chunks_values.iter().enumerate() {
            let entity_ref = v
                .get("entity_ref")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let chunk_text = v
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if entity_ref.is_empty() || chunk_text.is_empty() {
                tracing::warn!(
                    target: "hkask.mcp.docproc.assertions",
                    line = i + 1,
                    "Skipping chunk with empty entity_ref or text"
                );
                skipped_invalid_rows += 1;
                continue;
            }
            let source_span = match v.get("source_span") {
                None | Some(serde_json::Value::Null) => None,
                Some(value) => Some(serde_json::from_value::<SourceSpan>(value.clone()).map_err(
                    |error| {
                        McpToolError::invalid_argument(format!(
                            "chunks_jsonl line {} has invalid source_span: {error}",
                            i + 1
                        ))
                    },
                )?),
            };
            chunks.push((entity_ref, chunk_text, source_span));
        }

        let total_chunks = chunks.len();
        if total_chunks == 0 {
            return Err(McpToolError::invalid_argument(
                "chunks_jsonl contains no valid chunks",
            ));
        }

        // Read ontology tags from tagged_jsonl (if provided) to inject into
        // extraction prompts. Maps entity_ref -> formatted ontology context.
        let ontology_map: std::collections::HashMap<String, String> =
            if let Some(tagged_path) = tagged_jsonl.as_deref() {
                read_ontology_tags(tagged_path)?
            } else {
                std::collections::HashMap::new()
            };
        let ontology_map = Arc::new(ontology_map);

        // Read ontology namespace sets per chunk (M4 fix). Used to cross-check
        // that a assertion's predicate namespace was actually tagged for the
        // chunk before bypassing the text-containment hallucination guard.
        // Without this, any `golem:`/`SEPIO:`/`pko:` predicate bypasses
        // the guard regardless of whether the chunk was tagged with that
        // ontology — allowing the LLM to emit abstract-namespace predicates
        // for chunks where that ontology was never detected.
        let namespace_map: std::collections::HashMap<String, std::collections::HashSet<String>> =
            if let Some(tagged_path) = tagged_jsonl.as_deref() {
                read_ontology_namespaces(tagged_path)?
            } else {
                std::collections::HashMap::new()
            };
        let namespace_map = Arc::new(namespace_map);

        // Fail-visible: no configured classifier model is a typed error
        // naming the setting — never a hidden constant. Resolved before the
        // open, which creates the database: a refused run leaves no file.
        let classifier = hkask_inference::model_constants::classifier_model()
            .ok_or_else(crate::helpers::no_classifier_model)?;
        // Open DB once through the shared pool, share across concurrent tasks.
        let store = Arc::new(crate::helpers::open_memory_store(
            &registry,
            &db_path,
            &passphrase,
        )?);
        let webid = owner_webid(&owner);
        // Namespace is fixed to "doc" for corpus chunk extraction (no longer a request field).
        let ns = "doc".to_string();

        let limiter = AdaptiveLimiter::shared(concurrency);
        let router = Arc::clone(&self.inference_router);
        let succeeded = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let failed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h_mems_stored = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let evidence_counts: Arc<[std::sync::atomic::AtomicUsize; 4]> =
            Arc::new(std::array::from_fn(|_| {
                std::sync::atomic::AtomicUsize::new(0)
            }));

        let mut handles = Vec::with_capacity(total_chunks);
        for (entity_ref, chunk_text, source_span) in chunks {
            let router = Arc::clone(&router);
            let limiter = limiter.clone();
            let store = Arc::clone(&store);
            let classifier = classifier.clone();
            let ns = ns.clone();
            let succeeded = Arc::clone(&succeeded);
            let failed = Arc::clone(&failed);
            let h_mems_stored = Arc::clone(&h_mems_stored);
            let evidence_counts = Arc::clone(&evidence_counts);
            let ontology_map = Arc::clone(&ontology_map);
            let namespace_map = Arc::clone(&namespace_map);

            // The extract-hmems template is required: render BEFORE the
            // spawn; a missing template refuses the run before the first
            // model call — no inline prompt fallback (the OCR template
            // policy, CO2-31).
            let ontology_context = ontology_map.get(&entity_ref).cloned().unwrap_or_default();
            // Namespace set for this chunk (M4 cross-check). Empty if no
            // tagged_jsonl was provided or the chunk has no ontology tags.
            let chunk_namespaces = namespace_map.get(&entity_ref).cloned().unwrap_or_default();
            let mut vars: std::collections::HashMap<&str, String> =
                std::collections::HashMap::new();
            vars.insert("limit", max_assertions.to_string());
            vars.insert("namespace", ns);
            vars.insert("text", crate::guard_content(&chunk_text));
            vars.insert("ontology_context", ontology_context);
            let prompt = render_docproc_template("extract-hmems", &vars).map_err(|err| {
                McpToolError::failed_precondition(format!(
                    "Required extraction template extract-hmems is missing or invalid ({err}); check HKASK_TEMPLATE_ROOT and host template deployment — extraction refuses rather than falling back to an inline prompt (CO2-31)"
                ))
            })?;
            let prompt = format!("{}{}", crate::CONTENT_GUARD_INSTRUCTION, prompt);

            let handle = tokio::spawn(async move {
                let slot = limiter.acquire().await;

                let params = crate::helpers::structured_generation_parameters();

                let outcome = retry_with_backoff(
                    MAX_RETRIES,
                    "hkask.mcp.docproc.assertions",
                    &entity_ref,
                    || router.generate_with_model(&prompt, &params, Some(&classifier), None),
                )
                .await;
                // The ONE outcome classifier: CircuitOpen pauses the limiter,
                // any other failure halves it.
                slot.report_inference_outcome(&outcome);
                if let Ok(ref retry) = outcome {
                    crate::helpers::record_usage(&retry.value);
                }
                let response = match outcome {
                    Ok(outcome) => outcome.value,
                    Err(_) => {
                        failed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        return;
                    }
                };

                // Output guard + JSON extraction
                let content = &response.text;
                let cleaned = extract_json_from_response(content);
                let h_mems: serde_json::Value = match serde_json::from_str(&cleaned) {
                    Ok(v) => v,
                    Err(_) => {
                        tracing::warn!(
                            target: "hkask.mcp.docproc.assertions",
                            entity = %entity_ref,
                            "LLM response was not valid JSON"
                        );
                        failed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        return;
                    }
                };

                // Store assertions as h_mems — preserve subject in value for knowledge graph
                let mut stored = 0usize;
                let mut store_failures = 0usize;
                // Validate before the baseline loop without reindenting its body.
                let assertions = h_mems.get("h_mems").and_then(|v| v.as_array());
                if assertions.is_none() {
                    tracing::warn!(
                        target: "hkask.mcp.docproc.assertions",
                        entity = %entity_ref,
                        "LLM response h_mems was not an array"
                    );
                    failed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
                if assertions.is_some_and(|rows| rows.len() > max_assertions) {
                    tracing::warn!(
                        target: "hkask.mcp.docproc.assertions",
                        entity = %entity_ref,
                        actual = assertions.map_or(0, |rows| rows.len()),
                        max_assertions,
                        "LLM response exceeded max_assertions; no assertions stored"
                    );
                    failed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
                if let Some(arr) = assertions {
                    for assertion in arr {
                        if !assertion.is_object() {
                            tracing::warn!(
                                target: "hkask.mcp.docproc.assertions",
                                entity = %entity_ref,
                                "skipping non-object assertion row from LLM output"
                            );
                            continue;
                        }
                        let subject = assertion
                            .get("subject")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        let predicate = assertion
                            .get("predicate")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown");
                        if retired_dlp_predicate(predicate) {
                            tracing::warn!(
                                target: "hkask.mcp.docproc.assertions",
                                entity = %entity_ref,
                                predicate = %predicate,
                                "retired unverified DOLCE-Lite-Plus predicate rejected"
                            );
                            continue;
                        }
                        let object = assertion.get("object").cloned().unwrap_or(json!(null));
                        let raw_confidence = assertion
                            .get("confidence")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(0.8);
                        let pred_ns = predicate.split(':').next().unwrap_or("").to_lowercase();

                        let confidence = assertion_confidence(
                            subject,
                            predicate,
                            &object,
                            raw_confidence,
                            &chunk_text,
                            &chunk_namespaces,
                        );
                        if confidence < raw_confidence {
                            let tag_key = abstract_namespace_tag_key(&pred_ns);
                            let untagged_abstract_ns =
                                matches!(tag_key, Some(key) if !chunk_namespaces.contains(key));
                            let reason = if untagged_abstract_ns {
                                format!(
                                    "abstract namespace '{}' (tag family '{}') not in chunk ontology tags {:?} — confidence capped at 0.5",
                                    pred_ns,
                                    tag_key.unwrap_or(pred_ns.as_str()),
                                    chunk_namespaces
                                )
                            } else {
                                "Triple subject/object not found in chunk text — confidence capped at 0.5".to_string()
                            };
                            tracing::warn!(
                                target: "hkask.mcp.docproc.assertions",
                                entity = %entity_ref,
                                subject = %subject,
                                predicate = %predicate,
                                "{reason}"
                            );
                        }

                        let evidence =
                            assertion_evidence(subject, &object, &chunk_text, source_span);
                        let evidence_status = evidence.status;

                        // Keep assertions as chunk-anchored relational metadata.
                        // They must not replace the original source passage in retrieval.
                        let value = json!({
                            "subject": subject,
                            "object": object,
                            "evidence": evidence,
                        });
                        // Accepted predicates remain descriptive candidates
                        // resolved by the shared authority. Retired unverified
                        // DLP predicates are rejected above, not relabeled.
                        //
                        // State-axis type: SEPIO's published `assertion`
                        // class — a statement that a proposition is true.
                        // (The former `dcterms:Assertion` was fabricated;
                        // Dublin Core publishes no such term.)
                        let ontology = HMemOntology::state(
                            hkask_bridge_ontology::sepio::ASSERTION,
                            vec![subject.to_string()],
                            entity_ref.clone(),
                        )
                        .with_candidate_term(predicate);

                        let h_mem = hkask_storage::HMem::new(&entity_ref, predicate, value, webid)
                            .with_visibility(Visibility::Public)
                            .with_confidence(confidence)
                            .with_ontology(ontology);
                        match store.store(h_mem) {
                            Ok(()) => {
                                stored += 1;
                                evidence_counts[evidence_status.index()]
                                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            }
                            Err(e) => {
                                store_failures += 1;
                                tracing::warn!(
                                    target: "hkask.mcp.docproc.assertions",
                                    entity = %entity_ref,
                                    error = %e,
                                    "Failed to store triple h_mem"
                                );
                            }
                        }
                    }
                }

                h_mems_stored.fetch_add(stored, std::sync::atomic::Ordering::Relaxed);
                if stored == 0 && store_failures > 0 {
                    failed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                } else {
                    succeeded.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            });
            handles.push(handle);
        }

        for handle in handles {
            if let Err(join_err) = handle.await {
                tracing::warn!(
                    target: "hkask.mcp.docproc.assertions",
                    error = %join_err,
                    "assertion extraction batch task join failed"
                );
            }
        }

        let succeeded = succeeded.load(std::sync::atomic::Ordering::Relaxed);
        let failed = failed.load(std::sync::atomic::Ordering::Relaxed);
        let h_mems_stored = h_mems_stored.load(std::sync::atomic::Ordering::Relaxed);

        if h_mems_stored == 0 && failed > 0 {
            return Err(McpToolError::internal(format!(
                "assertion extraction stored no h_mems: {failed} of {total_chunks} chunk(s) failed"
            )));
        }

        let result = json!({
            "total_chunks": total_chunks,
            "skipped_invalid_rows": skipped_invalid_rows,
            "succeeded": succeeded,
            "failed": failed,
            "h_mems_stored": h_mems_stored,
            "evidence_counts": {
                "verified": evidence_counts[EvidenceStatus::Verified.index()].load(std::sync::atomic::Ordering::Relaxed),
                "unsupported": evidence_counts[EvidenceStatus::Unsupported.index()].load(std::sync::atomic::Ordering::Relaxed),
                "ambiguous": evidence_counts[EvidenceStatus::Ambiguous.index()].load(std::sync::atomic::Ordering::Relaxed),
                "unknown": evidence_counts[EvidenceStatus::Unknown.index()].load(std::sync::atomic::Ordering::Relaxed),
            },
            "record_role": "chunk_anchored_assertions",
            "embeddings_generated": 0,
            "retrieval_note": "Assertions are relational metadata under the source chunk; this operation does not index synthesized assertions as source passages.",
        });
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::retired_dlp_predicate;

    #[test]
    fn retired_dlp_predicates_do_not_enter_assertion_storage() {
        for local in [
            "participant-in",
            "participant",
            "generic-location",
            "setting",
            "has-state",
        ] {
            let term = format!("dlp:{local}");
            assert!(retired_dlp_predicate(&term), "{term}");
        }
        assert!(retired_dlp_predicate(&format!("DLP:{}", "has-state")));
        for term in [
            hkask_bridge_ontology::golem::HAS_CHARACTER,
            hkask_bridge_ontology::golem::REFERS_TO,
            hkask_bridge_ontology::golem::REALISED_IN,
        ] {
            assert!(!retired_dlp_predicate(term), "{term}");
        }
    }
}
