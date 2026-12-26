use super::*;

#[tool_router(router = read_router, vis = "pub(crate)")]
impl CuratorServer {
    // ── Liveness ───────────────────────────────────────────────────────

    #[tool(
        description = "Child-store readiness: reports whether each of this Curator MCP child's two stores (curator memory, Regulation archive) is open and curator memory passes the confidence-filtered readability probe. status is ok when both are usable, degraded with the reason otherwise. This is distinct from curator_status.editor_store_degraded, which is the editor process's in-process memory-store health."
    )]
    pub async fn curator_ping(
        &self,
        Parameters(_req): Parameters<PingRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_ping", async {
            let stores = self.db.get();
            let memory_readable = stores
                .memory
                .as_ref()
                .is_some_and(|memory| memory.probe_readable());
            let healthy = stores.regulation_store.is_some() && memory_readable;
            let mut body = json!({
                "status": if healthy { "ok" } else { "degraded" },
                "scope": "child_store_readiness",
                "server": SERVER_NAME,
                "curator_webid": self.webid.to_string(),
                "stores": {
                    "regulation_store": stores.regulation_store.is_some(),
                    "memory": stores.memory.is_some(),
                    "memory_readable": memory_readable,
                }
            });
            if !healthy {
                body["reason"] = json!(if stores.memory.is_some() && !memory_readable {
                    "curator memory readability probe failed".to_string()
                } else {
                    self.db
                        .outage_reason()
                        .unwrap_or_else(|| "a store is not open".to_string())
                });
            }
            Ok(body)
        })
        .await
    }

    // ── Memory & Learning ──────────────────────────────────────────────

    /// Embed a recall query and resolve the nearest stored h_mems by cosine
    /// similarity. Returns the resolved `(h_mem, distance)` pairs (most
    /// similar first) plus the count of KNN hits that failed to resolve to
    /// any matching h_mem — the store errored, or its entity/passage is orphaned.
    /// Named passage vectors resolve only matching canonical passages; entity-level
    /// vectors retain the freshest-row behavior. Each entity contributes at most
    /// `MAX_FRAGMENTS_PER_ENTITY` fragments, with no duplicated h_mem IDs.
    /// `Err(reason)` when the query cannot be embedded (no IPC bridge, no
    /// embedding provider) or the store has no embedding index — callers fall
    /// back to exact-entity lookup and surface the reason. The query's model
    /// identities gate the KNN: rows stored under a different embedding
    /// model are excluded and counted in `excluded_model_mismatch` (the
    /// migration-window degradation callers surface).
    fn semantic_recall_fragments_for_vector(
        &self,
        query_vector: &[f32],
        limit: usize,
        query_model: &str,
        query_actual_model: Option<&str>,
    ) -> Result<SemanticRecall, SemanticRecallError> {
        let memories = read_memories_for_call(&self.db)
            .map_err(|source| SemanticRecallError::MemoryUnavailable { source })?;
        let knn_limit = limit.saturating_mul(MAX_FRAGMENTS_PER_ENTITY).max(limit);
        let mut candidates: Vec<(usize, hkask_storage::HMem, f64)> = Vec::new();
        let mut resolution_failures = 0usize;
        let mut excluded_model_mismatch = 0usize;
        // M5: the privacy filter's surfaced exclusion count (never a
        // silent drop).
        let mut excluded_private = 0usize;
        let mut seen_h_mem_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        for (store_index, memory) in memories.iter().enumerate() {
            let outcome = memory
                .search_similar(query_vector, knn_limit, query_model, query_actual_model)
                .map_err(|source| SemanticRecallError::Search { source })?;
            excluded_model_mismatch += outcome.excluded_model_mismatch;
            for result in outcome.results {
                let entity_ref = result.embedding.entity_ref.clone();
                match memory.query_deduped_untouched(&entity_ref) {
                    Ok(mut h_mems) => {
                        if let Some(passage) = result.embedding.passage_text.as_deref() {
                            h_mems.retain(|h_mem| {
                                hkask_memory::semantic_passage_for_h_mem(h_mem).as_deref()
                                    == Some(passage)
                            });
                        }
                        if h_mems.is_empty() {
                            // A missing entity or named passage is a resolution failure,
                            // not permission to substitute an unrelated sibling.
                            resolution_failures += 1;
                            tracing::warn!(
                                target: "hkask.mcp.curator",
                                entity_ref = %entity_ref,
                                "KNN hit resolved to zero matching h_mems — orphaned entity or passage (non-fatal)"
                            );
                            continue;
                        }
                        h_mems.sort_by_key(|h_mem| std::cmp::Reverse(h_mem.observed_at));
                        for h_mem in h_mems {
                            if !seen_h_mem_ids.insert(h_mem.id.to_string()) {
                                continue;
                            }
                            // M5 (falsifier (b)): a public call context never
                            // receives a private-marked row; the exclusion is
                            // counted, surfaced, and the row skipped — never
                            // silently dropped and never substituted.
                            if !call_admits(&h_mem) {
                                excluded_private += 1;
                                continue;
                            }
                            candidates.push((store_index, h_mem, result.distance));
                        }
                    }
                    Err(error) => {
                        resolution_failures += 1;
                        tracing::warn!(
                            target: "hkask.mcp.curator",
                            error = %error,
                            entity_ref = %entity_ref,
                            "failed to resolve KNN hit to its h_mem — skipping (non-fatal)"
                        );
                    }
                }
            }
        }
        // Order by relevance only — the one recall ordering policy both recall
        // surfaces share (`hkask_memory::rank_by_relevance`: MemGPT's archival
        // search, cosine similarity) — then apply the per-entity cap: a weaker
        // private hit must not consume the cap before a closer public hit is
        // considered.
        let ordered = candidates.len();
        let candidates =
            hkask_memory::rank_by_relevance(candidates, ordered, |(_, _, distance)| 1.0 - distance);
        let mut per_entity_counts: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        let mut fragments = Vec::new();
        for (store_index, h_mem, distance) in candidates {
            let count = per_entity_counts
                .entry(h_mem.entity.to_string())
                .or_insert(0);
            if *count >= MAX_FRAGMENTS_PER_ENTITY {
                continue;
            }
            *count += 1;
            fragments.push((store_index, h_mem, distance));
        }
        Ok(SemanticRecall {
            fragments,
            resolution_failures,
            excluded_model_mismatch,
            excluded_private,
        })
    }

    /// Run the shared recall path for `curator_semantic_search` and
    /// `curator_consult`: semantic recall, or the exact-entity fallback with
    /// its reason named. Each caller keeps its own response envelope; the
    /// branch and the degradation counts live here once.
    async fn recall_outcome(
        &self,
        query: &str,
        limit: usize,
        memories: &[Arc<hkask_memory::MemoryStore>],
    ) -> Result<RecallOutcome, McpToolError> {
        match self.semantic_recall_fragments(query, limit).await {
            Ok(recall) => {
                let fragments: Vec<serde_json::Value> = recall
                    .fragments
                    .iter()
                    .take(limit)
                    .map(|(store_index, h_mem, distance)| {
                        // Semantic use is use: refresh the decay clock for
                        // exactly the fragments this response returns.
                        if let Err(error) = memories[*store_index].touch_recall(&h_mem.id) {
                            tracing::warn!(
                                target: "hkask.mcp.curator",
                                error = %error,
                                h_mem_id = %h_mem.id,
                                "Failed to refresh recalled_at for semantic recall"
                            );
                        }
                        h_mem_with_distance(h_mem, distance)
                    })
                    .collect();
                let count = fragments.len();
                let note = degradation_note(
                    recall.resolution_failures,
                    recall.excluded_model_mismatch,
                    count,
                );
                Ok(RecallOutcome::Semantic(SemanticRecallProjection {
                    fragments,
                    count,
                    note,
                    excluded_private: recall.excluded_private,
                    excluded_model_mismatch: recall.excluded_model_mismatch,
                }))
            }
            // Degradation, not a silent fallback: the caller must be able to
            // tell "no similar memories" from "semantic recall unavailable"
            // (the unwrap_or(0) trap).
            Err(reason) => {
                let leg = exact_recall_leg(
                    memories,
                    |memory| memory.query_deduped_untouched(query),
                    limit,
                    Some(&reason.to_string()),
                )?;
                Ok(RecallOutcome::EntityExact(leg))
            }
        }
    }

    async fn semantic_recall_fragments(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<SemanticRecall, SemanticRecallError> {
        // zed-kask: D100's named follow-up (operator-approved 2026-11-06) —
        // the query embed routes by the CALL's provenance (the M5 `_meta`
        // mark): private call contexts embed through the private leg's
        // LOCAL model only; public contexts keep the configured model. The
        // private query vector lands in the local model's space, so the
        // KNN gate excludes cloud-model rows and surfaces
        // `excluded_model_mismatch` — never a widening to the cloud.
        let embedding_model = routed_model_for_provenance(
            hkask_mcp_server::current_call_provenance(),
            hkask_inference::model_constants::private_embedding_model(),
            curator_embedding_model(),
        )?;
        let batch = self
            .inference_port
            .embed_with_dimensions(
                &embedding_model,
                &[query.to_string()],
                Some(hkask_storage::embedding_dim() as u32),
            )
            .await
            .map_err(|source| SemanticRecallError::Embed { source })?;
        let query_vector = batch
            .vectors
            .into_iter()
            .next()
            .ok_or(SemanticRecallError::NoVector)?;
        // S-01 completion: the embedding call's measured usage flows to the
        // executing tool's envelope (the consult/search retrieval family).
        hkask_mcp_server::server::record_tool_usage(batch.usage.clone());
        self.semantic_recall_fragments_for_vector(
            &query_vector,
            limit,
            &batch.requested_model,
            batch.actual_model.as_deref(),
        )
    }

    #[tool(
        description = "Query the Curator's memory by semantic similarity to a free-text query (a question or topic). Embeds the query and returns the nearest stored memories by cosine similarity. Falls back to exact-entity-name lookup when embeddings are unavailable (noted in the output)."
    )]
    pub async fn curator_semantic_search(
        &self,
        Parameters(req): Parameters<SemanticSearchRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_semantic_search", async {
            require_text("query", &req.query)?;
            let limit = req.limit.unwrap_or(10).clamp(1, 50);
            let memories = read_memories_for_call(&self.db)?;

            match self.recall_outcome(&req.query, limit, &memories).await? {
                RecallOutcome::Semantic(recall) => {
                    let mut result = json!({
                        "count": recall.count,
                        "mode": "semantic",
                        "results": recall.fragments,
                    });
                    if recall.excluded_private > 0 {
                        result["excluded_private_rows"] = json!(recall.excluded_private);
                    }
                    if recall.excluded_model_mismatch > 0 {
                        result["model_mismatch_excluded"] = json!(recall.excluded_model_mismatch);
                    }
                    if let Some(note) = recall.note {
                        result["note"] = json!(note);
                    }
                    Ok(result)
                }
                RecallOutcome::EntityExact(leg) => {
                    let mut result = json!({
                        "count": leg["count"],
                        "mode": "entity_exact",
                        "note": leg["note"],
                        "results": leg["h_mems"],
                    });
                    if let Some(excluded) = leg.get("excluded_private_rows") {
                        result["excluded_private_rows"] = excluded.clone();
                    }
                    Ok(result)
                }
            }
        })
        .await
    }

    #[tool(
        description = "Search Curator memory and configured sealed corpus sources in one source-aware retrieval. Stores remain separate. Results preserve source and record provenance, corpus rows project passage_text only, and every source reports ready, unconfigured, incompatible, invalid, or unavailable status."
    )]
    pub async fn curator_federated_search(
        &self,
        Parameters(req): Parameters<FederatedSearchRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_federated_search", async {
            if req.query.trim().is_empty() {
                return Err(McpToolError::invalid_argument("query must not be empty"));
            }
            let limit = req.limit.unwrap_or(10).clamp(1, 50);
            // CU-29: the stage timings — the two live samples (12,076 ms and
            // 4,213 ms against 747/1,346 ms for the other embedding reads)
            // never localized, so every stage carries its own duration on the
            // response and on a tracing line; a slow call now names its own
            // dominant stage.
            let started = std::time::Instant::now();
            // zed-kask: D100's named follow-up (operator-approved
            // 2026-11-06) — the federated query embed routes by the call's
            // provenance too: private contexts embed through the private
            // leg's LOCAL model only (each sealed source's model gate then
            // surfaces its per-source exclusion); unset/empty is the
            // surfaced degrade, never a widening to the cloud.
            // An unset model setting is absent state with a named remedy,
            // the same class the write paths and the backfill sweep report.
            let embedding_model = routed_model_for_provenance(
                hkask_mcp_server::current_call_provenance(),
                hkask_inference::model_constants::private_embedding_model(),
                curator_embedding_model(),
            )
            .map_err(|reason| model_not_configured("federated search did not run", &reason))?;
            let embed_started = std::time::Instant::now();
            let batch = self
                .inference_port
                .embed_with_dimensions(
                    &embedding_model,
                    std::slice::from_ref(&req.query),
                    Some(hkask_storage::embedding_dim() as u32),
                )
                .await
                .map_err(|error| embed_error(&error, "Federated query embedding failed"))?;
            let embed_ms = embed_started.elapsed().as_millis() as u64;
            let query_vector = batch.vectors.into_iter().next().ok_or_else(|| {
                McpToolError::internal("Federated query embedding returned no vector")
            })?;
            // S-01 completion: the federated embedding call's measured
            // usage flows to the executing tool's envelope.
            hkask_mcp_server::server::record_tool_usage(batch.usage.clone());

            let knn_started = std::time::Instant::now();
            let curator_recall =
                self.semantic_recall_fragments_for_vector(
                    &query_vector,
                    limit,
                    &batch.requested_model,
                    batch.actual_model.as_deref(),
                );
            let curator_knn_ms = knn_started.elapsed().as_millis() as u64;
            let mut statuses = Vec::new();
            let mut batches = Vec::new();
            match curator_recall {
                Ok(recall) => {
                    let hits = recall
                        .fragments
                        .into_iter()
                        .enumerate()
                        .filter_map(|(index, (_store_index, h_mem, distance))| {
                            hkask_memory::semantic_passage_for_h_mem(&h_mem).map(|text| {
                                hkask_memory::FederatedHit {
                                    source_id: "curator".to_string(),
                                    source_kind: hkask_memory::FederatedSourceKind::Curator,
                                    record_id: h_mem.id.to_string(),
                                    entity_ref: h_mem.entity.to_string(),
                                    text,
                                    run_id: None,
                                    model: embedding_model.clone(),
                                    confidence: Some(h_mem.confidence.value()),
                                    distance,
                                    source_rank: index + 1,
                                    fused_rank: 0,
                                }
                            })
                        })
                        .collect::<Vec<_>>();
                    statuses.push(hkask_memory::FederatedSourceStatus {
                        source_id: "curator".to_string(),
                        source_kind: hkask_memory::FederatedSourceKind::Curator,
                        state: hkask_memory::FederatedSourceState::Ready,
                        // Hits that failed h_mem resolution — or rows the model
                        // gate excluded — must not vanish behind a clean Ready:
                        // the counts ride the reason so Ready + result_count 0
                        // cannot read as "the curator store is empty".
                        reason: degradation_note(
                            recall.resolution_failures,
                            recall.excluded_model_mismatch,
                            hits.len(),
                        ),
                        result_count: hits.len(),
                    });
                    if recall.excluded_private > 0 {
                        if let Some(last) = statuses.last_mut() {
                            let excluded = format!(
                                "{} private-marked row(s) excluded by the call context's provenance",
                                recall.excluded_private
                            );
                            last.reason = Some(match last.reason.take() {
                                Some(reason) => format!("{reason}; {excluded}"),
                                None => excluded,
                            });
                        }
                    }
                    batches.push(hkask_memory::RankedSourceBatch {
                        source_id: "curator".to_string(),
                        hits,
                    });
                }
                Err(error) => statuses.push(hkask_memory::FederatedSourceStatus {
                    source_id: "curator".to_string(),
                    source_kind: hkask_memory::FederatedSourceKind::Curator,
                    state: hkask_memory::FederatedSourceState::Unavailable,
                    reason: Some(error.to_string()),
                    result_count: 0,
                }),
            }

            let registry = self.db.federated_sources();
            let mut external_statuses = registry.statuses();
            let mut sources_ms = serde_json::Map::new();
            for source in registry.sources() {
                let source_started = std::time::Instant::now();
                let searched = source.search(&embedding_model, &req.query, &query_vector, limit);
                sources_ms.insert(
                    source.identity().source_id.clone(),
                    json!(source_started.elapsed().as_millis() as u64),
                );
                match searched {
                    Ok(batch) => {
                        if let Some(status) = external_statuses
                            .iter_mut()
                            .find(|status| status.source_id == batch.source_id)
                        {
                            status.result_count = batch.hits.len();
                            if batch.excluded_model_mismatch > 0 {
                                status.reason =
                                    Some(model_mismatch_note(batch.excluded_model_mismatch));
                            }
                        }
                        let hits = batch
                            .hits
                            .into_iter()
                            .map(|hit| hkask_memory::FederatedHit {
                                source_id: hit.source_id,
                                source_kind: hkask_memory::FederatedSourceKind::Corpus,
                                record_id: hit.embedding_id,
                                entity_ref: hit.entity_ref,
                                text: hit.text,
                                run_id: Some(hit.run_id),
                                model: hit.model,
                                confidence: None,
                                distance: hit.distance,
                                source_rank: hit.source_rank,
                                fused_rank: 0,
                            })
                            .collect();
                        batches.push(hkask_memory::RankedSourceBatch {
                            source_id: source.identity().source_id.clone(),
                            hits,
                        });
                    }
                    Err(error) => {
                        if let Some(status) = external_statuses
                            .iter_mut()
                            .find(|status| status.source_id == source.identity().source_id)
                        {
                            status.state = hkask_memory::classify_federated_error(&error);
                            status.reason = Some(error.to_string());
                            status.result_count = 0;
                        }
                    }
                }
            }
            if registry.changed_during_search() {
                batches.retain(|batch| batch.source_id == "curator");
                for status in &mut external_statuses {
                    status.state = hkask_memory::FederatedSourceState::Unavailable;
                    status.reason =
                        Some("source identity changed during retrieval; retry search".to_string());
                    status.result_count = 0;
                }
            }
            statuses.extend(external_statuses);
            let results = hkask_memory::interleave_ranked_batches(batches, limit);
            let total_ms = started.elapsed().as_millis() as u64;
            tracing::info!(
                target: "hkask.mcp.curator",
                embed_ms,
                curator_knn_ms,
                total_ms,
                "Federated search stages"
            );
            Ok(json!({
                "query": req.query,
                "count": results.len(),
                "timings_ms": {
                    "embed_ms": embed_ms,
                    "curator_knn_ms": curator_knn_ms,
                    "sources_ms": serde_json::Value::Object(sources_ms),
                    "total_ms": total_ms,
                },
                "results": results,
                "sources": statuses,
            }))
        })
        .await
    }

    #[tool(
        description = "Recall h_mems by exact entity or along an ontology axis (one of the two), newest first, at most `limit`; entity recall counts as a use and resets the returned rows' decay clocks. Give `entity`, or give `ontology_axis` (dc_type | dc_subject | pko_procedure | ontology_namespace) with `ontology_value` — e.g. every step of procedure X, or every h_mem tagged by a domain ontology namespace. `limit` defaults to 100 and is at most 500; `total` and `limit_reached` say what the bound cut. Axis recall does not reset decay clocks."
    )]
    pub async fn curator_memory_recall(
        &self,
        Parameters(req): Parameters<MemoryRecallRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_memory_recall", async {
            let limit = req
                .limit
                .unwrap_or(RECALL_DEFAULT_LIMIT)
                .clamp(1, RECALL_MAX_LIMIT);
            let entity = req.entity.as_deref().filter(|entity| !entity.is_empty());
            if req.ontology_axis.is_none() && req.ontology_value.is_some() {
                return Err(McpToolError::invalid_argument(
                    "ontology_value requires ontology_axis",
                ));
            }
            if req.ontology_axis.is_some() && entity.is_some() {
                return Err(McpToolError::invalid_argument(
                    "give entity or ontology_axis, not both — the two are separate recalls",
                ));
            }

            // Ontology-axis recall (P5.4): when an axis is named, recall along
            // the dual-axis anchoring instead of the entity. This is what makes
            // the ontology blob a query axis rather than inert metadata —
            // "every step of procedure X" and "every bibo:Article" are
            // questions the entity index cannot answer.
            if let Some(axis) = req.ontology_axis.as_deref() {
                let Some(value) = req.ontology_value.as_deref() else {
                    return Err(McpToolError::invalid_argument(
                        "ontology_axis requires ontology_value",
                    ));
                };
                let memories = read_memories_for_call(&self.db)?;
                let mut raw_h_mems = Vec::new();
                let mut seen_ids = std::collections::HashSet::new();
                for memory in &memories {
                    let rows = match axis {
                        "dc_type" => memory.query_by_dc_type(value),
                        "dc_subject" => memory.query_by_dc_subject(value),
                        "pko_procedure" => memory.query_by_pko_procedure(value),
                        "ontology_namespace" => memory.query_by_ontology_namespace(value),
                        other => {
                            return Err(McpToolError::invalid_argument(format!(
                                "unknown ontology_axis '{other}' — expected one of: {}",
                                ONTOLOGY_AXES.join(", ")
                            )));
                        }
                    }
                    .map_err(|e| map_memory_store_error(e, "Ontology recall failed"))?;
                    for row in rows {
                        if seen_ids.insert(row.id) {
                            raw_h_mems.push(row);
                        }
                    }
                }
                raw_h_mems.sort_by_key(|row| std::cmp::Reverse(row.observed_at));
                // M5: the same partition as the recall legs — public call
                // contexts never receive private-marked rows.
                let (h_mems, excluded_private) = admitted(raw_h_mems);
                let total = h_mems.len();
                let serialized: Vec<serde_json::Value> = h_mems
                    .iter()
                    .take(limit)
                    .map(|t| {
                        let mut fragment = h_mem_fragment(t);
                        fragment["ontology"] = json!(t.ontology);
                        fragment
                    })
                    .collect();
                let mut result = json!({
                    "ontology_axis": axis,
                    "ontology_value": value,
                    "count": serialized.len(),
                    "total": total,
                    "limit_reached": total > limit,
                    "h_mems": serialized,
                });
                if excluded_private > 0 {
                    result["excluded_private_rows"] = json!(excluded_private);
                }
                return Ok(result);
            }

            let Some(entity) = entity else {
                return Err(McpToolError::invalid_argument(
                    "give an entity, or ontology_axis with ontology_value",
                ));
            };
            let memories = read_memories_for_call(&self.db)?;
            // CU-22: one list. The perspective-scoped half returned rows
            // whose perspective is the curator's WebID, and no production
            // writer sets a perspective — an always-empty half of every
            // response.
            let leg = exact_recall_leg(
                &memories,
                |memory| memory.query_deduped_untouched(entity),
                limit,
                None,
            )?;
            let mut result = json!({ "entity": entity });
            if let (Some(target), Some(fields)) = (result.as_object_mut(), leg.as_object()) {
                for (key, value) in fields {
                    target.insert(key.clone(), value.clone());
                }
            }
            Ok(result)
        })
        .await
    }

    /// List the stored skill-use issue reports — the read half of the
    /// `skill_use_issue:<skill>` incident log written by
    /// `curator_report_skill_use_issue`. Newest first, bounded by `limit`
    /// (default 50, max 200). Filters: `skill` (exact manifest ID),
    /// `since` (RFC 3339, or a bare `YYYY-MM-DD` read as 00:00:00 UTC),
    /// `failure_origin` (the closed ownership vocabulary). Read-only: does
    /// not touch decay clocks, and rows the call's provenance does not
    /// admit are excluded with the count surfaced as `excluded_private_rows`.
    #[tool(
        description = "List skill-use issue reports (the skill_use_issue incident log), newest first. Filters: skill (exact manifest ID), since (RFC 3339 or YYYY-MM-DD), failure_origin (closed vocabulary), status (open|resolved|all, default all); limit defaults to 50, max 200. Returns each report with its h_mem_id, entity, confidence, provenance, resolution (when recorded) and the stored error text. Read-only; private rows excluded from public calls with the exclusion count surfaced."
    )]
    pub async fn curator_list_skill_use_issues(
        &self,
        Parameters(req): Parameters<ListSkillUseIssuesRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_list_skill_use_issues", async {
            let limit = req.limit.unwrap_or(50).clamp(1, 200) as usize;
            validate_skill_manifest_id(req.skill.as_deref())?;
            let since = req.since.as_deref().map(parse_since).transpose()?;
            let mut rows = load_skill_use_issue_rows(&self.db, req.skill.as_deref())?;
            if let Some(since) = since {
                rows.retain(|row| row.observed_at >= since);
            }
            if let Some(origin) = req.failure_origin {
                let want = origin.as_str();
                rows.retain(|row| {
                    row.value.get("failure_origin").and_then(|v| v.as_str()) == Some(want)
                });
            }
            match req.status.unwrap_or(IssueListStatus::All) {
                IssueListStatus::Open => rows.retain(|row| row.value.get("resolution").is_none()),
                IssueListStatus::Resolved => {
                    rows.retain(|row| row.value.get("resolution").is_some())
                }
                IssueListStatus::All => {}
            }
            rows.sort_by(|a, b| {
                b.observed_at
                    .cmp(&a.observed_at)
                    .then_with(|| b.id.to_string().cmp(&a.id.to_string()))
            });
            let (admitted_rows, excluded_private) = admitted(rows);
            let total = admitted_rows.len();
            let shown: Vec<serde_json::Value> = admitted_rows
                .into_iter()
                .take(limit)
                .map(|row| {
                    let mut fragment = h_mem_fragment(&row);
                    fragment["observed_at"] = json!(row.observed_at.to_rfc3339());
                    fragment
                })
                .collect();
            let mut result = json!({
                "issues": shown,
                "returned": shown.len(),
                "total": total,
                "limit_reached": total > shown.len(),
            });
            if let Some(skill) = req.skill {
                result["skill"] = json!(skill);
            }
            if let Some(origin) = req.failure_origin {
                result["failure_origin"] = json!(origin.as_str());
            }
            if let Some(since) = req.since {
                result["since"] = json!(since);
            }
            if let Some(status) = req.status {
                let label = match status {
                    IssueListStatus::Open => "open",
                    IssueListStatus::Resolved => "resolved",
                    IssueListStatus::All => "all",
                };
                result["status"] = json!(label);
            }
            if excluded_private > 0 {
                result["excluded_private_rows"] = json!(excluded_private);
            }
            Ok(result)
        })
        .await
    }

    // ── Consultation (Slice 8 — curator-as-callable-tool) ────────────────

    /// Consult the curator's memory with a question. A delegated agent calls
    /// this to get the curator's perspective on a topic, grounded in the
    /// curator's sovereign memory.
    ///
    /// This is a memory-grounded consultation, not a full curator agent
    /// turn — it returns the raw memory fragments matching the query by
    /// semantic similarity (the query is embedded through the zed IPC
    /// bridge, the same inference routing every other kask MCP server
    /// uses). The calling agent synthesizes the response from the
    /// fragments. When embeddings are unavailable, the consult degrades to
    /// exact-entity lookup with the reason surfaced in the output.
    ///
    /// A full inference-grounded response (where the curator agent itself
    /// synthesizes) requires the in-process `CuratorAgentServer`, which
    /// lives in the zed process, not in this MCP server. That path is a
    /// future enhancement (requires a new IPC method + recursion cap).
    #[tool(
        description = "Consult the curator's memory with a question — returns matching memory fragments by semantic similarity for the caller to synthesize, not a full curator agent turn. When embeddings are unavailable the consult degrades to exact-entity lookup with the reason surfaced in the output."
    )]
    pub async fn curator_consult(
        &self,
        Parameters(req): Parameters<CuratorConsultRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_consult", async {
            require_text("query", &req.query)?;
            let limit = req.limit.unwrap_or(5).clamp(1, 20);
            let memories = read_memories_for_call(&self.db)?;
            let mut result = json!({
                "query": req.query,
                "note": "Memory-grounded consultation — raw fragments, not a synthesized response. The calling agent synthesizes."
            });

            // The semantic leg is shared with `curator_semantic_search` through
            // `recall_outcome`; only the envelope below is consult's own.
            match self.recall_outcome(&req.query, limit, &memories).await? {
                RecallOutcome::Semantic(recall) => {
                    // CU-22: one list — every KNN-resolved h_mem. The
                    // perspective-scoped half filtered to h_mems the
                    // curator wrote, and no production writer sets a
                    // perspective, so it was always empty.
                    let mut fragments_json = json!({
                        "count": recall.count,
                        "h_mems": recall.fragments,
                    });

                    // Hits that failed h_mem resolution, rows the model gate
                    // excluded and rows the call's provenance excluded must
                    // not vanish: name the counts so partial (or empty)
                    // recall reads as degraded or filtered, not as missing
                    // memories. One arm serves the empty case too, so an
                    // empty result carries the same counts.
                    if let Some(note) = recall.note {
                        fragments_json["note"] = json!(note);
                    }
                    result["fragments"] = fragments_json;
                    if recall.excluded_private > 0 {
                        result["excluded_private_rows"] = json!(recall.excluded_private);
                    }
                    if recall.excluded_model_mismatch > 0 {
                        result["model_mismatch_excluded"] =
                            json!(recall.excluded_model_mismatch);
                    }
                }
                // Degradation, not a silent fallback — the shared path
                // already named why semantic recall is unavailable; the
                // exact-entity leg's note travels with its results.
                RecallOutcome::EntityExact(leg) => {
                    result["fragments"] = leg;
                }
            }

            Ok(result)
        })
        .await
    }

    // ── Algedonic History ──────────────────────────────────────────────

    #[tool(
        description = "Read the algedonic signals — deviation-carrying records — recorded in a lookback window (default 24 hours), newest first, at most 500; idle heartbeats are excluded and counted. excluded_heartbeats names how many zero-deviation heartbeat records the filter removed; limit_reached is true when the window may hold more."
    )]
    pub async fn curator_algedonic_log(
        &self,
        Parameters(req): Parameters<AlgedonicLogRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_algedonic_log", async {
            let hours = req.hours.unwrap_or(24);
            let since = lookback_start("hours", chrono::Duration::try_hours(i64::from(hours)))?;
            let store = self.db.regulation_store()?;
            // CU-24: an algedonic event is a signal that a subsystem
            // breached a threshold — the idle loop's heartbeat records
            // (zero deviations) are excluded before the limit is applied,
            // and the exclusion is counted, never a silent drop.
            let (raw_events, excluded_heartbeats) = store
                .query_recent_algedonic_signals(since, ALGEDONIC_LOG_LIMIT)
                .map_err(|e| map_infra_error(&e, "Algedonic query failed"))?;
            let mut excluded_private = 0usize;
            let mut events = Vec::with_capacity(raw_events.len());
            for event in raw_events {
                if record_admitted(&event) {
                    events.push(event);
                } else {
                    excluded_private += 1;
                }
            }
            let s: Vec<serde_json::Value> = events
                .iter()
                .map(|e| {
                    json!({
                        "timestamp": e.timestamp.to_rfc3339(),
                        "span": e.span.path,
                        "phase": e.phase.as_str(),
                        "observation": e.observation,
                    })
                })
                .collect();
            let mut out = json!({
                "window_hours": hours,
                "ordering": "newest_first",
                "count": s.len(),
                "excluded_heartbeats": excluded_heartbeats,
                "limit_reached": (s.len() + excluded_private) as u64 == ALGEDONIC_LOG_LIMIT,
                "events": s,
            });
            if excluded_private > 0 {
                out["excluded_private_records"] = json!(excluded_private);
            }
            Ok(out)
        })
        .await
    }

    // ── Regulation Query (for platform governance transparency) ────────────────

    #[tool(
        description = "Query Regulation records across namespaces within a time window, oldest first. An optional namespace prefix matches that path or dot-delimited descendants before the result limit is applied. At least one of `namespace` or `window_seconds` must be provided — a request with neither is rejected as invalid_argument (the truncated-argument signature), not defaulted to all records. limit_reached is true when the window may hold more than `limit`; response_truncated is true when the max_bytes budget stopped the events array, so a large `limit` cannot flood the caller."
    )]
    pub async fn reg_query(
        &self,
        Parameters(req): Parameters<RegQueryRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "reg_query", async {
            // A query with neither a namespace nor a window is the truncated-argument
            // signature: the tool-call JSON was cut before dispatch, so every `Option`
            // field landed as `None`. Reject it loudly rather than silently defaulting
            // to "all namespaces / last hour" and returning wrong-filtered data as a
            // success (`.rules`: a silent fallback is a broken feedback loop). A
            // deliberate `namespace: None` with a `window_seconds` still means the
            // documented all-namespaces query.
            if req.namespace.is_none() && req.window_seconds.is_none() {
                return Err(McpToolError::invalid_argument(
                    "reg_query requires a namespace or window_seconds; both absent means the \
                     arguments did not arrive (truncated tool-call JSON), not an all-records query",
                ));
            }
            let window_secs = req.window_seconds.unwrap_or(3600);
            let limit = req.limit.unwrap_or(100) as u64;
            if limit == 0 {
                return Err(McpToolError::invalid_argument("limit must be positive"));
            }
            let max_bytes = req.max_bytes.unwrap_or(64 * 1024);
            if max_bytes == 0 {
                return Err(McpToolError::invalid_argument("max_bytes must be positive"));
            }
            let since = lookback_start(
                "window_seconds",
                i64::try_from(window_secs)
                    .ok()
                    .and_then(chrono::Duration::try_seconds),
            )?;
            let store = self.db.regulation_store()?;
            // Page until the admitted limit is filled or the window is
            // exhausted. A fixed over-fetch (the former `limit + 4096`)
            // silently truncated admitted records when more than 4096
            // private rows sorted ahead of them: the page ended with
            // `limit_reached=false` and the public records were never read.
            let private_store = if hkask_mcp_server::current_call_provenance()
                == hkask_types::InferenceProvenance::PrivateInference
            {
                self.db
                    .private_get()
                    .and_then(|stores| stores.regulation_store)
                    .filter(|private_reg| !Arc::ptr_eq(private_reg, &store))
            } else {
                None
            };
            let mut page = limit.max(256).min(i64::MAX as u64);
            let (admitted_records, excluded_private, mut limit_reached) = loop {
                let public_records = store
                    .query_records(since, req.namespace.as_deref(), page)
                    .map_err(|e| map_infra_error(&e, "Regulation query failed"))?;
                let public_len = public_records.len() as u64;
                let mut records = public_records;
                let mut private_len = 0u64;
                if let Some(private_reg) = &private_store {
                    let private_records = private_reg
                        .query_records(since, req.namespace.as_deref(), page)
                        .map_err(|e| map_infra_error(&e, "Regulation query failed"))?;
                    private_len = private_records.len() as u64;
                    records.extend(private_records);
                    records.sort_by_key(|record| record.timestamp);
                }
                let mut excluded_private = 0usize;
                let mut admitted_records = Vec::new();
                let mut limit_reached = false;
                for record in records {
                    if !record_admitted(&record) {
                        excluded_private += 1;
                        continue;
                    }
                    if (admitted_records.len() as u64) < limit {
                        admitted_records.push(record);
                    } else {
                        limit_reached = true;
                    }
                }
                let source_exhausted = public_len < page && private_len < page;
                if limit_reached || source_exhausted {
                    break (admitted_records, excluded_private, limit_reached);
                }
                let next_page = page.saturating_mul(2).min(i64::MAX as u64);
                if next_page == page {
                    // The page cannot grow. If the admitted limit is full,
                    // the window may hold more records than we can page.
                    limit_reached = (admitted_records.len() as u64) == limit;
                    break (admitted_records, excluded_private, limit_reached);
                }
                page = next_page;
            };
            // Bound the response by serialized bytes, not only by event count:
            // one observation can carry an arbitrary payload, so a large
            // `limit` alone can flood the caller's context.
            let mut events: Vec<serde_json::Value> = Vec::new();
            let mut events_bytes = 2usize; // the enclosing `[]`
            let mut response_truncated = false;
            for event in admitted_records {
                let value = json!({
                    "timestamp": event.timestamp.to_rfc3339(),
                    "namespace": event.span.namespace.as_str(),
                    "path": event.span.path,
                    "phase": event.phase.as_str(),
                    "observation": event.observation,
                });
                let event_bytes = value.to_string().len() + usize::from(!events.is_empty());
                if events_bytes + event_bytes > max_bytes {
                    response_truncated = true;
                    break;
                }
                events_bytes += event_bytes;
                events.push(value);
            }
            if response_truncated {
                limit_reached = true;
            }

            let namespace_info = req.namespace.as_deref().unwrap_or("all");
            // Telemetry breadcrumb, not a persisted event (emit is tracing::info!).
            // Use the Curation span (not Tool) so this read-only observability
            // query is not mislabeled as a curator tool invocation in the
            // Regulation log — `reg.curation` / `reg_query_observed` reads as
            // “the curator observed a Regulation query”, not “the curator tool
            // was invoked”.
            RegulationSpan::Curation.emit("reg_query_observed");

            let mut out = json!({
                "namespace": namespace_info,
                "window_seconds": window_secs,
                "ordering": "oldest_first",
                "count": events.len(),
                "limit_reached": limit_reached,
                "response_truncated": response_truncated,
                "max_bytes": max_bytes,
                "events_bytes": events_bytes,
                "events": events
            });
            if excluded_private > 0 {
                out["excluded_private_records"] = json!(excluded_private);
            }
            Ok(out)
        })
        .await
    }
}
