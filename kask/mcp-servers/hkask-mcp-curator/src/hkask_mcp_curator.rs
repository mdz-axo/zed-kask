#![cfg_attr(not(test), forbid(unsafe_code))]
// Test builds allow `unsafe` for the one-shot `env::set_var` in the
// tool-behavior harness (HKASK_EMBEDDING_MODEL — the semantic paths
// resolve it as an Option since the model_constants refactor). Production
// still forbids unsafe outright. Same pattern as hkask-mcp-media,
// hkask-inference, hkask-keystore.
#![warn(clippy::let_underscore_future)]
// `tokio` is in [dependencies] for the bin target's `#[tokio::main]`; the lib
// itself does not use it, so the unused_crate_dependencies lint fires on the
// lib target. This is the legitimate bin-needs-dep case.
#![allow(unused_crate_dependencies)]
//! hkask-mcp-curator — Curator MCP server library.
//!
//! Exposes Regulation history, memory search, and per-store liveness as MCP tools. Live metacognition health belongs
//! to the single built-in `curator_status` AgentTool; do not mirror it
//! in this child process or reconstruct its reading from event history.

pub(crate) mod backfill;
pub(crate) mod condensation;
pub(crate) mod db;
pub(crate) mod distillation;
pub(crate) mod forgetting;
pub(crate) mod ontology;
pub(crate) mod thread_turns;
mod tools_write;
pub mod types;

pub use db::{CuratorDb, CuratorStores};

use hkask_mcp_server::server::{
    McpToolError, execute_tool, map_infra_error, map_memory_store_error,
};
use hkask_types::event::{CyclePhase, RegulationRecord, RegulationSink, Span, SpanNamespace};
use hkask_types::regulation::RegulationSpan;
use rmcp::{handler::server::wrapper::Parameters, tool, tool_router};
use serde_json::json;
use std::sync::Arc;

use types::*;

const SERVER_NAME: &str = "hkask-mcp-curator";

/// `curator_memory_recall`'s default and largest result bound. Turn storage
/// is stamped with one process value per chunk, so an axis recall can match
/// every stored turn; the bound keeps one call from returning them all.
const RECALL_DEFAULT_LIMIT: usize = 100;
const RECALL_MAX_LIMIT: usize = 500;

/// The most events one `curator_algedonic_log` call returns.
const ALGEDONIC_LOG_LIMIT: u64 = 500;

/// Cap on fragments one entity may contribute to semantic recall. A thread
/// entity holds one h_mem per turn; without a cap a single chatty thread
/// floods the whole result set and every other entity vanishes from recall.
const MAX_FRAGMENTS_PER_ENTITY: usize = 2;

/// A semantic-recall failure, structured by kind. Callers fall back to
/// exact-entity lookup and surface the Display message in the result's
/// `note` so the operator can tell "semantic recall broken" from "no
/// matching memories" (the `unwrap_or(0)` trap).
#[derive(Debug, thiserror::Error)]
enum SemanticRecallError {
    #[error("curator memory unavailable: {source}")]
    MemoryUnavailable {
        #[source]
        source: McpToolError,
    },
    #[error("embedding the recall query failed: {source}")]
    Embed {
        #[source]
        source: hkask_types::EmbeddingGenerationError,
    },
    #[error("embedding model returned no vector for the recall query")]
    NoVector,
    #[error("semantic search over curator memory failed: {source}")]
    Search {
        #[source]
        source: hkask_memory::MemoryStoreError,
    },
    #[error(
        "no embedding model configured — set kask.models.embedding_model (injected as HKASK_EMBEDDING_MODEL); kask never falls back to a hidden code constant"
    )]
    EmbeddingNotConfigured,
    /// zed-kask: D100's named follow-up (operator-approved 2026-11-06) — the
    /// private-call degrade: no private embedding model is configured, so
    /// the semantic leg is SKIPPED for private call contexts (the exact and
    /// keyword legs serve the call); the query never widens to the
    /// configured cloud embedder.
    #[error(
        "private call context: no private embedding model configured — set kask.private_inference.embedding_model (injected as HKASK_PRIVATE_EMBEDDING_MODEL); the semantic leg is skipped for private contexts and the query never widens to the configured cloud embedder"
    )]
    PrivateEmbeddingNotConfigured,
}

/// Semantic-recall outcome: the resolved `(h_mem, distance)` fragments
/// plus the number of KNN hits that failed to resolve to a matching h_mem —
/// the store errored, or the hit's entity or named passage is orphaned.
/// Zero fragments with failures > 0 means recall degraded, not an empty
/// store; callers surface the failure count so the two cannot be confused.
struct SemanticRecall {
    /// `(store index, h_mem, distance)` — the index names the store the
    /// row came from so the caller can refresh exactly the rows it returns.
    fragments: Vec<(usize, hkask_storage::HMem, f64)>,
    resolution_failures: usize,
    /// KNN hits excluded because their stored model matches neither the
    /// query's requested nor its provider-confirmed actual model — surfaced
    /// in tool responses so an embedding-model migration window reads as
    /// degradation, never as an empty store.
    excluded_model_mismatch: usize,
    /// M5 (FR-4 read side, falsifier (b)): h_mems excluded because they
    /// carry the private-inference mark and the current call's context
    /// is public — surfaced by every consumer, never silently dropped
    /// (zero fragments with exclusions reads as filtered, not empty).
    excluded_private: usize,
}

/// The semantic leg projected into the shape both recall-facing tools
/// share: the bounded, serialized fragments plus every count a caller must
/// surface so a partial or empty result reads as degraded or filtered,
/// never as an empty store.
struct SemanticRecallProjection {
    fragments: Vec<serde_json::Value>,
    count: usize,
    note: Option<String>,
    excluded_private: usize,
    excluded_model_mismatch: usize,
}

/// One recall outcome for `curator_semantic_search` and `curator_consult`.
///
/// The two tools keep different response envelopes (a `results` list with
/// `mode`, versus a `fragments` object with `h_mems`), but the work behind
/// them is one path: semantic recall when the embedding leg is available,
/// the exact-entity leg when it is not. Sharing the branch here keeps the
/// degradation and fallback semantics from drifting between the two.
enum RecallOutcome {
    Semantic(SemanticRecallProjection),
    EntityExact(serde_json::Value),
}

/// M5 (FR-4 read side): whether the current call's provenance admits
/// the row — private-marked rows flow ONLY in private call contexts
/// (the `_meta` mark the parent sets; absent reads public, fail-closed
/// for recall). The ONE predicate every fragment-emitting site shares;
/// each site surfaces its own exclusion count.
pub(crate) fn call_admits(h_mem: &hkask_storage::HMem) -> bool {
    hkask_mcp_server::current_call_provenance()
        == hkask_types::InferenceProvenance::PrivateInference
        || h_mem.inference_provenance != hkask_types::InferenceProvenance::PrivateInference
}

