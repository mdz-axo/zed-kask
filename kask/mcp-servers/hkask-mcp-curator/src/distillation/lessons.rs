//! Lesson prompt construction, JSON parsing, evidence-ID recovery, Levenshtein
//! slug deduplication, and validation for conversation-thread distillation.

use super::*;

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub(super) struct MutableStateProvenance {
    pub(super) source_locator: String,
    pub(super) version_or_date: String,
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct LessonCandidate {
    pub(super) entity: String,
    pub(super) attribute: String,
    pub(super) text: String,
    pub(super) evidence: Vec<String>,
    #[serde(default)]
    pub(super) mutable_state: Option<bool>,
    #[serde(default)]
    pub(super) state_provenance: Option<MutableStateProvenance>,
}

pub(super) fn has_mutable_state_markers(candidate: &LessonCandidate) -> bool {
    let key = format!("{} {}", candidate.entity, candidate.attribute).to_lowercase();
    let text = candidate.text.to_lowercase();
    [
        "current-",
        "current_",
        "known-defect",
        "tool-count",
        "selected-model",
        "build-state",
        "implementation-status",
        "configuration-status",
    ]
    .iter()
    .any(|marker| key.contains(marker))
        || [
            "currently ",
            "current implementation",
            "current configuration",
            "known defect",
            "tool count",
            "tools as of",
            "at commit ",
            "selected model",
            "build state",
            "implementation status",
        ]
        .iter()
        .any(|marker| text.contains(marker))
}

/// A distillation-output parse failure. The Display message is surfaced in
/// the retry warn so the operator can see the model emitted unparseable
/// output (the thread is retried next pass, watermark not advanced).
#[derive(Debug, thiserror::Error)]
#[error("lesson array parse: {source}")]
pub(super) struct LessonParseError {
    #[source]
    source: serde_json::Error,
}

pub(super) fn parse_lessons(text: &str) -> Result<Vec<LessonCandidate>, LessonParseError> {
    let extracted = hkask_types::json_extract::extract_json_from_response(text);
    let parsed: Vec<LessonCandidate> =
        serde_json::from_str(&extracted).map_err(|source| LessonParseError { source })?;
    Ok(parsed)
}

/// Recover model-corrupted evidence IDs against the batch's actual turn IDs.
///
/// The extraction prompt exposes each passage as `{"h_mem_id": "<uuid>", ...}`.
/// A model may echo the JSON key as a label on the value
/// (`h_mem_id:<uuid>`); strip exactly that known wrapper first. The model also
/// corrupts UUIDs at the character level (dropped hyphens, truncated groups —
/// observed ~1.3% of lessons, e.g. `4d56f468f7` for a 36-char id). A recovery
/// replaces the corrupted id only when exactly one turn id in the batch is
/// within [`EVIDENCE_RECOVERY_MAX_DISTANCE`] edits — an ambiguous or absent
/// match leaves the id untouched and validation rejects as before.
///
/// The returned payload is still only an untrusted candidate:
/// `prepare_lesson` must parse it as a UUID and resolve it to a turn in this
/// batch before any lesson can publish.
pub(super) fn evidence_id_payload(raw: &str) -> &str {
    let trimmed = raw.trim();
    match trimmed.strip_prefix("h_mem_id:") {
        Some(payload) => payload.trim(),
        None => trimmed,
    }
}

pub(super) fn recover_evidence_ids(candidate: &mut LessonCandidate, batch: &[&HMem]) {
    for evidence in &mut candidate.evidence {
        let payload = evidence_id_payload(evidence);
        if payload.parse::<hkask_storage::HMemId>().is_ok() {
            if evidence.as_str() != payload {
                let canonical = payload.to_string();
                *evidence = canonical;
            }
            continue;
        }
        let mut recovered: Option<String> = None;
        let mut match_count = 0usize;
        for turn in batch {
            let id = turn.id.to_string();
            if levenshtein(payload, &id) <= EVIDENCE_RECOVERY_MAX_DISTANCE {
                match_count += 1;
                recovered = Some(id);
            }
        }
        if match_count == 1 {
            let recovered = recovered.expect("match_count 1 implies a match");
            tracing::debug!(
                target: "hkask.mcp.curator.distillation",
                corrupted = %evidence,
                recovered = %recovered,
                "Recovered corrupted evidence id against the batch's turn ids"
            );
            *evidence = recovered;
        }
    }
}

/// Levenshtein edit distance (insert/delete/substitute) over chars.
/// Canonical turn ids are 36-char UUIDs; the two-row DP is bounded by the
/// candidate payload length times 36.
pub(super) fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for (i, char_a) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, char_b) in b.iter().enumerate() {
            let cost = usize::from(char_a != char_b);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

/// One evidence-validated lesson prepared for atomic publication. Invalid
/// candidates return `Ok(None)`; storage read failures remain retryable errors.
pub(super) struct PreparedLesson {
    pub(super) h_mem: HMem,
    pub(super) entity: String,
    pub(super) attribute: String,
    pub(super) text: String,
    pub(super) recall_text: String,
}

pub(super) fn prepare_lesson(
    memory: &hkask_memory::MemoryStore,
    batch: &[&HMem],
    candidate: &LessonCandidate,
    thread_id: &str,
    webid: WebID,
    inference_provenance: hkask_types::InferenceProvenance,
) -> Result<Option<PreparedLesson>, hkask_memory::MemoryStoreError> {
    let entity = candidate.entity.trim();
    let attribute = candidate.attribute.trim();
    let text = candidate.text.trim();
    if entity.is_empty()
        || attribute.is_empty()
        || text.is_empty()
        || entity.len() > MAX_ENTITY_CHARS
        || attribute.len() > MAX_ENTITY_CHARS
        || candidate.evidence.is_empty()
    {
        tracing::warn!(
            target: "hkask.mcp.curator.distillation",
            "Skipping malformed lesson candidate (empty or oversized entity/attribute, empty text, or no evidence)"
        );
        return Ok(None);
    }
    // Canonical entity-key gate — the store's `validate_entity_key`
    // predicate mirrored at the per-candidate boundary (one
    // predicate, two callers). A non-canonical key would fail the
    // whole batch's atomic publication: the store rejects it, the
    // watermark never advances, and the thread's distillation stalls
    // forever (therapy 2026-10-09, card 7d17d334). Skip the candidate
    // with a teaching warning; the batch's other lessons still
    // publish. Never normalize — segmenting ' | ' vs '|' is a
    // semantic call the writer cannot make.
    if !hkask_memory::is_canonical_entity_key(entity) {
        tracing::warn!(
            target: "hkask.mcp.curator.distillation",
            entity,
            attribute,
            "Skipping lesson with a non-canonical entity key — keys are lowercase \
             [a-z0-9:_-] (no spaces, pipes, or uppercase); never concatenate \
             category and slug with ' | '. See \
             kask/docs/architecture/memory-system-specification.md §3"
        );
        return Ok(None);
    }
    let Some(declared_mutable_state) = candidate.mutable_state else {
        tracing::warn!(
            target: "hkask.mcp.curator.distillation",
            entity,
            attribute,
            "Skipping lesson without the required mutable_state classification"
        );
        return Ok(None);
    };
    let mutable_state = declared_mutable_state || has_mutable_state_markers(candidate);
    let evidence: Vec<String> = candidate
        .evidence
        .iter()
        .take(MAX_EVIDENCE_IDS)
        .cloned()
        .collect();
    let mut effective_provenance = inference_provenance;
    let mut evidence_text = String::new();
    // Inherit content tags from the cited source rows: no model call, and
    // no claim beyond what those rows actually carry. Terms are deduped and
    // capped at the shared content-tag bound. Structural-only sources
    // contribute nothing.
    let mut evidence_terms: Vec<String> = Vec::new();
    for id in &evidence {
        let parsed = match id.parse::<hkask_storage::HMemId>() {
            Ok(parsed) => parsed,
            Err(error) => {
                tracing::warn!(
                    target: "hkask.mcp.curator.distillation",
                    evidence_id = %id,
                    %error,
                    "Lesson cites malformed evidence h_mem id — skipping lesson"
                );
                return Ok(None);
            }
        };
        let Some(source) = batch.iter().copied().find(|turn| turn.id == parsed) else {
            tracing::warn!(
                target: "hkask.mcp.curator.distillation",
                evidence_id = %id,
                "Lesson cites evidence h_mem outside the distilled batch — skipping lesson"
            );
            return Ok(None);
        };
        if source.inference_provenance == hkask_types::InferenceProvenance::PrivateInference {
            effective_provenance = hkask_types::InferenceProvenance::PrivateInference;
        }
        if let Some(source_ontology) = &source.ontology {
            for term in &source_ontology.candidate_terms {
                if evidence_terms.len() >= crate::tools_write::MAX_CONTENT_TAG_TERMS {
                    break;
                }
                if !evidence_terms.contains(term) {
                    evidence_terms.push(term.clone());
                }
            }
        }
        if let Some(passage) = hkask_memory::semantic_passage_for_h_mem(source) {
            evidence_text.push_str(&passage);
        } else if let Some(raw) = source.value.as_str() {
            evidence_text.push_str(raw);
        }
        evidence_text.push('\n');
    }
    if mutable_state {
        let Some(provenance) = candidate.state_provenance.as_ref() else {
            tracing::warn!(
                target: "hkask.mcp.curator.distillation",
                entity,
                attribute,
                "Skipping mutable-state lesson without source locator and version/date provenance"
            );
            return Ok(None);
        };
        let source_locator = provenance.source_locator.trim();
        let version_or_date = provenance.version_or_date.trim();
        let evidence_lower = evidence_text.to_lowercase();
        if source_locator.is_empty()
            || version_or_date.is_empty()
            || !evidence_lower.contains(&source_locator.to_lowercase())
            || !evidence_lower.contains(&version_or_date.to_lowercase())
        {
            tracing::warn!(
                target: "hkask.mcp.curator.distillation",
                entity,
                attribute,
                "Skipping mutable-state lesson whose provenance is absent from cited evidence"
            );
            return Ok(None);
        }
    }
    let text = truncate_chars(text, MAX_TEXT_CHARS);
    // Exact-match dedup guard (therapy 2026-10-08, F001): a lesson with the
    // same entity+attribute+text already in the store is the same lesson —
    // re-extraction from another thread or a later pass over this one must
    // not publish it again (measured: decision-gating written 3x identical,
    // 11 exact-duplicate values across >=25 entity+attribute pairs).
    // Near-duplicate formulations stay out of scope by design — no global
    // semantic-similarity threshold here; therapy condenses those.
    let already_distilled = memory
        .h_mems_by_entity(entity)?
        .into_iter()
        .any(|existing| {
            existing.attribute == attribute
                && (effective_provenance == hkask_types::InferenceProvenance::PrivateInference
                    || existing.inference_provenance
                        != hkask_types::InferenceProvenance::PrivateInference)
                && existing
                    .value
                    .get("text")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|existing_text| existing_text == text)
        });
    if already_distilled {
        tracing::debug!(
            target: "hkask.mcp.curator.distillation",
            entity,
            attribute,
            "Skipping duplicate lesson — identical entity+attribute+text already stored"
        );
        return Ok(None);
    }
    let recall_text = if mutable_state {
        let Some(provenance) = candidate.state_provenance.as_ref() else {
            return Ok(None);
        };
        format!(
            "{text} [mutable state; source: {}; version/date: {}]",
            provenance.source_locator.trim(),
            provenance.version_or_date.trim()
        )
    } else {
        text.clone()
    };
    let value = serde_json::json!({
        "text": text,
        "recall_text": recall_text,
        "evidence": evidence,
        "source_thread": thread_id,
        "mutable_state": mutable_state,
        "state_provenance": candidate.state_provenance.as_ref(),
    });
    // Write invariant 7: tagged as written — a distilled assertion (state
    // axis) sourced from the thread it distilled. Candidate terms are
    // inherited from the cited evidence, never invented: structural-only
    // sources stay structural-only.
    let mut ontology = hkask_types::HMemOntology::state(
        hkask_bridge_ontology::sepio::ASSERTION,
        Vec::new(),
        format!("curator-mcp:distillation:{thread_id}"),
    );
    if !evidence_terms.is_empty() {
        ontology.merge_tag_judgments(&evidence_terms, None);
    }
    let h_mem = HMem::new(entity, attribute, value, webid)
        .with_confidence(hkask_types::Confidence::neutral())
        .with_visibility(hkask_types::Visibility::Shared)
        // FR-4 (D-2): the batch-derived mark folded with cited chunk provenance.
        .with_inference_provenance(effective_provenance)
        .with_ontology(ontology);
    let Some(recall_text) = hkask_memory::semantic_passage_for_h_mem(&h_mem) else {
        tracing::warn!(
            target: "hkask.mcp.curator.distillation",
            entity,
            attribute,
            "Skipping lesson with no canonical semantic passage"
        );
        return Ok(None);
    };
    Ok(Some(PreparedLesson {
        h_mem,
        entity: entity.to_string(),
        attribute: attribute.to_string(),
        text,
        recall_text,
    }))
}

