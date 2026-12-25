use super::*;

fn update_observed_confidence(
    memory: &hkask_memory::MemoryStore,
    observation: &hkask_storage::HMem,
    confidence: hkask_types::Confidence,
    same_route: bool,
) -> Result<(), McpToolError> {
    if !same_route {
        return Err(McpToolError::failed_precondition(
            "Cannot update observation confidence across inference routes. Use its original route or record a separate interpretation.",
        ));
    }
    if !memory
        .set_observed_confidence(&observation.id, observation.confidence, confidence)
        .map_err(|error| map_memory_store_error(error, "Failed to update observation confidence"))?
    {
        return Err(McpToolError::failed_precondition(
            "The observation changed or was removed; read it again before updating confidence.",
        ));
    }
    Ok(())
}

#[tool_router(router = write_router, vis = "pub(crate)")]
impl CuratorServer {
    // ── Skill-use issue reporting (Co-evolution Phase 2) ────────────────

    /// Report a skill-use issue — submitted by a skill's `on_failure` config
    /// when an MCP tool call fails or produces unexpected output. The report
    /// is stored as an h_mem in the curator's memory store with
    /// entity `skill_use_issue:<skill_name>` so it is queryable via
    /// `curator_memory_recall` and `curator_semantic_search` — stored at the
    /// 0.5 neutral confidence (the same default as every new h_mem: an
    /// unverified observation must not outrank verified facts) and
    /// with the report text embedded under the entity so semantic search
    /// finds it by meaning.
    ///
    /// This is the skill-reported input channel of the co-evolution loop:
    /// skills report MCP tool issues → the Curator analyzes patterns →
    /// CuratorDirectives evolve the MCP tool (add validation, improve error
    /// messages, add fallbacks). Complements the existing runtime telemetry
    /// (reg.* spans, algedonic events).
    #[tool(
        description = "Report a skill-use issue when an MCP tool call fails or produces unexpected output. Stored as an h_mem for Curator pattern analysis; the response carries its h_mem_id, which memory_insert accepts as evidence. The report includes skill/tool/step evidence, a granular failure_type, and a required controlled failure_origin ownership class."
    )]
    pub async fn curator_report_skill_use_issue(
        &self,
        Parameters(req): Parameters<ReportSkillUseIssueRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_report_skill_use_issue", async {
            require_text("skill_name", &req.skill_name)?;
            require_text("tool_name", &req.tool_name)?;
            require_text("error", &req.error)?;
            let call_provenance = hkask_mcp_server::current_call_provenance();
            let memory = self.db.write_memory_for_provenance(call_provenance)?;

            let entity = format!("skill_use_issue:{}", req.skill_name);
            let now = chrono::Utc::now();
            let recall_text = format!(
                "skill-use issue: {} / {} (step {}, origin {}): {}",
                req.skill_name,
                req.tool_name,
                req.step_ordinal,
                req.failure_origin.as_str(),
                req.error
            );

            let report_value = json!({
                "skill_name": req.skill_name,
                "tool_name": req.tool_name,
                "step_ordinal": req.step_ordinal,
                "error": req.error,
                "tool_input": req.tool_input,
                "failure_type": req.failure_type,
                "failure_origin": req.failure_origin.as_str(),
                "reported_at": now.to_rfc3339(),
                "recall_text": recall_text,
            });

            let h_mem = hkask_storage::HMem::new(
                &entity,
                &format!("tool_failure:{}", req.tool_name),
                report_value,
                self.webid,
            )
            // Write invariant 7: tagged as written — the report is a tool-observed
            // assertion about one skill's step (state axis).
            .with_ontology(hkask_types::HMemOntology::state(
                hkask_bridge_ontology::sepio::ASSERTION,
                Vec::new(),
                format!("curator-mcp:skill-use-issue:{}", req.skill_name),
            ))
            // The 0.5 floor — NOT the `HMem::new` 1.0 default. Issue reports
            // are unverified observations.
            .with_confidence(hkask_types::Confidence::new(0.5))
            // CU-19 (a): the report carries the CALL's inference provenance —
            // a report filed from a private thread lands private-marked,
            // embeds through the private leg's LOCAL model, and never
            // recalls into a public context. A public call is unchanged.
            // Never caller-supplied: the mark is the dispatch context's,
            // read host-side (the D100/M5 discipline).
            .with_inference_provenance(call_provenance);
            let write = memory.prepare_semantic_write(h_mem)
                .map_err(|e| map_memory_store_error(e, "Failed to prepare skill-use issue report"))?;
            let written_id = publish_semantic_write(self.inference_port.as_ref(), write).await?;

            RegulationSpan::Curation.emit("skill_use_issue_reported");

            Ok(json!({
                "reported": true,
                "h_mem_id": written_id.to_string(),
                "entity": entity,
                "skill_name": req.skill_name,
                "tool_name": req.tool_name,
                "step_ordinal": req.step_ordinal,
                "failure_type": req.failure_type,
                "failure_origin": req.failure_origin.as_str(),
                "semantic_recall": "embedded",
                "guidance": "The issue has been recorded in the curator's memory store. Use curator_list_skill_use_issues to list accumulated reports (filter by skill, failure_origin, since); curator_memory_recall with entity 'skill_use_issue:<skill_name>' or curator_semantic_search also work."
            }))
        })
        .await
    }

    // ── Curator memory edit tools (Priority 5) ───────────────────────────
    //
    // These tools give the curator agent write access to its own memory,
    // with evidence-grounding and confidence-floor constraints. User
    // threads cannot write to memory directly — only the curator (the one
    // agent with a feedback loop).
    //
    // Grounding: Dunning's Cassandra quandary (`138299529:16-17`) — poor
    // performers can't evaluate which memories are worth writing. MemGPT
    // (Packer et al., 2023) — OS-style memory management with permission
    // boundaries.

    /// Insert a new memory into the curator's store.
    ///
    /// The memory starts at confidence 0.5 (the floor — NOT the model's
    /// self-assessed confidence). Nothing changes it afterwards except a
    /// `memory_update` call.
    ///
    /// The value's text is embedded under the entity (the entity_ref
    /// invariant) so `curator_semantic_search` finds the memory by meaning,
    /// not just by exact entity name. An embedding failure fails the insert:
    /// no row lands without its vector.
    ///
    /// Evidence-grounding: the `evidence_h_mem_id` field must cite a
    /// specific h_mem ID that supports this memory. The tool
    /// rejects inserts without a citation.
    #[tool(
        description = "Insert a memory citing an existing h_mem as evidence: the citation is stored with the value at confidence 0.5; a differing value is refused; returns its h_mem_id. Whatever the caller believes, the stored confidence changes afterwards only through memory_update or memory_resolve_contradiction."
    )]
    pub async fn memory_insert(
        &self,
        Parameters(req): Parameters<MemoryInsertRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "memory_insert", async {
            require_text("entity", &req.entity)?;
            require_text("attribute", &req.attribute)?;
            let (_evidence_memory, _evidence_id, evidence) = fetch_existing_h_mem_routed(
                &self.db,
                "evidence_h_mem_id",
                &req.evidence_h_mem_id,
                format!(
                    "Evidence h_mem '{}' not found — memory_insert requires an existing citation",
                    req.evidence_h_mem_id
                ),
                "Failed to verify evidence h_mem",
            )?;
            // S044-F01: monotonic provenance join — a memory inserted from a
            // PrivateInference call context is ALWAYS PrivateInference (and
            // routes to `curator-private.db` when split stores are configured),
            // even when citing a PublicProvider evidence row.
            let effective_provenance = join_provenance(
                hkask_mcp_server::current_call_provenance(),
                evidence.inference_provenance,
            );
            let memory = self.db.write_memory_for_provenance(effective_provenance)?;

            // The write-path contradiction check (R5, fermi's "unverified is
            // a work item" discipline inverted: a *conflicting* value is not
            // a work item, it is a finding): a colliding insert surfaces the
            // contradiction — never silently coexisting. Existing rows for
            // the same (entity, attribute) holding a different payload value
            // are surfaced by id and routed to the resolution paths; a
            // same-value insert (re-assertion) is not a contradiction.
            // `memory_update` (revision by id) and the machine ingestion
            // paths are unaffected — the gate is the deliberate
            // model-facing knowledge write only.
            // The untouched read: a contradiction check is not a recall, so
            // it must not reset the decay clocks of the rows it compares.
            // S044-F02: isolate contradiction comparison strictly to the same
            // provenance lane so public inserts never collide against, leak IDs
            // of, or act as a value-equality oracle over PrivateInference rows.
            let existing = memory
                .query_deduped_untouched(&req.entity)
                .map_err(|e| map_memory_store_error(e, "Failed to read existing memories for the contradiction check"))?;
            // CU-21: the citation travels with the payload — the `evidence`
            // array (the distillation path's convention) is stored with the
            // value, so an inserted h_mem is traceable to the evidence it
            // was accepted on. It is a derived key: comparable_payload
            // strips it, so the contradiction check still compares facts —
            // a same-value re-assertion on a different citation is a
            // re-affirmation (each row keeps its own citation), not a
            // contradiction. The key is the tool's — a caller who supplies
            // their own `evidence` field is refused rather than silently
            // overwritten.
            // Build the tagged ontology before moving `req.value`; the helper
            // validates caller-supplied content tags and fails the insert closed.
            let ontology = memory_insert_ontology(&req)?;
            let mut incoming = serde_json::Value::from(req.value);
            if let Some(obj) = incoming.as_object() {
                if obj.contains_key("evidence") {
                    return Err(McpToolError::invalid_argument(
                        "the 'evidence' key is reserved — memory_insert stores the cited h_mem id itself",
                    ));
                }
            }
            if !incoming.is_object() {
                incoming = json!({ "value": incoming });
            }
            if let Some(obj) = incoming.as_object_mut() {
                obj.insert(
                    "evidence".to_string(),
                    json!([req.evidence_h_mem_id.clone()]),
                );
            }
            let incoming_span = hkask_memory::ValiditySpan::from_json_payload(&incoming);
            if incoming_span.is_empty() {
                return Err(McpToolError::invalid_argument(
                    "valid_from must be strictly earlier than valid_to (half-open [valid_from, valid_to) interval)",
                ));
            }
            let new_payload = comparable_payload(&incoming);
            let new_hash = hkask_memory::canonical_json_hash(&new_payload);
            const INCOMING_SENTINEL: &str = "__incoming__";
            let same_key_rows: Vec<(String, [u8; 32], hkask_memory::ValiditySpan)> = existing
                .iter()
                .filter(|h| {
                    h.inference_provenance == effective_provenance
                        && h.attribute == req.attribute
                })
                .map(|h| {
                    let payload = comparable_payload(&h.value);
                    (
                        h.id.to_string(),
                        hkask_memory::canonical_json_hash(&payload),
                        hkask_memory::ValiditySpan::from_json_payload(&h.value),
                    )
                })
                .collect();
            let mut timed_facts: Vec<hkask_memory::TimedFact<'_>> =
                Vec::with_capacity(same_key_rows.len() + 1);
            for (id, hash, span) in &same_key_rows {
                timed_facts.push(hkask_memory::TimedFact {
                    id: id.as_str(),
                    entity: &req.entity,
                    attribute: &req.attribute,
                    value_hash: *hash,
                    span: *span,
                });
            }
            timed_facts.push(hkask_memory::TimedFact {
                id: INCOMING_SENTINEL,
                entity: &req.entity,
                attribute: &req.attribute,
                value_hash: new_hash,
                span: incoming_span,
            });
            let clash_groups = hkask_memory::detect_temporal_clashes(&timed_facts);
            let ids: Vec<String> = clash_groups
                .into_iter()
                .filter(|g| g.fact_ids.iter().any(|id| id == INCOMING_SENTINEL))
                .flat_map(|g| g.fact_ids)
                .filter(|id| id != INCOMING_SENTINEL)
                .collect();
            if !ids.is_empty() {
                return Err(McpToolError::failed_precondition(format!(
                    "contradiction: {} existing h_mem(s) for '{}/{}' hold a different value ({ids:?}). \
                     Resolve via memory_resolve_contradiction (forget or update_confidence on the \
                     wrong one) or memory_update (revise by id); a differing value for the same \
                     key may not coexist silently",
                    ids.len(),
                    req.entity,
                    req.attribute
                )));
            }

            // Evidence and notes are tool concerns; passage derivation and
            // atomic row/vector publication belong to the shared store.
            // The value is an object already (the evidence array needed
            // its home), so a note is never dropped — it has a field to
            // live in.
            let mut value = incoming;
            if let Some(note) = &req.note {
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("_note".to_string(), serde_json::Value::String(note.clone()));
                }
            }

            let h_mem = hkask_storage::HMem::new(
                &req.entity,
                &req.attribute,
                value,
                self.webid,
            )
            // Write invariant 7: tagged as written — an evidence-cited
            // assertion (state axis) whose source is the cited h_mem.
            .with_ontology(ontology)
            .with_confidence(hkask_types::Confidence::neutral())
            // The extraction ceiling, enforced here: the model's insert is
            // `model_inference` — permanently, no matter how often it is
            // recalled or re-asserted. The request schema offers no tier
            // field to claim; only the machine paths that hold a verbatim
            // tool outcome stamp `tool_observed`.
            .with_provenance(hkask_storage::Provenance::ModelInference)
            // FR-4 (D-2) + S044-F01: monotonic join of the dispatch call
            // context's provenance and the cited evidence row's provenance.
            // Pinned by `memory_insert_inherits_the_evidence_inference_provenance`
            // and `private_call_insert_and_update_on_public_rows_join_provenance_to_private`.
            .with_inference_provenance(effective_provenance);
            let provenance = h_mem.provenance.as_str();
            let write = memory.prepare_semantic_write(h_mem)
                .map_err(|e| map_memory_store_error(e, "Failed to prepare curator memory"))?;
            // The pre-check above reads outside the write transaction; the
            // guarded publication re-runs the temporal clash check inside
            // it, so a concurrent insert that committed in between cannot
            // leave two overlapping differing values for the same key.
            let written_id =
                publish_semantic_write_with_temporal_guard(self.inference_port.as_ref(), write)
                    .await?;

            RegulationSpan::Curation.emit("memory_inserted");

            Ok(json!({
                "inserted": true,
                "h_mem_id": written_id.to_string(),
                "entity": req.entity,
                "attribute": req.attribute,
                "confidence": 0.5,
                "provenance": provenance,
                "evidence_h_mem_id": req.evidence_h_mem_id,
                "semantic_recall": "embedded",
                "guidance": "Memory stored at confidence 0.5 with a semantic embedding, provenance model_inference (the extraction ceiling — a model-synthesized memory never retrieves as tool-observed). Use memory_update to adjust confidence after outcome observation. Retrieve via curator_memory_recall with this entity, or curator_semantic_search by meaning."
            }))
        })
        .await
    }

    /// Update an existing memory's confidence via Bayesian combination.
    ///
    /// The new confidence is combined with the existing confidence using
    /// log-odds (Bayesian) pooling — not replacement.
    #[tool(
        description = "Update memory confidence by log-odds pooling; tool observations preserve value, ID and observation time. The input must be in [0, 1]. Observation confidence can change only on its original inference route. Other memories can optionally replace their value and rotate their ID; use the returned h_mem_id. This is ConfidenceUpdate::Combine; memory_resolve_contradiction's update_confidence uses ConfidenceUpdate::Replace instead. Above 0.5 raises the stored confidence, below 0.5 lowers it, 0.5 leaves it unchanged."
    )]
    pub async fn memory_update(
        &self,
        Parameters(req): Parameters<MemoryUpdateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "memory_update", async {
            let new_confidence_raw = checked_confidence("new_confidence", req.new_confidence)?;
            let (source_memory, h_mem_id, existing_h_mem) = fetch_existing_h_mem_routed(
                &self.db,
                "h_mem_id",
                &req.h_mem_id,
                format!("h_mem '{}' not found", req.h_mem_id),
                "Failed to fetch h_mem for update",
            )?;

            // Bayesian-combine the new confidence with the existing one.
            let combined = hkask_memory::apply_confidence_update(
                existing_h_mem.confidence,
                new_confidence_raw,
                hkask_memory::ConfidenceUpdate::Combine,
            );

            let value = req
                .new_value
                .map(serde_json::Value::from)
                .unwrap_or_else(|| existing_h_mem.value.clone());
            if existing_h_mem.provenance == hkask_storage::Provenance::ToolObserved
                && value != existing_h_mem.value
            {
                return Err(McpToolError::failed_precondition(
                    "memory_update cannot replace a tool_observed value. Omit new_value to update confidence, or record a separate interpretation with its own evidence.",
                ));
            }

            let effective_provenance = join_provenance(
                hkask_mcp_server::current_call_provenance(),
                existing_h_mem.inference_provenance,
            );
            let target_memory = self.db.write_memory_for_provenance(effective_provenance)?;
            let same_route = effective_provenance == existing_h_mem.inference_provenance
                && Arc::ptr_eq(&source_memory, &target_memory);
            let observed = existing_h_mem.provenance == hkask_storage::Provenance::ToolObserved;
            let written_id = if observed {
                update_observed_confidence(&source_memory, &existing_h_mem, combined, same_route)?;
                h_mem_id
            } else if same_route {
                let write = source_memory
                    .prepare_semantic_revision(&h_mem_id, value, combined)
                    .map_err(|e| map_memory_store_error(e, "Failed to prepare memory revision"))?;
                publish_semantic_write(self.inference_port.as_ref(), write).await?
            } else {
                publish_provenance_upgraded_revision(
                    self.inference_port.as_ref(),
                    &source_memory,
                    &target_memory,
                    &h_mem_id,
                    &existing_h_mem,
                    value,
                    combined,
                    effective_provenance,
                )
                .await?
            };

            RegulationSpan::Curation.emit("memory_updated");

            // CU-31 (b): a write that leaves an auto-prunable row at or below the
            // consolidation floor is a deferred delete — the response says
            // so, never silently. Knowledge-layer rows are protected from
            // the automatic sweep, so the same confidence is not a deferred
            // delete for them.
            let combined_confidence = combined.value();
            let floor = consolidation_floor();
            let auto_prunable = hkask_memory::is_auto_prunable_entity(&existing_h_mem.entity);
            let mut response = json!({
                "updated": true,
                "h_mem_id": written_id.to_string(),
                "semantic_recall": if observed { "unchanged" } else { "embedded" },
                "previous_confidence": existing_h_mem.confidence.value(),
                "input_confidence": req.new_confidence,
                "combined_confidence": combined_confidence,
                "reason": req.reason,
                "guidance": "Confidence updated via Bayesian combination. Use curator_memory_recall to verify."
            });
            if combined_confidence <= floor && auto_prunable {
                response["deferred_delete"] = json!(true);
                response["deferred_delete_note"] = json!(format!(
                    "the combined confidence {:.2} is at or below the editor's consolidation floor \
                     ({floor}) — the next consolidation pass deletes this row; \
                     memory_resolve_contradiction's 'forget' is the honest strategy for intentional removal",
                    combined_confidence
                ));
            } else if combined_confidence <= floor {
                response["deferred_delete"] = json!(false);
                response["deferred_delete_note"] = json!(format!(
                    "the combined confidence {:.2} is at or below the editor's consolidation floor \
                     ({floor}), but '{}' is a knowledge-layer entity and the automatic sweep does \
                     not delete it; use memory_resolve_contradiction's 'forget' with operator \
                     approval for intentional removal",
                    combined_confidence, existing_h_mem.entity
                ));
            }
            Ok(response)
        })
        .await
    }

    /// Close a skill-use incident: record what resolved it. The resolution is
    /// written into the incident h_mem's value — outcome, resolved_by,
    /// resolved_at, optional note — via the same row-replacement path as
    /// `memory_update`, so the returned h_mem_id is a NEW id (the old one
    /// does not survive), confidence is preserved, the embedded passage is
    /// recomputed including the resolution, and `observed_at` resets to now.
    /// The entity (`skill_use_issue:<skill>`) and attribute are unchanged,
    /// so log listings still find the incident. Refuses rows that are not
    /// `skill_use_issue:*` incidents and refuses to overwrite an existing
    /// resolution — resolution is recorded once, never revised in place
    /// (record a successor incident instead).
    #[tool(
        description = "Record the resolution of a skill-use incident: outcome (fixed | not_a_defect | wont_fix | superseded), resolved_by (commit, card id, path), optional note. The incident row is replaced (memory_update semantics): the returned h_mem_id is new, confidence is preserved, the embedded passage is recomputed, observed_at resets. Refuses non-incident rows and re-resolution of an already-resolved incident."
    )]
    pub async fn curator_resolve_skill_use_issue(
        &self,
        Parameters(req): Parameters<ResolveSkillUseIssueRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_resolve_skill_use_issue", async {
            require_text("resolved_by", &req.resolved_by)?;
            if let Some(note) = req.note.as_deref() {
                require_text("note", note)?;
            }
            let (written_id, entity, resolution) = self
                .resolve_incident_row(
                    &req.h_mem_id,
                    req.outcome,
                    &req.resolved_by,
                    req.note.as_deref(),
                )
                .await?;

            RegulationSpan::Curation.emit("skill_use_issue_resolved");

            Ok(json!({
                "resolved": true,
                "h_mem_id": written_id,
                "entity": entity,
                "resolution": resolution,
                "guidance": "The incident is closed. curator_list_skill_use_issues with status=open no longer returns it; status=resolved does."
            }))
        })
        .await
    }

    /// Resolve one incident row: fetch it, refuse non-incidents and
    /// already-resolved rows, record the resolution once, and return
    /// `(new h_mem_id, entity, resolution)`. Shared by the single-row tool and
    /// the class-scoped bulk tool so resolution-once and provenance handling
    /// have exactly one implementation.
    async fn resolve_incident_row(
        &self,
        h_mem_id: &str,
        outcome: IssueResolutionOutcome,
        resolved_by: &str,
        note: Option<&str>,
    ) -> Result<(String, String, serde_json::Value), McpToolError> {
        let (source_memory, fetched_id, existing_h_mem) = fetch_existing_h_mem_routed(
            &self.db,
            "h_mem_id",
            h_mem_id,
            format!("h_mem '{h_mem_id}' not found"),
            "Failed to fetch h_mem for resolution",
        )?;
        if !existing_h_mem.entity.starts_with("skill_use_issue:") {
            return Err(McpToolError::invalid_argument(format!(
                "h_mem '{h_mem_id}' is not a skill-use incident (entity '{}' does not start with 'skill_use_issue:')",
                existing_h_mem.entity
            )));
        }
        if existing_h_mem.value.get("resolution").is_some() {
            return Err(McpToolError::failed_precondition(format!(
                "incident '{h_mem_id}' is already resolved; resolution is recorded once — file a successor incident if the situation changed"
            )));
        }
        let mut value = existing_h_mem.value.clone();
        let resolved_at = chrono::Utc::now().to_rfc3339();
        let mut resolution = json!({
            "outcome": outcome.as_str(),
            "resolved_by": resolved_by,
            "resolved_at": resolved_at,
        });
        if let Some(note) = note {
            resolution["note"] = json!(note);
        }
        value["resolution"] = resolution.clone();

        let effective_provenance = join_provenance(
            hkask_mcp_server::current_call_provenance(),
            existing_h_mem.inference_provenance,
        );
        let target_memory = self.db.write_memory_for_provenance(effective_provenance)?;
        let written_id = if effective_provenance == existing_h_mem.inference_provenance
            && Arc::ptr_eq(&source_memory, &target_memory)
        {
            let write = source_memory
                .prepare_semantic_revision(&fetched_id, value, existing_h_mem.confidence)
                .map_err(|e| map_memory_store_error(e, "Failed to prepare incident resolution"))?;
            publish_semantic_write(self.inference_port.as_ref(), write).await?
        } else {
            publish_provenance_upgraded_revision(
                self.inference_port.as_ref(),
                &source_memory,
                &target_memory,
                &fetched_id,
                &existing_h_mem,
                value,
                existing_h_mem.confidence,
                effective_provenance,
            )
            .await?
        };

        Ok((
            written_id.to_string(),
            existing_h_mem.entity.to_string(),
            resolution,
        ))
    }

    /// Apply one resolution to every open incident of one ownership class.
    #[tool(
        description = "Resolve many skill-use incidents of one class in one actuation. Filters: failure_origin (required, closed vocabulary), optional failure_type, skill, since. Only open rows are candidates; rows already resolved are counted and skipped, never re-resolved. Refuses zero matches, a blank resolved_by, and a match count that differs from confirm_count. Run with dry_run=true first: it returns the matched ids and count and writes nothing. The note must name the class rule and the fix commit, so the record does not present rows as individually investigated."
    )]
    pub async fn curator_resolve_skill_use_issues_bulk(
        &self,
        Parameters(req): Parameters<ResolveSkillUseIssuesBulkRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_resolve_skill_use_issues_bulk", async {
            require_text("resolved_by", &req.resolved_by)?;
            if let Some(note) = req.note.as_deref() {
                require_text("note", note)?;
            }
            if let Some(skill) = req.skill.as_deref() {
                let valid = !skill.is_empty()
                    && skill.chars().all(|c| {
                        c.is_ascii_lowercase()
                            || c.is_ascii_digit()
                            || matches!(c, ':' | '.' | '_' | '-')
                    });
                if !valid {
                    return Err(McpToolError::invalid_argument(
                        "skill must be a lowercase [a-z0-9:._-] manifest ID",
                    ));
                }
            }
            let since = match req.since.as_deref() {
                None => None,
                Some(raw) => Some(parse_since(raw)?),
            };
            let want_origin = req.failure_origin.as_str();
            let memories = read_memories_for_call(&self.db)?;
            let mut open = Vec::new();
            let mut already_resolved = 0usize;
            for memory in &memories {
                let fetched = match req.skill.as_deref() {
                    Some(skill) => memory.h_mems_by_entity(&format!("skill_use_issue:{skill}")),
                    None => memory.h_mems_by_entity_prefix("skill_use_issue:"),
                }
                .map_err(|e| map_memory_store_error(e, "Listing skill-use issues failed"))?;
                for row in fetched {
                    if row.value.get("failure_origin").and_then(|v| v.as_str()) != Some(want_origin)
                    {
                        continue;
                    }
                    if let Some(want_type) = req.failure_type.as_deref() {
                        if row.value.get("failure_type").and_then(|v| v.as_str())
                            != Some(want_type)
                        {
                            continue;
                        }
                    }
                    if let Some(since) = since {
                        if row.observed_at < since {
                            continue;
                        }
                    }
                    if row.value.get("resolution").is_some() {
                        already_resolved += 1;
                        continue;
                    }
                    open.push(row.id.to_string());
                }
            }
            open.sort();
            open.dedup();
            if open.is_empty() {
                return Err(McpToolError::failed_precondition(format!(
                    "no open '{want_origin}' incidents match the filter ({already_resolved} already resolved)"
                )));
            }
            let matched = open.len();
            if req.dry_run {
                return Ok(json!({
                    "dry_run": true,
                    "matched": matched,
                    "already_resolved_skipped": already_resolved,
                    "ids": open,
                    "guidance": "Re-run with dry_run=false and confirm_count set to matched to resolve these rows."
                }));
            }
            let confirm = req.confirm_count.ok_or_else(|| {
                McpToolError::invalid_argument(
                    "confirm_count is required when dry_run is false; run a dry run first",
                )
            })?;
            if confirm as usize != matched {
                return Err(McpToolError::failed_precondition(format!(
                    "confirm_count {confirm} does not match {matched} matched open incidents; run a dry run and pass that count"
                )));
            }
            let mut resolved = 0usize;
            for id in &open {
                self.resolve_incident_row(id, req.outcome, &req.resolved_by, req.note.as_deref())
                    .await
                    .map_err(|error| {
                        McpToolError::failed_precondition(format!(
                            "batch stopped after {resolved} of {matched} rows; row {id} failed: {error}"
                        ))
                    })?;
                resolved += 1;
            }
            RegulationSpan::Curation.emit("skill_use_issues_resolved_bulk");

            Ok(json!({
                "resolved": resolved,
                "already_resolved_skipped": already_resolved,
                "outcome": req.outcome.as_str(),
                "resolved_by": req.resolved_by,
                "guidance": "Each row now carries the same resolution. A row is never presented as individually investigated; the note records the class rule."
            }))
        })
        .await
    }

    /// Resolve a contradiction between two or more memories.
    ///
    /// This is the therapy process tool — it resolves cognitive dissonance
    /// in the memory store by forgetting or de-conflicting contradictory
    /// h_mems.
    #[tool(
        description = "Resolve a contradiction between memories by acting on one target h_mem: 'forget' deletes it, 'update_confidence' replaces its confidence and returns its current id. Tool observations keep their ID and require unchanged inference routing. The replacement mode is ConfidenceUpdate::Replace, not Bayesian combination. Requires a non-blank reason citing the contradiction. A forget records a requested reg.curation event before deleting and a terminal event after the outcome — never in the memory store. If the request audit fails, the row is left intact and a failed_precondition error is returned; a delete error or terminal-audit failure returns an internal error reporting the uncertain outcome. The success response's audit_persisted field is true."
    )]
    pub async fn memory_resolve_contradiction(
        &self,
        Parameters(req): Parameters<MemoryResolveContradictionRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "memory_resolve_contradiction", async {
            if req.h_mem_ids.is_empty() || req.h_mem_ids.iter().any(|id| id.trim().is_empty()) {
                return Err(McpToolError::invalid_argument(
                    "h_mem_ids must contain at least one non-empty h_mem ID",
                ));
            }
            require_text("reason", &req.reason)?;
            if !RESOLUTION_STRATEGIES.contains(&req.strategy.as_str()) {
                return Err(McpToolError::invalid_argument(format!(
                    "Unknown strategy '{}' — must be one of: {}",
                    req.strategy,
                    RESOLUTION_STRATEGIES.join(", ")
                )));
            }
            let (source_memory, target_id, target_h_mem) = fetch_existing_h_mem_routed(
                &self.db,
                "target_h_mem_id",
                &req.target_h_mem_id,
                format!("Target h_mem '{}' not found", req.target_h_mem_id),
                "Failed to fetch target h_mem",
            )?;
            let effective_provenance = join_provenance(
                hkask_mcp_server::current_call_provenance(),
                target_h_mem.inference_provenance,
            );

            match req.strategy.as_str() {
                "forget" => {
                    // CU-23 + S044-F03: record the request before deletion and
                    // a terminal outcome afterward, stamped with
                    // `effective_provenance` so public `reg_query` calls never
                    // leak private curation reasons. A missing request audit
                    // refuses deletion; a delete error or missing terminal
                    // audit is surfaced as uncertain rather than false success.
                    let persist_audit = |operation: &str, outcome: &str| {
                        persist_curation_record(
                            &self.db.stores_for_provenance(effective_provenance),
                            &self.webid,
                            operation,
                            json!({
                                "target_h_mem_id": req.target_h_mem_id,
                                "contradicting_h_mem_ids": req.h_mem_ids,
                                "reason": req.reason,
                                "outcome": outcome,
                            }),
                            effective_provenance,
                        )
                    };
                    if !persist_audit("contradiction_forget_requested", "requested") {
                        return Err(McpToolError::failed_precondition(
                            "cannot forget h_mem: the curation request audit record could not be persisted",
                        ));
                    }
                    if let Err(error) = source_memory
                        .delete_h_mem(&target_id)
                        .map_err(|e| map_memory_store_error(e, "Failed to forget h_mem"))
                    {
                        let audit_persisted = persist_audit(
                            "contradiction_forget_outcome_uncertain",
                            "uncertain",
                        );
                        return Err(McpToolError::internal(format!(
                            "the forget outcome is uncertain after the delete error (terminal audit persisted: {audit_persisted}): {error}"
                        )));
                    }
                    if !persist_audit("contradiction_forgotten", "completed") {
                        return Err(McpToolError::internal(
                            "h_mem was deleted, but the completion audit record could not be persisted; the outcome is uncertain",
                        ));
                    }
                    RegulationSpan::Curation.emit("contradiction_forgotten");
                    Ok(json!({
                        "resolved": true,
                        "strategy": "forget",
                        "target_h_mem_id": req.target_h_mem_id,
                        "contradicting_h_mem_ids": req.h_mem_ids,
                        "reason": req.reason,
                        "audit_persisted": true
                    }))
                }
                "update_confidence" => {
                    let new_confidence = req.new_confidence.ok_or_else(|| {
                        McpToolError::invalid_argument(
                            "new_confidence is required for 'update_confidence' strategy",
                        )
                    })?;
                    let confidence = checked_confidence("new_confidence", new_confidence)?;
                    let target_memory = self.db.write_memory_for_provenance(effective_provenance)?;
                    let updated_confidence = hkask_memory::apply_confidence_update(
                        target_h_mem.confidence,
                        confidence,
                        hkask_memory::ConfidenceUpdate::Replace,
                    );
                    let same_route = effective_provenance == target_h_mem.inference_provenance
                        && Arc::ptr_eq(&source_memory, &target_memory);
                    let written_id = if target_h_mem.provenance == hkask_storage::Provenance::ToolObserved {
                        update_observed_confidence(&source_memory, &target_h_mem, updated_confidence, same_route)?;
                        target_id
                    } else if same_route {
                        let write = source_memory
                            .prepare_semantic_revision(
                                &target_id,
                                target_h_mem.value,
                                updated_confidence,
                            )
                            .map_err(|e| {
                                map_memory_store_error(
                                    e,
                                    "Failed to prepare contradiction revision",
                                )
                            })?;
                        publish_semantic_write(self.inference_port.as_ref(), write).await?
                    } else {
                        publish_provenance_upgraded_revision(
                            self.inference_port.as_ref(),
                            &source_memory,
                            &target_memory,
                            &target_id,
                            &target_h_mem,
                            target_h_mem.value.clone(),
                            updated_confidence,
                            effective_provenance,
                        )
                        .await?
                    };
                    RegulationSpan::Curation.emit("contradiction_confidence_lowered");
                    // CU-31 (b): at or below the floor an auto-prunable row is a
                    // deferred delete — the response says so. Knowledge-layer
                    // rows are protected from the automatic sweep.
                    let floor = consolidation_floor();
                    let auto_prunable =
                        hkask_memory::is_auto_prunable_entity(&target_h_mem.entity);
                    let mut response = json!({
                        "resolved": true,
                        "strategy": "update_confidence",
                        "target_h_mem_id": written_id.to_string(),
                        "new_confidence": new_confidence,
                        "contradicting_h_mem_ids": req.h_mem_ids,
                        "reason": req.reason
                    });
                    if confidence.value() <= floor && auto_prunable {
                        response["deferred_delete"] = json!(true);
                        response["deferred_delete_note"] = json!(format!(
                            "the new confidence {:.2} is at or below the editor's consolidation floor \
                             ({floor}) — the next consolidation pass deletes this row; \
                             'forget' is the honest strategy for intentional removal",
                            confidence.value()
                        ));
                    } else if confidence.value() <= floor {
                        response["deferred_delete"] = json!(false);
                        response["deferred_delete_note"] = json!(format!(
                            "the new confidence {:.2} is at or below the editor's consolidation floor \
                             ({floor}), but '{}' is a knowledge-layer entity and the automatic sweep \
                             does not delete it; 'forget' with operator approval is the intentional \
                             removal path",
                            confidence.value(), target_h_mem.entity
                        ));
                    }
                    Ok(response)
                }
                other => Err(McpToolError::internal(format!(
                    "strategy '{other}' passed validation but has no handler"
                ))),
            }
        })
        .await
    }

    // ── Memory hygiene tools (age prune + dedup) ─────────────────────────
    //
    // Complements the confidence-based consolidation service with two
    // deterministic, non-LLM axes: age-based hard-delete and near-duplicate
    // string dedup. Both are operator-invoked — the curator proposes, the
    // operator approves (same consent model as therapy/contradiction
    // resolution).

    /// Prune h_mems older than a specified age. Hard-deletes h_mems whose
    /// observation timestamp is older than `max_age_days`, optionally
    /// sparing h_mems recalled within a grace window. Distinct from
    /// confidence decay (lowers weight, never deletes) and confidence-based
    /// consolidation (deletes low-confidence).
    #[tool(
        description = "Hard-delete curator h_mems older than max_age_days: by default turn storage only (curator:thread:), leaving knowledge-layer rows untouched. prefixes=[\"...\"] prunes only allowlisted episodic prefixes (curator:thread:, skill_use_issue:); any other prefix is refused. all_layers=true is refused — full-store pruning is not available through this MCP tool, so a model caller cannot delete knowledge-layer memories; name an allowlisted episodic prefix instead. spare_recalled_within_days spares rows recalled within that many days. Deterministic, non-LLM. Distinct from confidence-based consolidation. A request audit is required before deletion and a terminal audit after the outcome; request failure leaves rows intact, mutation or terminal-audit failure reports an uncertain outcome, and success carries audit_persisted=true."
    )]
    pub async fn curator_memory_prune(
        &self,
        Parameters(req): Parameters<MemoryPruneRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_memory_prune", async {
            if req.max_age_days <= 0 {
                return Err(McpToolError::invalid_argument(
                    "max_age_days must be positive",
                ));
            }
            // The store subtracts these from now; an amount no calendar
            // offset can hold is refused here, before it reaches the store.
            lookback_start("max_age_days", chrono::Duration::try_days(req.max_age_days))?;
            if let Some(days) = req.spare_recalled_within_days {
                if days <= 0 {
                    return Err(McpToolError::invalid_argument(
                        "spare_recalled_within_days must be positive",
                    ));
                }
                lookback_start(
                    "spare_recalled_within_days",
                    chrono::Duration::try_days(days),
                )?;
            }
            let memories = read_memories_for_call(&self.db)?;
            let call_provenance = hkask_mcp_server::current_call_provenance();

            // R3 fail-closed scope: a model caller may only prune the
            // allowlisted episodic prefixes — turn storage and the
            // skill-use incident log. Full-store pruning is refused
            // outright, so no caller-controlled argument can reach
            // knowledge-layer rows (rulings, verified status, lessons).
            // Empty, conflicting, and non-allowlisted scope requests are
            // rejected visibly — a silent no-op or a silently-picked scope
            // is a broken feedback loop.
            if req.all_layers == Some(true) {
                if req.prefixes.is_some() {
                    return Err(McpToolError::invalid_argument(
                        "conflicting scopes: all_layers=true and prefixes are both set — name one scope",
                    ));
                }
                return Err(McpToolError::invalid_argument(format!(
                    "all_layers=true is not available through curator_memory_prune: full-store \
                     pruning is refused so a model caller cannot delete knowledge-layer memories. \
                     Name an allowlisted episodic prefix instead: {}",
                    hkask_memory::AUTO_PRUNABLE_ENTITY_PREFIXES.join(", ")
                )));
            }
            if let Some(prefixes) = req.prefixes.as_deref() {
                if prefixes.is_empty() {
                    return Err(McpToolError::invalid_argument(
                        "prefixes must name at least one entity prefix — an empty list would silently prune nothing",
                    ));
                }
                for prefix in prefixes {
                    if !hkask_memory::AUTO_PRUNABLE_ENTITY_PREFIXES.contains(&prefix.as_str()) {
                        return Err(McpToolError::invalid_argument(format!(
                            "prefix '{prefix}' is not allowlisted for curator_memory_prune: \
                             allowed episodic prefixes are [{}]. Knowledge-layer and unknown \
                             prefixes are refused so a model caller cannot delete durable memory.",
                            hkask_memory::AUTO_PRUNABLE_ENTITY_PREFIXES.join(", ")
                        )));
                    }
                }
            }
            let explicit_scope: Vec<&str> = if let Some(prefixes) = req.prefixes.as_deref() {
                prefixes.iter().map(String::as_str).collect()
            } else {
                vec![thread_turns::SHARED_TURN_PREFIX]
            };

            let admission = maintenance_admission();
            let scope = hkask_memory::MaintenanceScope {
                prefixes: Some(
                    explicit_scope
                        .iter()
                        .map(|prefix| (*prefix).to_string())
                        .collect(),
                ),
                max_age_days: req.max_age_days,
                spare_recalled_within_days: req.spare_recalled_within_days,
                limit: None,
                admission,
            };
            if !persist_curation_record(
                &self.db.stores_for_provenance(call_provenance),
                &self.webid,
                "memory_prune_requested",
                json!({
                    "scope": "prefixes",
                    "prefixes": explicit_scope,
                    "max_age_days": req.max_age_days,
                    "spare_recalled_within_days": req.spare_recalled_within_days,
                    "outcome": "requested",
                }),
                call_provenance,
            ) {
                return Err(McpToolError::failed_precondition(
                    "cannot prune h_mems: the curation request audit record could not be persisted",
                ));
            }

            let mut outcome = hkask_memory::memory_store::PruneOutcome {
                candidates: 0,
                deleted_count: 0,
                spared_count: 0,
                failed_count: 0,
            };
            let mut excluded_private = 0usize;
            let mut mutation_error = None;
            for memory in &memories {
                match memory.prune_by_age_in_scope(&scope) {
                    Ok(report) => {
                        let part = report.outcome;
                        outcome.candidates += part.candidates;
                        outcome.deleted_count += part.deleted_count;
                        outcome.spared_count += part.spared_count;
                        outcome.failed_count += part.failed_count;
                        excluded_private += report.excluded_private;
                    }
                    Err(error) => {
                        mutation_error =
                            Some(map_memory_store_error(error, "Age-based prune failed"));
                        break;
                    }
                }
            }

            let (operation, audit_outcome) = if mutation_error.is_some() {
                ("memory_prune_outcome_uncertain", "uncertain")
            } else {
                ("memory_pruned", "completed")
            };
            let audit_persisted = persist_curation_record(
                &self.db.stores_for_provenance(call_provenance),
                &self.webid,
                operation,
                json!({
                    "scope": "prefixes",
                    "prefixes": explicit_scope,
                    "max_age_days": req.max_age_days,
                    "candidates": outcome.candidates,
                    "deleted_count": outcome.deleted_count,
                    "spared_count": outcome.spared_count,
                    "failed_count": outcome.failed_count,
                    "outcome": audit_outcome,
                    "counts_are_partial": mutation_error.is_some(),
                    "error": mutation_error.as_ref().map(|error| error.to_string()),
                }),
                call_provenance,
            );
            if !audit_persisted {
                return Err(McpToolError::internal(
                    "the prune terminal audit record could not be persisted; the outcome is uncertain",
                ));
            }
            if let Some(error) = mutation_error {
                return Err(McpToolError::internal(format!(
                    "age-based prune may have partially mutated h_mems; outcome is uncertain: {error}"
                )));
            }
            RegulationSpan::Curation.emit("memory_pruned");

            let mut out = json!({
                "pruned": true,
                "audit_persisted": true,
                "scope": "prefixes",
                "prefixes": req.prefixes,
                "max_age_days": req.max_age_days,
                "spare_recalled_within_days": req.spare_recalled_within_days,
                "candidates": outcome.candidates,
                "deleted_count": outcome.deleted_count,
                "spared_count": outcome.spared_count,
                "failed_count": outcome.failed_count,
            });
            if excluded_private > 0 {
                out["excluded_private_rows"] = json!(excluded_private);
            }
            Ok(out)
        })
        .await
    }

    /// Deduplicate h_mems by normalized string value. Groups by
    /// (entity, attribute, normalized_value, inference_provenance), keeps
    /// highest-confidence, deletes the rest. Non-string values skipped.
    #[tool(
        description = "Delete duplicate curator h_mems: among the newest `limit` rows (default 10000), rows sharing entity, attribute, normalized value, and inference-provenance lane keep the highest-confidence row. Public calls never delete private-marked rows. Deterministic, non-LLM. Non-string values and turn storage (curator:thread:) skipped. limit_reached is true when older rows may have been left unscanned. A request audit is required before deletion and a terminal audit after the outcome; request failure leaves rows intact, mutation or terminal-audit failure reports an uncertain outcome, and success carries audit_persisted=true."
    )]
    pub async fn curator_memory_dedup(
        &self,
        Parameters(req): Parameters<MemoryDedupRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_memory_dedup", async {
            let limit = req.limit.unwrap_or(10_000);
            if limit == 0 {
                return Err(McpToolError::invalid_argument("limit must be positive"));
            }
            let memories = read_memories_for_call(&self.db)?;
            let call_provenance = hkask_mcp_server::current_call_provenance();

            if !persist_curation_record(
                &self.db.stores_for_provenance(call_provenance),
                &self.webid,
                "memory_dedup_requested",
                json!({
                    "limit": limit,
                    "outcome": "requested",
                }),
                call_provenance,
            ) {
                return Err(McpToolError::failed_precondition(
                    "cannot deduplicate h_mems: the curation request audit record could not be persisted",
                ));
            }

            let mut outcome = hkask_memory::memory_store::DedupOutcome {
                scanned: 0,
                groups_with_dupes: 0,
                deleted_count: 0,
                failed_count: 0,
                skipped_non_string: 0,
                skipped_turn_storage: 0,
            };
            let mut excluded_private = 0usize;
            let mut limit_reached = false;
            let admission = maintenance_admission();
            let mut mutation_error = None;
            for memory in &memories {
                let remaining = limit.saturating_sub(outcome.scanned);
                if remaining == 0 {
                    limit_reached = true;
                    break;
                }
                let scope = hkask_memory::MaintenanceScope {
                    prefixes: None,
                    max_age_days: 0,
                    spare_recalled_within_days: None,
                    limit: Some(remaining),
                    admission,
                };
                match memory.dedup_by_normalized_value_in_scope(&scope) {
                    Ok(report) => {
                        let part = report.outcome;
                        if part.scanned == remaining {
                            limit_reached = true;
                        }
                        outcome.scanned += part.scanned;
                        outcome.groups_with_dupes += part.groups_with_dupes;
                        outcome.deleted_count += part.deleted_count;
                        outcome.failed_count += part.failed_count;
                        outcome.skipped_non_string += part.skipped_non_string;
                        outcome.skipped_turn_storage += part.skipped_turn_storage;
                        excluded_private += report.excluded_private;
                    }
                    Err(error) => {
                        mutation_error = Some(map_memory_store_error(
                            error,
                            "Normalized-value dedup failed",
                        ));
                        break;
                    }
                }
            }

            let (operation, audit_outcome) = if mutation_error.is_some() {
                ("memory_dedup_outcome_uncertain", "uncertain")
            } else {
                ("memory_deduped", "completed")
            };
            let audit_persisted = persist_curation_record(
                &self.db.stores_for_provenance(call_provenance),
                &self.webid,
                operation,
                json!({
                    "limit": limit,
                    "scanned": outcome.scanned,
                    "groups_with_dupes": outcome.groups_with_dupes,
                    "deleted_count": outcome.deleted_count,
                    "failed_count": outcome.failed_count,
                    "skipped_non_string": outcome.skipped_non_string,
                    "skipped_turn_storage": outcome.skipped_turn_storage,
                    "outcome": audit_outcome,
                    "counts_are_partial": mutation_error.is_some(),
                    "error": mutation_error.as_ref().map(|error| error.to_string()),
                }),
                call_provenance,
            );
            if !audit_persisted {
                return Err(McpToolError::internal(
                    "the dedup terminal audit record could not be persisted; the outcome is uncertain",
                ));
            }
            if let Some(error) = mutation_error {
                return Err(McpToolError::internal(format!(
                    "normalized-value dedup may have partially mutated h_mems; outcome is uncertain: {error}"
                )));
            }
            RegulationSpan::Curation.emit("memory_deduped");

            let mut out = json!({
                "deduped": true,
                "audit_persisted": true,
                "scanned": outcome.scanned,
                "limit_reached": limit_reached,
                "groups_with_dupes": outcome.groups_with_dupes,
                "deleted_count": outcome.deleted_count,
                "failed_count": outcome.failed_count,
                "skipped_non_string": outcome.skipped_non_string,
                "skipped_turn_storage": outcome.skipped_turn_storage,
            });
            if excluded_private > 0 {
                out["excluded_private_rows"] = json!(excluded_private);
            }
            Ok(out)
        })
        .await
    }

    /// Repair semantic embeddings for knowledge-layer h_mems whose insert-time
    /// embedding failed. Embeddings-table-only — no h_mem is created,
    /// modified, or deleted. Thread turns are recoverable; distillation
    /// watermarks and goal rows are excluded.
    #[tool(
        description = "Backfill semantic embeddings across the memory store — `missing` embeds h_mems whose exact canonical passage lacks a row; `model_mismatch` re-embeds rows a model migration gated out. Eligibility for mode=missing is exact (entity + canonical passage), not entity-level; thread turns are recoverable, while distillation watermarks and goal rows are excluded. mode=model_mismatch re-embeds stored rows whose recorded model matches neither the current requested embedding model nor its provider-confirmed actual form — the same two-form predicate the search gate excludes on. dry_run lists candidates and changes nothing; in model_mismatch mode it still makes one embedding call to learn the provider's name for the model."
    )]
    pub async fn curator_memory_backfill_embeddings(
        &self,
        Parameters(req): Parameters<BackfillEmbeddingsRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_memory_backfill_embeddings", async {
            let mode = match req.mode.as_deref().map(str::trim) {
                None | Some("") | Some("missing") => backfill::BackfillMode::Missing,
                Some("model_mismatch") => backfill::BackfillMode::ModelMismatch,
                Some(other) => {
                    return Err(McpToolError::invalid_argument(format!(
                        "unknown mode '{other}' — must be one of: {}",
                        BACKFILL_MODES.join(", ")
                    )));
                }
            };

            let memory = self
                .db
                .write_memory_for_provenance(hkask_mcp_server::current_call_provenance())?;

            match mode {
                backfill::BackfillMode::Missing => {
                    backfill::backfill_missing_passages(
                        self.inference_port.as_ref(),
                        &memory,
                        req.dry_run.unwrap_or(false),
                    )
                    .await
                }
                backfill::BackfillMode::ModelMismatch => {
                    backfill::backfill_model_mismatched_rows(
                        self.inference_port.as_ref(),
                        &memory,
                        req.dry_run.unwrap_or(false),
                    )
                    .await
                }
            }
        })
        .await
    }

    /// Queries the thread's turn h_mems (`curator:thread:<thread_id>`) via
    /// `thread_turns::thread_turns`, the one turn-discovery contract shared
    /// with the distillation pass. Returns their IDs and content as
    /// extraction candidates. The curator reviews and inserts the ones
    /// worth keeping via `memory_insert` (which requires evidence citation).
    /// This is the on-demand version of ALWAYS-mode learning — no
    /// background LLM call, no automatic insertion.
    #[tool(
        description = "List one thread's stored turns as memory_insert candidates — each returned h_mem_id is valid evidence; read-only, no model call, nothing inserted. Takes the complete thread id and returns that thread's turn h_mems with IDs and content."
    )]
    pub async fn curator_memory_extract(
        &self,
        Parameters(req): Parameters<MemoryExtractRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_memory_extract", async {
            require_text("thread_id", &req.thread_id)?;
            let memories = read_memories_for_call(&self.db)?;

            // The turn-discovery contract lives in `thread_turns`, shared
            // with the distillation pass: one thread's turns, exactly.
            let mut raw_h_mems = Vec::new();
            let mut seen_ids = std::collections::HashSet::new();
            for memory in &memories {
                let rows = thread_turns::thread_turns(memory, &req.thread_id)
                    .map_err(|e| map_memory_store_error(e, "Failed to query thread turns"))?;
                for row in rows {
                    if seen_ids.insert(row.id) {
                        raw_h_mems.push(row);
                    }
                }
            }
            raw_h_mems.sort_by_key(|row| row.observed_at);
            // The same provenance partition as every other read: a public
            // call context never receives a private-marked turn.
            let (h_mems, excluded_private) = admitted(raw_h_mems);

            let candidates: Vec<serde_json::Value> = h_mems
                .iter()
                .map(|h| {
                    json!({
                        "h_mem_id": h.id.to_string(),
                        "entity": h.entity,
                        "attribute": h.attribute,
                        "value": h.value,
                        "confidence": h.confidence.value(),
                        "observed_at": h.observed_at.to_rfc3339(),
                    })
                })
                .collect();

            RegulationSpan::Curation.emit("memory_extracted");

            let mut result = json!({
                "thread_id": req.thread_id,
                "turn_count": candidates.len(),
                "candidates": candidates,
                "guidance": "Review the candidates and insert the ones worth keeping via memory_insert, citing a candidate's h_mem_id as evidence_h_mem_id.",
            });
            if excluded_private > 0 {
                result["excluded_private_rows"] = json!(excluded_private);
            }
            Ok(result)
        })
        .await
    }

    /// Deterministic code-citation staleness sweep (therapy category g):
    /// flags knowledge-layer h_mems whose repository citations no longer
    /// resolve against the live workspace tree — missing files, `file:line`
    /// past the live file's end, `D<N>` seams retired from `DIVERGENCE.md`.
    /// Strictly read-only (`rows_deleted == 0`): flagged rows are therapy
    /// candidates the operator re-anchors or prunes, so a transient branch
    /// switch can never erase valid memories. A missing `DIVERGENCE.md` is
    /// reported as `divergence_md_present: false` and skips seam checks
    /// visibly rather than faking them.
    #[tool(
        description = "Read-only citation staleness sweep (rows_deleted == 0) over knowledge-layer h_mems: flags missing files, out-of-bounds file:line, and D<N> seams retired from DIVERGENCE.md. Never deletes rows; flagged rows are therapy candidates for operator-approved re-anchoring or pruning. repo_root is the workspace root to check citations against (the directory containing DIVERGENCE.md); it must resolve inside the server's allowed read roots (CWD/data/artifacts) — an arbitrary filesystem root is refused. A missing DIVERGENCE.md is reported as divergence_md_present=false. Deterministic, non-LLM."
    )]
    pub async fn curator_citation_staleness_sweep(
        &self,
        Parameters(req): Parameters<CitationStalenessSweepRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "curator_citation_staleness_sweep", async {
            require_text("repo_root", &req.repo_root)?;
            // F7: confine the sweep to the server's allowed read roots
            // (CWD/data/artifacts). A caller-supplied arbitrary filesystem
            // root is refused by containment, not read.
            let repo_root = hkask_mcp_server::contain_for_read(req.repo_root.trim())?;
            let memories = read_memories_for_call(&self.db)?;

            let mut rows_scanned = 0usize;
            let mut citations_checked = 0usize;
            let mut rows_deleted = 0usize;
            let mut candidates: Vec<serde_json::Value> = Vec::new();
            let mut excluded_private = 0usize;
            for memory in &memories {
                let outcome = forgetting::sweep_stale_code_citations(memory, &repo_root).map_err(
                    |error| map_memory_store_error(error, "Failed to sweep stale code citations"),
                )?;
                rows_scanned += outcome.rows_scanned;
                citations_checked += outcome.citations_checked;
                rows_deleted += outcome.rows_deleted;
                excluded_private += outcome.excluded_private;
                for candidate in outcome.candidates {
                    candidates.push(json!({
                        "h_mem_id": candidate.h_mem_id,
                        "entity": candidate.entity,
                        "attribute": candidate.attribute,
                        "reasons": candidate
                            .reasons
                            .iter()
                            .map(citation_reason_note)
                            .collect::<Vec<_>>(),
                    }));
                }
            }

            RegulationSpan::Curation.emit("memory_citations_swept");

            let mut out = json!({
                "swept": true,
                "rows_scanned": rows_scanned,
                "citations_checked": citations_checked,
                "rows_deleted": rows_deleted,
                "divergence_md_present": repo_root.join("DIVERGENCE.md").is_file(),
                "candidates": candidates,
                "guidance": "Flagged rows are therapy candidates: re-anchor the citation via memory_update, or prune the row via curator_memory_prune, after operator approval. This sweep never deletes rows.",
            });
            if excluded_private > 0 {
                out["excluded_private_rows"] = json!(excluded_private);
            }
            Ok(out)
        })
        .await
    }
}