/// Row admission for maintenance calls: a private call context may maintain
/// both stores, while a public context must not see private-marked rows.
/// This is the bulk-maintenance form of the same provenance rule as
/// [`call_admits`].
pub(crate) fn maintenance_admission() -> hkask_memory::RowAdmission {
    if hkask_mcp_server::current_call_provenance()
        == hkask_types::InferenceProvenance::PrivateInference
    {
        hkask_memory::RowAdmission::All
    } else {
        hkask_memory::RowAdmission::PublicOnly
    }
}

fn join_provenance(
    a: hkask_types::InferenceProvenance,
    b: hkask_types::InferenceProvenance,
) -> hkask_types::InferenceProvenance {
    if a == hkask_types::InferenceProvenance::PrivateInference
        || b == hkask_types::InferenceProvenance::PrivateInference
    {
        hkask_types::InferenceProvenance::PrivateInference
    } else {
        hkask_types::InferenceProvenance::PublicProvider
    }
}

fn record_admitted(record: &RegulationRecord) -> bool {
    if hkask_mcp_server::current_call_provenance()
        == hkask_types::InferenceProvenance::PrivateInference
    {
        return true;
    }
    record.visibility != hkask_types::InferenceProvenance::PrivateInference.as_str()
        && record
            .observation
            .get("inference_provenance")
            .and_then(serde_json::Value::as_str)
            != Some(hkask_types::InferenceProvenance::PrivateInference.as_str())
}

/// zed-kask: D100 (operator-approved 2026-11-06) — the provenance-routed
/// model decision, the ONE home every private-leg model selection at the
/// child resolves through: the query-embed sites AND (Phase 2, 2026-11-06)
/// the write-side passage-embed sites. A private provenance takes the
/// private leg's LOCAL model or the surfaced degrade/error; a public
/// provenance takes the configured model or its surfaced error. The model
/// string IS the routing signal (the stored-vector model-string gate's
/// discipline): a private query vector lands in the local model's space,
/// so the KNN gate excludes every cloud-model row and surfaces
/// `model_mismatch_excluded` — the bridge's recorded posture ("the public
/// store's KNN leg is unreachable from private contexts by construction"),
/// made true at the child. The private leg never widens to the configured
/// cloud embedder.
fn routed_model_for_provenance(
    provenance: hkask_types::InferenceProvenance,
    private_model: Option<String>,
    configured_model: Option<String>,
) -> Result<String, SemanticRecallError> {
    match provenance {
        hkask_types::InferenceProvenance::PrivateInference => {
            private_model.ok_or(SemanticRecallError::PrivateEmbeddingNotConfigured)
        }
        _ => configured_model.ok_or(SemanticRecallError::EmbeddingNotConfigured),
    }
}

/// The rows the call's provenance admits, and how many it excluded — the
/// one filter every row-returning read shares, so each surfaces its count.
fn admitted(h_mems: Vec<hkask_storage::HMem>) -> (Vec<hkask_storage::HMem>, usize) {
    let total = h_mems.len();
    let kept: Vec<_> = h_mems.into_iter().filter(call_admits).collect();
    let excluded = total - kept.len();
    (kept, excluded)
}

/// The start of a lookback window, or `invalid_argument` when the amount
/// does not fit a calendar offset. `delta` is `None` when the unit
/// conversion itself overflowed.
fn lookback_start(
    field: &str,
    delta: Option<chrono::Duration>,
) -> Result<chrono::DateTime<chrono::Utc>, McpToolError> {
    delta
        .and_then(|delta| chrono::Utc::now().checked_sub_signed(delta))
        .ok_or_else(|| {
            McpToolError::invalid_argument(format!("{field} is too large to be a lookback window"))
        })
}

/// Parse a `since` argument: RFC 3339, or a bare `YYYY-MM-DD` read as
/// 00:00:00 UTC. Anything else is the caller's error, not a silent now().
fn parse_since(raw: &str) -> Result<chrono::DateTime<chrono::Utc>, McpToolError> {
    if let Ok(ts) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Ok(ts.with_timezone(&chrono::Utc));
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return date
            .and_hms_opt(0, 0, 0)
            .map(|naive| naive.and_utc())
            .ok_or_else(|| McpToolError::invalid_argument("since is out of range"));
    }
    Err(McpToolError::invalid_argument(format!(
        "since must be RFC 3339 or YYYY-MM-DD, got {raw:?}"
    )))
}

/// A confidence argument must be a probability; the store would otherwise
/// clamp an out-of-range value silently.
fn checked_confidence(field: &str, value: f64) -> Result<hkask_types::Confidence, McpToolError> {
    if value.is_finite() && (0.0..=1.0).contains(&value) {
        Ok(hkask_types::Confidence::new(value))
    } else {
        Err(McpToolError::invalid_argument(format!(
            "{field} must be between 0.0 and 1.0, got {value}"
        )))
    }
}

/// A free-text argument that must carry text.
fn require_text(field: &str, value: &str) -> Result<(), McpToolError> {
    if value.trim().is_empty() {
        Err(McpToolError::invalid_argument(format!(
            "{field} must not be empty"
        )))
    } else {
        Ok(())
    }
}

/// An unset embedding-model setting is absent state with a named remedy:
/// one kind at every site that needs the model (the write paths, federated
/// search, the model-mismatch sweep).
fn model_not_configured(context: &str, reason: &SemanticRecallError) -> McpToolError {
    McpToolError::failed_precondition(format!("{context}: {reason}"))
}

/// Classify an embedding failure under the canonical error contract: a
/// missing provider or credential is configuration to fix, a dropped
/// connection or a retryable status is transient, the rest is a fault.
pub(crate) fn embed_error(
    error: &hkask_types::EmbeddingGenerationError,
    context: &str,
) -> McpToolError {
    use hkask_types::EmbeddingGenerationError as E;
    let message = format!("{context}: {error}");
    match error {
        E::NotConfigured(_) => McpToolError::permission_denied(message),
        E::Connection(_) | E::Api(408 | 429 | 500..=599, _) => McpToolError::unavailable(message),
        E::InvalidRequest(_)
        | E::Api(..)
        | E::Json(_)
        | E::EmptyResponse
        | E::DimensionMismatch { .. } => McpToolError::internal(message),
    }
}

fn degradation_note(
    resolution_failures: usize,
    excluded_model_mismatch: usize,
    yielded: usize,
) -> Option<String> {
    let mut notes = Vec::new();
    if resolution_failures > 0 {
        notes.push(resolution_failure_note(resolution_failures, yielded));
    }
    if excluded_model_mismatch > 0 {
        notes.push(model_mismatch_note(excluded_model_mismatch));
    }
    (!notes.is_empty()).then(|| notes.join("; "))
}

/// Resolve an existing `HMem` by ID across the provenance-admitted store(s):
/// a `PrivateInference` call checks `curator-private.db` (when configured)
/// before `curator.db`; a `PublicProvider` call checks `curator.db` only and
/// enforces `call_admits` via `fetch_existing_h_mem`.
fn fetch_existing_h_mem_routed(
    db: &CuratorDb,
    field_name: &str,
    raw_id: &str,
    not_found_message: String,
    fetch_error_ctx: &str,
) -> Result<
    (
        Arc<hkask_memory::MemoryStore>,
        hkask_storage::HMemId,
        hkask_storage::HMem,
    ),
    McpToolError,