/// Truncate on a character boundary — byte slicing at a fixed index can
/// split a multi-byte character and panic.
pub(super) fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let boundary = text
        .char_indices()
        .map(|(index, _)| index)
        .nth(max)
        .unwrap_or(text.len());
    format!("{}…", &text[..boundary])
}

pub(super) fn build_distillation_prompt(
    thread_id: &str,
    turns: &[&HMem],
    prior_lessons: &[(String, String, String)],
) -> String {
    let start = turns.len().saturating_sub(MAX_TURNS_PER_PROMPT);
    let mut turns_json = Vec::new();
    for turn in &turns[start..] {
        // Chunk rows are plain strings — the cleaned passage with
        // `user:` / `assistant:` role prefixes inline. The value IS the
        // content; there is no envelope to parse (the pre-2026-09-04
        // JSON-envelope rows were retired with the single-copy ruling —
        // no backward compatibility requirement, operator ruling
        // 2026-09-04).
        turns_json.push(serde_json::json!({
            "h_mem_id": turn.id.to_string(),
            "text": truncate_chars(turn.value.as_str().unwrap_or(""), MAX_TURN_CHARS),
        }));
    }
    // Cross-batch dedup context: without it, each batch independently
    // rediscovers the same durable fact under a fresh entity slug — the
    // 2026-09-09 audit measured 239 same-thread near-duplicate pairs and
    // slug drift (the same lesson under lisp-eval-sandbox,
    // lisp-interpreter-string-contains, and lisp-string-contains), so
    // nothing aggregated and recall returned copies.
    let prior_section = if prior_lessons.is_empty() {
        String::new()
    } else {
        let listed: Vec<String> = prior_lessons
            .iter()
            .map(|(entity, attribute, text)| {
                format!(
                    "- {entity} | {attribute}: {}",
                    truncate_chars(text, PRIOR_LESSON_TEXT_CHARS)
                )
            })
            .collect();
        format!(
            "\nLessons already extracted from earlier batches of this thread:\n{}\n\
             Do NOT re-extract these. If a passage extends one of them, reuse its \
             exact entity slug so the lessons aggregate. The ` | ` between entity \
             and attribute in this list is a display separator, not part of either key.\n",
            listed.join("\n")
        )
    };
    format!(
        "You are distilling a finished conversation thread into durable lessons \
         for a long-lived memory system.\n\
         Thread: {thread_id}\n\
         Passages (oldest first):\n{turns}\n{prior_section}\n\
         Extract 0-{MAX_LESSONS_PER_THREAD} durable, generalizable lessons — \
         decisions, invariants, user preferences, and repeated verified failure \
         patterns a future session should know. Not task narration or transient \
         detail. Before minting a new entity/attribute key, compare the listed \
         prior lessons and reuse an exact matching key when available.\n\n\
         Do not publish current implementation descriptions, defect status, tool \
         counts, or configuration as timeless lessons. A mutable-state claim is \
         admissible only when the passages provide both a source locator and a \
         commit, version, or verification date. Mark it mutable_state=true and \
         carry those values in state_provenance; otherwise omit it. Durable \
         lessons use mutable_state=false and state_provenance=null. Each lesson \
         must cite at least one passage UUID from the h_mem_id values above as evidence. Evidence array values are BARE UUID strings only — never include the `h_mem_id:` key or any other prefix.\n\n\
         Return ONLY a JSON array, no prose, no code fences:\n\
         [{{\"entity\": \"<short-stable-subject-slug — lowercase [a-z0-9-]: no spaces, no pipes, no uppercase>\", \
         \"attribute\": \"<what-is-remembered — the same canonical slug form>\", \
         \"text\": \"<the lesson, one or two sentences>\", \
         \"evidence\": [\"<h_mem_id>\"], \
         \"mutable_state\": false, \"state_provenance\": null}}]\n\n\
         The entity and attribute keys are lowercase hyphenated slugs — never \
         concatenate a category and a slug with ' | '.\n\n\
         Mutable state_provenance shape: {{\"source_locator\": \"<file, URL, or tool record>\", \
         \"version_or_date\": \"<commit, version, or ISO date>\"}}. \
         Return [] if nothing durable.",
        turns = serde_json::to_string_pretty(&turns_json).unwrap_or_else(|error| {
            tracing::warn!(
                thread_id = %thread_id,
                error = %error,
                "failed to serialize distillation turns; falling back to empty array"
            );
            "[]".to_string()
        }),
    )
}