/// Bounds for caller-supplied content tags on `memory_insert`. These match
/// the corpus tagger's bounds (`MAX_CANDIDATE_TERMS` / `MAX_CONCEPT_LEN`) so
/// the two write paths cannot drift into different tag sizes.
pub(crate) const MAX_CONTENT_TAG_TERMS: usize = 5;
pub(crate) const MAX_CONTENT_TAG_TERM_CHARS: usize = 80;

/// Build the structural ontology for an evidence-cited `memory_insert`
/// assertion, then apply the caller's optional content tags. Candidate terms
/// are trimmed, bounded, and canonicalized locally. The model supplies raw
/// terms only — never namespaces or URIs. No inference call is made here.
fn memory_insert_ontology(
    request: &MemoryInsertRequest,
) -> Result<hkask_types::HMemOntology, McpToolError> {
    let mut ontology = hkask_types::HMemOntology::state(
        hkask_bridge_ontology::sepio::ASSERTION,
        Vec::new(),
        format!(
            "curator-mcp:memory_insert:evidence:{}",
            request.evidence_h_mem_id
        ),
    );

    if request.candidate_terms.len() > MAX_CONTENT_TAG_TERMS {
        return Err(McpToolError::invalid_argument(format!(
            "candidate_terms accepts at most {MAX_CONTENT_TAG_TERMS} entries"
        )));
    }
    let mut terms = Vec::new();
    for raw in &request.candidate_terms {
        let term = raw.trim();
        if term.is_empty() {
            continue;
        }
        if term.chars().count() > MAX_CONTENT_TAG_TERM_CHARS {
            return Err(McpToolError::invalid_argument(format!(
                "candidate term exceeds {MAX_CONTENT_TAG_TERM_CHARS} characters"
            )));
        }
        terms.push(term.to_string());
    }
    let expertise = request
        .expertise
        .as_deref()
        .map(str::parse::<hkask_types::corpus::ExpertiseLevel>)
        .transpose()
        .map_err(McpToolError::invalid_argument)?;
    if expertise.is_some() && terms.is_empty() {
        return Err(McpToolError::invalid_argument(
            "expertise requires at least one candidate term",
        ));
    }
    if !terms.is_empty() {
        ontology.merge_tag_judgments(&terms, expertise);
    }
    Ok(ontology)
}