> {
    let id = raw_id.parse::<hkask_storage::HMemId>().map_err(|e| {
        McpToolError::invalid_argument(format!("Invalid {field_name} '{raw_id}': {e}"))
    })?;
    if hkask_mcp_server::current_call_provenance()
        == hkask_types::InferenceProvenance::PrivateInference
    {
        if let Some(private_memory) = db.private_memory()? {
            if let Some(h_mem) = private_memory
                .get_by_id(&id)
                .map_err(|e| map_memory_store_error(e, fetch_error_ctx))?
            {
                return Ok((private_memory, id, h_mem));
            }
        }
    }
    let public_memory = db.memory()?;
    let (id, h_mem) = fetch_existing_h_mem(
        &public_memory,
        field_name,
        raw_id,
        not_found_message,
        fetch_error_ctx,
    )?;
    Ok((public_memory, id, h_mem))
}

fn read_memories_for_call(
    db: &CuratorDb,
) -> Result<Vec<Arc<hkask_memory::MemoryStore>>, McpToolError> {
    let mut stores = Vec::with_capacity(2);
    if hkask_mcp_server::current_call_provenance()
        == hkask_types::InferenceProvenance::PrivateInference
    {
        if let Some(private_memory) = db.private_memory()? {
            stores.push(private_memory);
        }
    }
    let public_memory = db.memory()?;
    if !stores
        .iter()
        .any(|existing| Arc::ptr_eq(existing, &public_memory))
    {
        stores.push(public_memory);
    }
    Ok(stores)
}
fn fetch_existing_h_mem(
    memory: &hkask_memory::MemoryStore,
    field_name: &str,
    raw_id: &str,
    not_found_message: String,
    fetch_error_ctx: &str,
) -> Result<(hkask_storage::HMemId, hkask_storage::HMem), McpToolError> {
    let id = raw_id.parse::<hkask_storage::HMemId>().map_err(|e| {
        McpToolError::invalid_argument(format!("Invalid {field_name} '{raw_id}': {e}"))
    })?;
    let h_mem = memory
        .get_by_id(&id)
        .map_err(|e| map_memory_store_error(e, fetch_error_ctx))?
        .ok_or_else(|| McpToolError::not_found(not_found_message))?;
    // M5 mutation-surface extension (operator ruling 2026-11-07, dual-axis
    // review Q2): the provenance partition covers the direct-ID surface,
    // not just the recall legs — a public call context naming a
    // private-marked row is refused at the boundary (least privilege: an
    // ID the caller can name is not an access grant), never an existence
    // oracle with read/write/delete power. A private context flows
    // unchanged.
    if !call_admits(&h_mem) {
        return Err(McpToolError::permission_denied(
            "the named h_mem is private-marked and this call context is public — the \
             provenance boundary refuses the direct-ID access (recall legs filter with \
             surfaced excluded_private_rows; the mutation surface refuses typed)"
                .to_string(),
        ));
    }
    Ok((id, h_mem))
}

/// Note naming the KNN hits that failed h_mem resolution, shared by every
/// semantic call site so the wording stays identical. `yielded` is the
/// fragment count that DID resolve; when it is zero the note must say the
/// empty result is a resolution failure, not an empty store.
fn resolution_failure_note(failures: usize, yielded: usize) -> String {
    if yielded == 0 {
        format!("{failures} semantic hits failed h_mem resolution — recall degraded, not empty")
    } else {
        format!("{failures} semantic hits failed h_mem resolution — recall degraded")
    }
}

fn model_mismatch_note(excluded: usize) -> String {
    format!(
        "{excluded} stored embeddings were excluded from KNN because they were embedded \
         under a different model — re-embed pending, not an empty store"
    )
}

/// Serialize one h_mem as its recall wire fragment — the six fields every
/// recall surface shares. Site extras (distance, ontology) are
/// appended by the caller; each is last in its literal, so insertion keeps
/// the field order (serde_json preserve_order).
fn h_mem_fragment(t: &hkask_storage::HMem) -> serde_json::Value {
    json!({
        "id": t.id.to_string(),
        "entity": t.entity, "attribute": t.attribute,
        "value": t.value, "confidence": t.confidence,
        "provenance": t.provenance.as_str(),
    })
}

/// A semantic hit: the h_mem fragment plus its KNN distance.
fn h_mem_with_distance(t: &hkask_storage::HMem, distance: &f64) -> serde_json::Value {
    let mut fragment = h_mem_fragment(t);
    fragment["distance"] = json!(distance);
    fragment
}

/// One exact-entity recall leg: run `query` (an UNTOUCHED store read) and
/// return the leg as one JSON object — hits under count/h_mems, at most
/// `take` of them, with `total` and `limit_reached` saying what the bound
/// cut. Only the rows returned count as recalled: their decay clocks are
/// reset here, after the provenance filter and the bound, so a row the
/// call may not see, or did not receive, is not refreshed by it. A store
/// error is the call's typed error, never a field inside a success.
/// `fallback_reason` names the semantic-recall degradation so the exact
/// fallback reads as degraded, not as matches.
fn exact_recall_leg(
    memories: &[Arc<hkask_memory::MemoryStore>],
    query: impl Fn(
        &hkask_memory::MemoryStore,
    ) -> Result<Vec<hkask_storage::HMem>, hkask_memory::MemoryStoreError>,
    take: usize,
    fallback_reason: Option<&str>,
) -> Result<serde_json::Value, McpToolError> {
    let mut combined: Vec<(usize, hkask_storage::HMem)> = Vec::new();
    let mut excluded_private = 0usize;
    let mut seen_ids = std::collections::HashSet::new();
    for (store_idx, memory) in memories.iter().enumerate() {
        let rows = query(memory).map_err(|e| map_memory_store_error(e, "Entity recall failed"))?;
        let (rows, excluded) = admitted(rows);
        excluded_private += excluded;
        for row in rows {
            if seen_ids.insert(row.id) {
                combined.push((store_idx, row));
            }
        }
    }
    combined.sort_by_key(|(_, row)| std::cmp::Reverse(row.observed_at));
    let total = combined.len();
    let hits = combined.iter().take(take).collect::<Vec<_>>();
    for (store_idx, hit) in &hits {
        if let Err(error) = memories[*store_idx].touch_recall(&hit.id) {
            tracing::warn!(
                target: "hkask.mcp.curator",
                %error,
                h_mem_id = %hit.id,
                "Failed to reset the decay clock of a recalled h_mem"
            );
        }
    }
    let serialized: Vec<serde_json::Value> = hits
        .into_iter()
        .map(|(_, row)| h_mem_fragment(row))
        .collect();
    let mut leg = json!({});
    leg["count"] = json!(serialized.len());
    leg["total"] = json!(total);
    leg["limit_reached"] = json!(total > take);
    if excluded_private > 0 {
        leg["excluded_private_rows"] = json!(excluded_private);
    }
    if let Some(reason) = fallback_reason {
        leg["mode"] = json!("entity_exact");
        leg["note"] = json!(format!(
            "semantic recall unavailable — fell back to exact-entity lookup: {reason}"
        ));
    }
    leg["h_mems"] = json!(serialized);
    Ok(leg)
}

/// Strip the derived keys the insert path adds (`recall_text`, `_note`,
/// `evidence` — the citation the insert path stores with the value, CU-21)
/// before comparing a new value against a stored one — the write-path
/// contradiction check compares payloads, not storage decorations. A value
/// that is not an object and has no text of its own is stored wrapped as
/// `{"value": ...}` (by the store, or by the note path below), so the wrapper
/// compares as the value it holds. A same-value re-assertion on a different
/// citation stays a re-affirmation, not a contradiction: each row keeps
/// its own citation and recall dedupes.
fn comparable_payload(value: &serde_json::Value) -> serde_json::Value {
    let mut value = value.clone();
    if let Some(object) = value.as_object_mut() {
        object.remove("recall_text");
        object.remove("_note");
        object.remove("evidence");
        object.remove("valid_from");
        object.remove("valid_to");
        if object.len() == 1 {
            if let Some(inner) = object.remove("value") {
                return inner;
            }
        }
    }
    value
}

/// The editor's consolidation floor — the confidence at or below which the
/// next consolidation pass deletes the row. Reached through
/// `HKASK_MEMORY_CONFIDENCE_FLOOR` (emitted by kask_bridge from
/// `kask.memory.confidence_floor`, allowlisted in `mcp_servers.rs`); unset
/// or malformed, the documented default applies — the editor's own default.
/// CU-31 (b): the write tools say so in the response when a write lands at
/// or below it. Named for what it is — memory retention — so it cannot be
/// conflated with the regulation `ConsolidationCandidates` sensor threshold
/// (0.1), which only counts near-deletion candidates.
const DEFAULT_MEMORY_RETENTION_FLOOR: f64 = 0.3;

fn consolidation_floor() -> f64 {
    match std::env::var("HKASK_MEMORY_CONFIDENCE_FLOOR") {
        Ok(raw) => match raw.trim().parse::<f64>() {
            Ok(value) if (0.0..=1.0).contains(&value) => value,
            _ => {
                tracing::warn!(
                    target: "hkask.mcp.curator",
                    env = "HKASK_MEMORY_CONFIDENCE_FLOOR",
                    value = %raw,
                    "Malformed consolidation floor — must be a number in 0.0-1.0; using the default 0.3"
                );
                DEFAULT_MEMORY_RETENTION_FLOOR
            }
        },
        Err(_) => DEFAULT_MEMORY_RETENTION_FLOOR,
    }
}

/// CU-25: requested and terminal archive records per deliberate curation
/// action. The Regulation archive is the audit surface `reg_query` reads; the
/// server's curation spans were log lines only, so a reg.curation query
/// returned 0 events while the server curated all day. The records are NOT
/// memories: nothing is written to the memory store about a deletion, so
/// nothing can be recalled, embedded, decayed or re-forgotten (operator ruling
/// 2026-11-14) — the archive answers "what did the server do to the store?",
/// never "what should I recall?". Only deliberate tool actions are recorded;
/// the mechanical nightly forgetting pass stays a log line. A failed request
/// audit blocks deletion; a mutation error or failed terminal audit surfaces
/// an uncertain outcome rather than false success. The return value lets destructive tools
/// disclose the audit outcome independently of the memory mutation.
fn persist_curation_record(
    stores: &crate::db::CuratorStores,
    webid: &hkask_types::WebID,
    operation: &str,
    mut observation: serde_json::Value,
    provenance: hkask_types::InferenceProvenance,
) -> bool {
    let Some(archive) = &stores.regulation_store else {
        tracing::warn!(
            target: "hkask.mcp.curator",
            operation,
            "the curation record was not persisted: the Regulation archive is not open"
        );
        return false;
    };
    let Some(namespace) = SpanNamespace::new("reg.curation") else {
        tracing::warn!(
            target: "hkask.mcp.curator",
            operation,
            "reg.curation namespace is not registered — the curation record was not persisted"
        );
        return false;
    };
    if provenance == hkask_types::InferenceProvenance::PrivateInference {
        if let Some(obj) = observation.as_object_mut() {
            obj.insert(
                "inference_provenance".to_string(),
                json!(provenance.as_str()),
            );
        }
    }
    let mut event = RegulationRecord::new(
        *webid,
        Span::new(namespace, operation),
        CyclePhase::Act,
        observation,
        0,
    );
    if provenance == hkask_types::InferenceProvenance::PrivateInference {
        event.visibility = provenance.as_str().to_string();
    }
    match archive.persist(&event) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.curator",
                %error,
                operation,
                "Failed to persist the curation record to the Regulation archive"
            );
            false
        }
    }
}

/// One human-readable cause line per staleness reason — the reasons are
/// structured in `forgetting` and serialized into the sweep response here.
fn citation_reason_note(reason: &forgetting::CitationStalenessReason) -> String {
    match reason {
        forgetting::CitationStalenessReason::MissingFile { path } => {
            format!("missing file: {path}")
        }
        forgetting::CitationStalenessReason::LineOutOfBounds {
            path,
            cited_line,
            actual_lines,
        } => format!(
            "line out of bounds: {path}:{cited_line} exceeds the live file's {actual_lines} lines"
        ),
        forgetting::CitationStalenessReason::MissingDivergenceSeam { seam_id } => {
            format!("divergence seam {seam_id} absent from DIVERGENCE.md")
        }
    }
}

hkask_mcp_server::mcp_server!(
    pub struct CuratorServer {
        /// Self-healing handle over the curator's sovereign `curator.db`.
        /// Both stores are read through it on every tool call so a
        /// mid-process heal takes effect without a server restart.
        db: Arc<CuratorDb>,
        /// Inference port for semantic memory recall — embeds recall queries
        /// through the zed IPC bridge (`HKASK_INFERENCE_SOCKET`), the same
        /// routing every other kask MCP server uses. Without it, the
        /// "semantic" tools degrade to exact-entity lookup, which never
        /// matches a natural-language question.
        inference_port: Arc<dyn hkask_types::InferencePort>,
    } = crate::ontology::annotate;
);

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
            let memories = read_memories_for_call(&self.db)?;
            let mut rows = Vec::new();
            for memory in &memories {
                let fetched = match req.skill.as_deref() {
                    Some(skill) => memory.h_mems_by_entity(&format!("skill_use_issue:{skill}")),
                    None => memory.h_mems_by_entity_prefix("skill_use_issue:"),
                }
                .map_err(|e| map_memory_store_error(e, "Listing skill-use issues failed"))?;
                rows.extend(fetched);
            }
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

impl CuratorServer {
    pub fn tool_router() -> rmcp::handler::server::router::tool::ToolRouter<Self> {
        Self::read_router() + Self::write_router()
    }
}

#[rmcp::tool_handler(router = Self::tool_router())]
impl rmcp::ServerHandler for CuratorServer {}

// ── Server startup ─────────────────────────────────────────────────────

/// The curator server's embedding model: the env-resolved model when
/// configured, else `None`. `None` is NOT a fallback to a hidden constant
/// (the operator's no-hidden-models spec) — the semantic paths degrade
/// VISIBLY: `curator_semantic_search` returns a typed
/// `EmbeddingNotConfigured` error naming the setting, and the insert
/// paths fail with `failed_precondition` + warn (the embed-at-publish
/// contract, therapy 2026-10-08 — no row lands without its embedding).
/// The 2026-09-04 regression this previously guarded against was the
/// degradation firing under default settings; the ratified fix is to
/// surface it (the operator sets `kask.models.embedding_model`), not to
/// hide a constant model behind it.
pub(crate) fn curator_embedding_model() -> Option<String> {
    hkask_inference::model_constants::embedding_model()
}

async fn semantic_embedding(
    inference_port: &dyn hkask_types::InferencePort,
    text: &str,
    provenance: hkask_types::InferenceProvenance,
) -> Result<(Vec<f32>, String), McpToolError> {
    // zed-kask: D100 Phase 2 (operator direction 2026-11-06) — the passage
    // embed routes by the ROW's provenance: a private-marked row's passage
    // embeds through the private leg's LOCAL model only (the model string
    // is the routing signal — the stored-vector model-string gate's
    // discipline, so the vector joins the private-call KNN space); a public
    // row keeps the configured model. Unset/empty private model fails the
    // write visibly (the child's embed-at-publish contract: the row does
    // NOT land without its embedding) — never a widening to the cloud.
    let model = routed_model_for_provenance(
        provenance,
        hkask_inference::model_constants::private_embedding_model(),
        curator_embedding_model(),
    )
    .map_err(|reason| model_not_configured("embedding failed — memory was NOT stored", &reason))?;
    let batch = inference_port
        .embed_with_dimensions(
            &model,
            &[text.to_string()],
            Some(hkask_storage::embedding_dim() as u32),
        )
        .await
        // An unset model (above) is absent state; a provider that does not
        // answer is classified by what failed: transient outages are
        // `unavailable` (retry), a missing credential `permission_denied`.
        .map_err(|error| embed_error(&error, "embedding failed — memory was NOT stored"))?;
    hkask_mcp_server::server::record_tool_usage(batch.usage);
    if batch.vectors.len() != 1 || batch.vectors[0].is_empty() {
        return Err(McpToolError::internal(
            "embedding failed — expected one nonempty vector; memory was NOT stored",
        ));
    }
    let model = batch.actual_model.unwrap_or(model);
    let vector = batch.vectors.into_iter().next().ok_or_else(|| {
        McpToolError::internal("embedding failed — no vector returned; memory was NOT stored")
    })?;
    Ok((vector, model))
}

async fn publish_semantic_write(
    inference_port: &dyn hkask_types::InferencePort,
    write: hkask_memory::memory_store::SemanticWrite<'_>,
) -> Result<hkask_storage::HMemId, McpToolError> {
    // zed-kask: D100 Phase 2 — the passage embed routes by the ROW's
    // provenance: a private-marked row's passage never crosses to the
    // configured cloud embedder.
    let (vector, model) = semantic_embedding(
        inference_port,
        write.passage(),
        write.inference_provenance(),
    )
    .await?;
    write
        .publish(&vector, &model)
        .map_err(|error| map_memory_store_error(error, "Failed to publish memory and embedding"))
}

/// In-transaction temporal contradiction guard for `memory_insert`.
///
/// The tool's pre-check reads outside the write transaction, so two
/// concurrent inserts of different values for the same (entity, attribute)
/// with overlapping validity could both pass it. This guard re-reads the
/// same `IMMEDIATE` transaction after the new row is inserted — a
/// concurrent insert that committed between the pre-check and this
/// publication is visible — and a clash rolls the whole publication back.
/// Comparison stays in the inserted row's provenance lane (S044-F02) and
/// the inserted row itself is excluded by id.
fn temporal_clash_guard(
    txn: &hkask_storage::TxnReads<'_, '_>,
    inserted: &hkask_storage::HMem,
) -> Result<(), McpToolError> {
    let inserted_id = inserted.id.to_string();
    let incoming_payload = comparable_payload(&inserted.value);
    let incoming_hash = hkask_memory::canonical_json_hash(&incoming_payload);
    let incoming_span = hkask_memory::ValiditySpan::from_json_payload(&inserted.value);

    let rows = txn.rows_by_entity(&inserted.entity)?;
    let mut same_key_rows: Vec<(String, [u8; 32], hkask_memory::ValiditySpan)> = Vec::new();
    for (id, attribute, value, provenance) in rows {
        if id == inserted_id
            || attribute != inserted.attribute
            || provenance != inserted.inference_provenance.as_str()
        {
            continue;
        }
        let value: serde_json::Value =
            serde_json::from_str(&value).map_err(hkask_storage::HMemError::from)?;
        let payload = comparable_payload(&value);
        same_key_rows.push((
            id,
            hkask_memory::canonical_json_hash(&payload),
            hkask_memory::ValiditySpan::from_json_payload(&value),
        ));
    }

    let mut timed_facts: Vec<hkask_memory::TimedFact<'_>> =
        Vec::with_capacity(same_key_rows.len() + 1);
    for (id, hash, span) in &same_key_rows {
        timed_facts.push(hkask_memory::TimedFact {
            id: id.as_str(),
            entity: inserted.entity.as_str(),
            attribute: inserted.attribute.as_str(),
            value_hash: *hash,
            span: *span,
        });
    }
    timed_facts.push(hkask_memory::TimedFact {
        id: &inserted_id,
        entity: inserted.entity.as_str(),
        attribute: inserted.attribute.as_str(),
        value_hash: incoming_hash,
        span: incoming_span,
    });

    let ids: Vec<String> = hkask_memory::detect_temporal_clashes(&timed_facts)
        .into_iter()
        .filter(|group| group.fact_ids.iter().any(|id| id == &inserted_id))
        .flat_map(|group| group.fact_ids)
        .filter(|id| id != &inserted_id)
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    Err(McpToolError::failed_precondition(format!(
        "contradiction: {} existing h_mem(s) for '{}/{}' hold a different value ({ids:?}). \
         Resolve via memory_resolve_contradiction (forget or update_confidence on the \
         wrong one) or memory_update (revise by id); a differing value for the same \
         key may not coexist silently",
        ids.len(),
        inserted.entity,
        inserted.attribute
    )))
}

/// [`publish_semantic_write`] with the temporal contradiction guard run
/// inside the publication transaction — the `memory_insert` write path.
async fn publish_semantic_write_with_temporal_guard(
    inference_port: &dyn hkask_types::InferencePort,
    write: hkask_memory::memory_store::SemanticWrite<'_>,
) -> Result<hkask_storage::HMemId, McpToolError> {
    let (vector, model) = semantic_embedding(
        inference_port,
        write.passage(),
        write.inference_provenance(),
    )
    .await?;
    write.publish_with_guard(&vector, &model, temporal_clash_guard)
}

async fn publish_provenance_upgraded_revision(
    inference_port: &dyn hkask_types::InferencePort,
    source_memory: &Arc<hkask_memory::MemoryStore>,
    target_memory: &Arc<hkask_memory::MemoryStore>,
    previous_id: &hkask_storage::HMemId,
    existing_h_mem: &hkask_storage::HMem,
    value: serde_json::Value,
    confidence: hkask_types::Confidence,
    effective_provenance: hkask_types::InferenceProvenance,
) -> Result<hkask_storage::HMemId, McpToolError> {
    if Arc::ptr_eq(source_memory, target_memory) {
        let write = source_memory
            .prepare_semantic_revision(previous_id, value, confidence)
            .map_err(|error| {
                map_memory_store_error(error, "Failed to prepare upgraded memory revision")
            })?
            .with_inference_provenance(effective_provenance);
        return publish_semantic_write(inference_port, write).await;
    }
    let now = chrono::Utc::now();
    let mut upgraded = existing_h_mem.clone();
    upgraded.id = hkask_storage::HMemId::new();
    upgraded.value = value;
    upgraded.confidence = confidence;
    upgraded.observed_at = now;
    upgraded.recalled_at = now;
    upgraded.inference_provenance = effective_provenance;

    let write = target_memory
        .prepare_semantic_write(upgraded)
        .map_err(|e| map_memory_store_error(e, "Failed to prepare private memory revision"))?;
    let written_id = publish_semantic_write(inference_port, write).await?;
    // F073: the revision now lives in the target store, so consume the
    // source row — otherwise a private resolution of a public incident
    // leaves the public row open and the logical incident exists twice.
    // The consume is conditional: a concurrent revision that already
    // removed the source makes this one roll back its target write, so one
    // source row yields exactly one replacement.
    match source_memory.delete_h_mem_if_present(previous_id) {
        Ok(true) => Ok(written_id),
        Ok(false) => {
            if let Err(compensation_error) = target_memory.delete_h_mem(&written_id) {
                tracing::error!(
                    target: "hkask.mcp.curator",
                    %compensation_error,
                    "Cross-store revision lost the source race and could not roll back the target write"
                );
            }
            Err(McpToolError::failed_precondition(
                "memory revision was already consumed by a concurrent revision",
            ))
        }
        Err(error) => {
            if let Err(compensation_error) = target_memory.delete_h_mem(&written_id) {
                tracing::error!(
                    target: "hkask.mcp.curator",
                    %error,
                    %compensation_error,
                    "Cross-store revision could not consume the source row or roll back the target write"
                );
            }
            Err(map_memory_store_error(
                error,
                "Failed to consume the source memory revision",
            ))
        }
    }
}

/// Embed `text` under `entity` so semantic recall finds the h_mem being
/// stored — the entity_ref invariant (memory-system-specification.md §3).
/// Used by embedding-only backfill and distillation's guarded batch
/// publication. Standalone knowledge inserts and revisions instead use
/// `publish_semantic_write`, which cannot commit a row without its vector.
/// Returns whether the embedding landed; every failure warns naming the cause.
pub(crate) async fn embed_for_semantic_recall(
    inference_port: &dyn hkask_types::InferencePort,
    memory: &hkask_memory::MemoryStore,
    entity: &str,
    text: &str,
    provenance: hkask_types::InferenceProvenance,
) -> bool {
    let result = match semantic_embedding(inference_port, text, provenance).await {
        Ok((vector, model)) => memory
            .store_embedding(entity, &vector, &model, Some(text))
            .map(|_| ())
            .map_err(|error| map_memory_store_error(error, "Failed to store semantic embedding")),
        Err(error) => Err(error),
    };
    match result {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(target: "hkask.mcp.curator", %error, entity,
                "Embedding unavailable — semantic recall degraded for this memory");
            false
        }
    }
}

/// Credential requirements declared by `run()` at server startup.
pub fn credential_requirements() -> Vec<hkask_mcp_server::CredentialRequirement> {
    vec![hkask_mcp_server::db_passphrase_requirement()]
}

pub async fn run() -> Result<(), hkask_mcp_server::McpError> {
    // The resolution must happen before the sync server-construction
    // closure — the canonical explanation lives on
    // `hkask_inference::resolve_inference_port` (the near-verbatim copies
    // collapsed there, 2026-11-07). Used by `curator_semantic_search` and
    // `curator_consult` to embed recall queries, by the insert paths
    // (`memory_insert`, `curator_report_skill_use_issue`) to embed stored
    // memories, and by the distillation timer to embed lessons.
    let inference_port = hkask_inference::resolve_inference_port();
    hkask_mcp_server::run_server(
        SERVER_NAME,
        env!("CARGO_PKG_VERSION"),
        move |ctx: hkask_mcp_server::server::ServerContext| {
            let db = Arc::new(CuratorDb::from_context(&ctx));
            // ALWAYS-mode distillation: the background pass shares the
            // server's DB handle, inference port, and webid, so lessons
            // enter through the same evidence + 0.5-floor invariants the
            // memory_insert tool enforces.
            distillation::spawn_distillation_timer(
                Arc::clone(&db),
                inference_port.clone(),
                ctx.webid,
                distillation::DistillationConfig::from_env(),
            );
            Ok(CuratorServer::new(ctx.webid, db, inference_port.clone()))
        },
        credential_requirements(),
    )
    .await
}

#[cfg(test)]
mod tests {
    /// zed-kask: D100's named follow-up (operator-approved 2026-11-06) — the
    /// query-embed routing decision's table, over pure decision inputs (no
    /// process env): private contexts take the private model or the surfaced
    /// degrade; public contexts take the configured model or its surfaced
    /// error. The env plumbing and the recording-port falsifier live in
    /// tests/tool_behavior.rs.
    #[test]
    fn routed_model_for_provenance_pins_the_provenance_table() {
        use hkask_types::InferenceProvenance;

        assert!(
            matches!(
                super::routed_model_for_provenance(
                    InferenceProvenance::PrivateInference,
                    Some("ollama/qwen3-embedding:0.6b".to_string()),
                    None,
                ),
                Ok(model) if model == "ollama/qwen3-embedding:0.6b"
            ),
            "a private call embeds through the private model"
        );
        assert!(
            matches!(
                super::routed_model_for_provenance(
                    InferenceProvenance::PrivateInference,
                    None,
                    Some("cloud/model".to_string()),
                ),
                Err(super::SemanticRecallError::PrivateEmbeddingNotConfigured)
            ),
            "a private call with no private model degrades — never the configured cloud model"
        );
        assert!(
            matches!(
                super::routed_model_for_provenance(
                    InferenceProvenance::PublicProvider,
                    None,
                    Some("cloud/model".to_string()),
                ),
                Ok(model) if model == "cloud/model"
            ),
            "a public call keeps the configured model unchanged"
        );
        assert!(
            matches!(
                super::routed_model_for_provenance(
                    InferenceProvenance::PublicProvider,
                    Some("ollama/x".to_string()),
                    None,
                ),
                Err(super::SemanticRecallError::EmbeddingNotConfigured)
            ),
            "the public path's surfaced error is unchanged"
        );
    }

    /// expect: "The curator server refuses startup without its DB
    /// passphrase — most tools fail without its stores (ping reports
    /// them; federated search reports each source's state) and there is
    /// no in-memory store to fall back to, so a limping start would surface
    /// permission_denied on every memory tool instead of one startup error
    /// naming HKASK_DB_PASSPHRASE." [P1] Motivating: User Sovereignty.
    /// [P2] Constraining: Transparent Imperfection — kata-kanban precedent
    /// (`kanban_startup_requires_durable_storage`).
    /// pre: the production startup source is compiled
    /// post: HKASK_DB_PASSPHRASE is declared required, not optional
    #[test]
    fn curator_startup_requires_durable_storage() {
        let requirements = super::credential_requirements();
        let passphrase = requirements
            .iter()
            .find(|req| req.env_var == "HKASK_DB_PASSPHRASE")
            .expect("HKASK_DB_PASSPHRASE must be declared in credential_requirements()");
        assert!(
            passphrase.required,
            "HKASK_DB_PASSPHRASE must be required — the curator has no in-memory fallback, \
             so an optional declaration starts a server whose every DB-backed tool call fails"
        );
    }

    /// The race the tool's pre-check cannot close: a conflicting row commits
    /// after `memory_insert` read its pre-check snapshot but before its
    /// publication. Calling the guarded publication directly models that
    /// window — the pre-check is bypassed, so only the in-transaction guard
    /// can refuse the write, and the refusal must roll the row back.
    fn guarded_test_store() -> hkask_memory::MemoryStore {
        let driver = hkask_storage::database::sqlite::SqliteDriver::in_memory_driver();
        hkask_memory::MemoryStore::new(
            hkask_storage::HMemStore::from_driver(std::sync::Arc::clone(&driver)),
            hkask_storage::EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim())
                .expect("embedding store"),
        )
    }

    #[test]
    fn temporal_guard_refuses_a_clashing_insert_that_bypassed_the_pre_check() {
        let memory = guarded_test_store();
        let existing = hkask_storage::HMem::new_fixture(
            "company:acme",
            "ceo",
            serde_json::json!({
                "value": "Alice",
                "valid_from": "2024-01-01T00:00:00Z",
                "valid_to": "2025-01-01T00:00:00Z"
            }),
            hkask_types::WebID::new(),
        );
        let existing_id = existing.id.to_string();
        memory.store(existing).expect("seed the committed row");

        let incoming = hkask_storage::HMem::new_fixture(
            "company:acme",
            "ceo",
            serde_json::json!({
                "value": "Carol",
                "valid_from": "2024-06-01T00:00:00Z",
                "valid_to": "2024-12-01T00:00:00Z"
            }),
            hkask_types::WebID::new(),
        );
        let write = memory
            .prepare_semantic_write(incoming)
            .expect("prepare the racing write");
        let error = write
            .publish_with_guard(
                &vec![0.1; hkask_storage::embedding_dim()],
                "test-model",
                super::temporal_clash_guard,
            )
            .expect_err("the in-transaction guard must refuse the overlapping value");

        assert!(
            matches!(error.kind, hkask_types::McpErrorKind::FailedPrecondition),
            "a temporal clash is a failed precondition — got: {error:?}"
        );
        assert!(
            error.message.contains(&existing_id),
            "the refusal names the committed row — got: {error:?}"
        );
        let rows = memory
            .h_mems_by_entity("company:acme")
            .expect("read back the entity");
        assert_eq!(
            rows.len(),
            1,
            "the refused publication rolled its row back — got: {rows:?}"
        );
        assert_eq!(rows[0].id.to_string(), existing_id);
        assert_eq!(
            memory.embedding_count().expect("embedding count"),
            0,
            "the refused publication wrote no vector"
        );
    }

    #[test]
    fn temporal_guard_admits_a_non_overlapping_successor() {
        let memory = guarded_test_store();
        let existing = hkask_storage::HMem::new_fixture(
            "company:acme",
            "ceo",
            serde_json::json!({
                "value": "Alice",
                "valid_from": "2024-01-01T00:00:00Z",
                "valid_to": "2025-01-01T00:00:00Z"
            }),
            hkask_types::WebID::new(),
        );
        memory.store(existing).expect("seed the bounded row");

        let successor = hkask_storage::HMem::new_fixture(
            "company:acme",
            "ceo",
            serde_json::json!({
                "value": "Bob",
                "valid_from": "2025-01-01T00:00:00Z"
            }),
            hkask_types::WebID::new(),
        );
        let write = memory
            .prepare_semantic_write(successor)
            .expect("prepare the successor");
        write
            .publish_with_guard(
                &vec![0.1; hkask_storage::embedding_dim()],
                "test-model",
                super::temporal_clash_guard,
            )
            .expect("a contiguous successor is not a contradiction");

        let rows = memory
            .h_mems_by_entity("company:acme")
            .expect("read back the entity");
        assert_eq!(
            rows.len(),
            2,
            "both succession rows coexist — got: {rows:?}"
        );
    }
}

// Pins the registered tool-surface count end-to-end against the router the
// `#[tool_router(server_handler)]` block generates. Adding or removing a
// curator tool is an intentional surface change — this pin catches
// accidental drift (a dropped `#[tool]` attribute, a registration change)
// instead of shipping as an undocumented surface change. Mirrors
// the shared `tool_surface_pin!` macro every built-in server carries.
#[cfg(test)]
mod tool_surface_tests {
    use super::CuratorServer;

    include!(concat!(env!("OUT_DIR"), "/tool_names.gen.rs"));
    hkask_mcp_server::tool_surface_pin!(
        CuratorServer::tool_router(),
        "tool_router",
        18,
        tool_surface_is_exactly_18_registered_tools,
    );

    /// mcp-tool-review CU-02 pin: every registered tool's live input schema
    /// is closed (`additionalProperties: false`), so a caller sees before the
    /// call that an undeclared argument is refused (bare-boolean absence is
    /// enforced fleet-wide by `tool_surface_pin!`).
    #[test]
    fn curator_wire_tool_names_match_live_router() {
        let mut live: Vec<String> = CuratorServer::tool_router()
            .list_all()
            .into_iter()
            .map(|t| t.name.into_owned())
            .collect();
        live.sort();
        let expected: Vec<String> = hkask_ipc_wire::curator_wire::CURATOR_TOOL_NAMES
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(
            live, expected,
            "hkask_ipc_wire::curator_wire::CURATOR_TOOL_NAMES drifted from CuratorServer::tool_router()"
        );
    }

    #[test]
    fn every_tool_schema_is_closed_to_unknown_arguments() {
        let tools = CuratorServer::tool_router().list_all();
        assert_eq!(tools.len(), 18);
        hkask_mcp_test_support::schema::assert_closed_schemas(&tools, &[]);
    }

    /// mcp-tool-review CU-15 pin: each closed-vocabulary input names its
    /// accepted values in the live schema, read from the list the handler
    /// refuses against, so the two cannot drift.
    #[test]
    fn closed_vocabulary_inputs_enumerate_their_values_in_the_live_schema() {
        let tools = CuratorServer::tool_router().list_all();
        let enum_of = |tool: &str, property: &str| {
            hkask_mcp_test_support::schema::enum_values(&tools, tool, &["properties", property])
        };
        assert_eq!(
            enum_of("curator_memory_recall", "ontology_axis"),
            crate::types::ONTOLOGY_AXES
        );
        assert_eq!(
            enum_of("memory_resolve_contradiction", "strategy"),
            crate::types::RESOLUTION_STRATEGIES
        );
        assert_eq!(
            enum_of("curator_memory_backfill_embeddings", "mode"),
            crate::types::BACKFILL_MODES
        );
    }

    /// The text the editor forwards to the model for a description
    /// (`build_request_tools` in `crates/agent/src/thread.rs`): the whole
    /// description up to 200 bytes, else its first sentence within 200
    /// bytes, else a 200-byte cut ending in "...".
    fn forwarded(description: &str) -> String {
        if description.len() <= 200 {
            return description.to_string();
        }
        let mut cutoff = 200;
        while !description.is_char_boundary(cutoff) {
            cutoff -= 1;
        }
        match description[..cutoff].find(". ") {
            Some(position) => description[..=position].to_string(),
            None => format!("{}...", &description[..cutoff]),
        }
    }

    /// mcp-tool-review CU-30 pin. The editor forwards a description only to
    /// its first sentence within 200 bytes; the input schema is forwarded
    /// whole. Measured on a build of 13dbe1cf79: the forwarded text of the
    /// two deleting tools did not say they delete, and three write tools'
    /// forwarded text had lost the evidence requirement, the pooling rule
    /// and the strategies. Each forwarded text is a complete sentence, and
    /// for these tools it carries the fact a caller must have before
    /// calling.
    #[test]
    fn forwarded_descriptions_are_complete_and_carry_the_load_bearing_fact() {
        let tools = CuratorServer::tool_router().list_all();
        let lead_of = |name: &str| {
            let tool = tools
                .iter()
                .find(|tool| tool.name == name)
                .unwrap_or_else(|| panic!("tool {name} present"));
            forwarded(tool.description.as_deref().unwrap_or_default())
        };
        for tool in &tools {
            let lead = lead_of(&tool.name);
            assert!(
                lead.ends_with('.') && !lead.ends_with("..."),
                "{}: the forwarded text is cut mid-sentence: {lead:?}",
                tool.name
            );
        }
        for (name, facts) in [
            (
                "curator_memory_prune",
                &["Hard-delete", "turn storage only"][..],
            ),
            ("curator_memory_dedup", &["Delete duplicate"][..]),
            ("memory_insert", &["evidence", "0.5", "h_mem_id"][..]),
            (
                "memory_update",
                &[
                    "log-odds pooling",
                    "preserve value, ID and observation time",
                ][..],
            ),
            (
                "memory_resolve_contradiction",
                &["'forget' deletes", "'update_confidence'"][..],
            ),
            (
                "curator_memory_recall",
                &["one of the two", "resets the returned rows' decay clocks"][..],
            ),
            (
                "curator_consult",
                &["semantic similarity", "not a full curator agent turn"][..],
            ),
            (
                "curator_memory_backfill_embeddings",
                &["exact canonical passage", "model migration"][..],
            ),
            (
                "curator_memory_extract",
                &["valid evidence", "read-only"][..],
            ),
            (
                "curator_citation_staleness_sweep",
                &["Read-only", "rows_deleted == 0"][..],
            ),
        ] {
            let lead = lead_of(name);
            for fact in facts {
                assert!(
                    lead.contains(fact),
                    "{name}: the forwarded text must carry {fact:?}: {lead:?}"
                );
            }
        }
    }

    #[test]
    fn corrected_descriptions_carry_the_p6_08_facts() {
        let tools = CuratorServer::tool_router().list_all();
        let description = |name: &str| {
            tools
                .iter()
                .find(|tool| tool.name == name)
                .unwrap_or_else(|| panic!("tool {name} present"))
                .description
                .clone()
                .unwrap_or_default()
        };

        let backfill = description("curator_memory_backfill_embeddings");
        assert!(
            backfill.contains("thread turns are recoverable"),
            "the backfill description must say thread turns are recoverable: {backfill}"
        );
        let resolve = description("curator_resolve_skill_use_issue");
        assert!(
            resolve.contains("the returned h_mem_id is new"),
            "the resolution description must say the incident row is replaced: {resolve}"
        );
    }

    // mcp-tool-review CU-32 pin: DELETED 2026-11-16 — the invariant moved to
    // the shared `tool_surface_pin!` macro
    // (kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs), which emits
    // `no_nullable_property_is_listed_as_required` for every server, this
    // one included (the 3fac9cfa (b) landing). The per-server name checks
    // (the two empty required lists and the one that must stay required)
    // are covered by the tool_behavior suite's schema pins and the
    // required-nullable.jq probe over the live listing.

    /// mcp-tool-review CU-31 pin (schema half). For auto-prunable entities
    /// (`curator:thread:` and `skill_use_issue:`), the editor's consolidation
    /// pass deletes h_mems at or below `kask.memory.confidence_floor`.
    /// Knowledge-layer entities are protected from that automatic sweep, so
    /// the input schema must name both the floor and the protection boundary.
    /// The behaviour half is
    /// `a_confidence_at_or_below_the_consolidation_floor_is_deleted_by_the_next_pass`.
    #[test]
    fn low_confidence_parameters_name_the_consolidation_floor() {
        let tools = CuratorServer::tool_router().list_all();
        for name in ["memory_update", "memory_resolve_contradiction"] {
            let tool = tools
                .iter()
                .find(|tool| tool.name == name)
                .unwrap_or_else(|| panic!("tool {name} present"));
            let schema = serde_json::to_value(&tool.input_schema).expect("schema serializes");
            let text = schema["properties"]["new_confidence"]["description"]
                .as_str()
                .unwrap_or_else(|| panic!("{name}: new_confidence is described"));
            assert!(
                text.contains("consolidation floor") && text.contains("default 0.3"),
                "{name}: new_confidence must name the floor: {text:?}"
            );
            assert!(
                text.contains("curator:thread:") && text.contains("skill_use_issue:"),
                "{name}: new_confidence must name the auto-prunable entities: {text:?}"
            );
            assert!(
                text.contains("Knowledge-layer") && text.contains("protected"),
                "{name}: new_confidence must name knowledge-layer protection: {text:?}"
            );
        }
    }

    /// The retired escalation/advice tool family must not reappear — the
    /// gemba-walk board replaced it (2026-09-27). Split from the
    /// count pin so a re-introduction fails with its own name.
    #[test]
    fn retired_escalation_tools_stay_unregistered() {
        let tools = CuratorServer::tool_router().list_all();
        for removed in [
            "curator_escalations",
            "curator_escalation_resolve",
            "curator_escalation_dismiss",
            "curator_escalation_dismiss_by_pattern",
            "curator_advice_mark_applied",
            "curator_advice_reviews",
        ] {
            assert!(
                !tools.iter().any(|tool| tool.name == removed),
                "removed tool {removed} must not be registered"
            );
        }
    }
}
