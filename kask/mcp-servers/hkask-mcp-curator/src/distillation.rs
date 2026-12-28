//! ALWAYS-mode memory distillation — the automatic sibling of the
//! `curator_memory_extract` tool.
//!
//! The extract tool is on-demand: an agent lists a thread's turns and
//! inserts the lessons worth keeping via `memory_insert`. This module is
//! the closed-loop version (operator decision 2026-09-01, "Option A"):
//! a background pass that distills finished threads into candidate
//! lesson h_mems automatically, so lessons survive the session without
//! anyone choosing to save them.
//!
//! Sovereignty contract (memory-system-specification.md §10): the lesson
//! layer is ADDITIVE-ONLY. It inserts evidence-verified lesson h_mems at the
//! 0.5 confidence floor and never edits or deletes an existing lesson;
//! promotion, contradiction resolution, and pruning remain the user's tools.
//! The Private distillation watermark is control state, not a lesson: each
//! atomic publication replaces that thread's prior marker so only the newest
//! proven coverage boundary remains. Pinned by the additive-layer and atomic
//! replacement tests.
//!
//! Idempotency: each distilled thread carries a watermark h_mem
//! (`curator:distilled:{thread_id}`, attribute `distilled_through`) whose
//! value names the newest turn already distilled. A pass distills only
//! turns newer than the watermark, so restarts and re-runs insert no
//! duplicates. Pinned by `distillation_pass_respects_watermark`.
//!
//! Pending work: a thread skipped as active, or whose extraction or atomic
//! lesson-plus-watermark publication fails, is
//! carried in the timer's in-memory pending set and re-examined on every
//! later pass — its turns fall behind the scan cursor, so without this
//! tracking no later pass would ever see them again. The set is bounded
//! (`MAX_PENDING_THREADS`); overflow evicts the longest-pending thread
//! with a warn naming it and its re-discovery paths (a new turn, or the
//! first-pass recovery scan). A pass that cannot read the store does not
//! advance the cursor, so turns stored during an outage stay visible to
//! the healed pass. Pending state is in-memory only: a restart clears
//! it, and the first pass recovers from durable state — it scans from
//! the oldest stored turn and the watermark check skips covered threads,
//! so no thread is ever permanently missed.
//!
//! Observability: every pass emits a module-target `tracing::info!`
//! summary plus a `RegulationSpan::Curation` "memory_distilled" span, and
//! its outputs (lessons + watermarks) are queryable via
//! `curator_memory_recall` / `curator_semantic_search`. The consolidation
//! timer's lesson applies here — a loop whose events go nowhere readable
//! is indistinguishable from a broken one.

use crate::CuratorDb;
use hkask_storage::{HMem, Provenance};
use hkask_types::WebID;
use hkask_types::regulation::RegulationSpan;
use hkask_types::template::LLMParameters;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Default pass cadence. 0 disables the pass (read from
/// `HKASK_MEMORY_DISTILLATION_CADENCE_SECS`, injected from
/// `kask.memory.distillation_cadence_secs`).
pub(crate) const DEFAULT_DISTILLATION_CADENCE_SECS: u64 = 600;

/// A thread counts as finished when its newest turn is at least this old
/// (read from `HKASK_MEMORY_DISTILLATION_IDLE_SECS`, injected from
/// `kask.memory.distillation_idle_secs`).
pub(crate) const DEFAULT_DISTILLATION_IDLE_SECS: u64 = 300;

/// The non-thinking model the lesson-extraction `generate` calls route to
/// (read from `HKASK_CLASSIFIER_MODEL`, injected from
/// `kask.models.classifier_model`). Distillation needs output tokens, not
/// reasoning tokens — the same workload shape as the turn-tagging
/// classifier (operator ruling 2026-09-04). The port default model is
/// reasoning-mandatory and rejects `thinking_allowed: false` ("Reasoning
/// is mandatory for this endpoint and cannot be disabled" — observed live
/// 2026-09-09: every distillation call failed for 5 days while the failure
/// lived only in logs). `None` falls back to the port default via
/// `generate_with_model`'s trait default; per-thread failure warns surface
/// that misconfiguration.
pub(crate) const WATERMARK_PREFIX: &str = "curator:distilled:";
const MAX_TURNS_PER_PROMPT: usize = 12;
const MAX_TURN_CHARS: usize = 3_000;
const MAX_LESSONS_PER_THREAD: usize = 5;
/// Per-entry text cap for the prior-lessons dedup section of the prompt —
/// the slug and attribute carry the dedup signal; the text only has to
/// be recognizable, not complete.
const PRIOR_LESSON_TEXT_CHARS: usize = 160;
/// Maximum edit distance for recovering a model-corrupted evidence ID
/// against the batch's actual turn IDs. UUIDs differ in ~30 of 36
/// positions, so distance ≤ 3 is unambiguous in practice; the recovery
/// additionally requires the match to be unique.
const EVIDENCE_RECOVERY_MAX_DISTANCE: usize = 3;
const MAX_ENTITY_CHARS: usize = 128;
const MAX_TEXT_CHARS: usize = 2_000;
const MAX_EVIDENCE_IDS: usize = 8;
/// Bound on the timer's in-memory pending set (threads with un-distilled
/// turns that fell behind the scan cursor). Overflow evicts the
/// longest-pending thread with a warn — bounded memory, non-silent loss
/// of revisiting. An evicted thread is re-discovered by a new turn or
/// the first-pass recovery scan: exactly the status quo for every
/// skipped thread before pending tracking existed.
const MAX_PENDING_THREADS: usize = 128;

/// Distillation cadence, idle threshold, and the non-thinking extraction
/// model. Not `Copy`: `model` owns a `String`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DistillationConfig {
    pub cadence_secs: u64,
    pub idle_secs: u64,
    /// Non-thinking model for lesson extraction (`HKASK_CLASSIFIER_MODEL`).
    /// `None` (env not injected) refuses the pass — never the default chat
    /// model (the refuse-on-None ruling, 2026-10-09).
    pub model: Option<String>,
    /// The private leg's LOCAL classifier model
    /// (`HKASK_PRIVATE_CLASSIFIER_MODEL`, CU-19 b): a batch holding
    /// private-marked turns generates through this model only; `None`
    /// skips such batches with a surfaced warn — never the configured
    /// cloud classifier.
    pub private_model: Option<String>,
}

impl Default for DistillationConfig {
    fn default() -> Self {
        Self {
            cadence_secs: DEFAULT_DISTILLATION_CADENCE_SECS,
            idle_secs: DEFAULT_DISTILLATION_IDLE_SECS,
            model: None,
            private_model: None,
        }
    }
}

impl DistillationConfig {
    /// Read from env. Malformed values warn naming the value and fall
    /// back to the default — never a silent fallback.
    pub(crate) fn from_env() -> Self {
        Self {
            cadence_secs: hkask_mcp_server::parse_env_warn_trimmed(
                "HKASK_MEMORY_DISTILLATION_CADENCE_SECS",
                DEFAULT_DISTILLATION_CADENCE_SECS,
            ),
            idle_secs: parse_env_idle_secs(),
            model: hkask_inference::model_constants::classifier_model(),
            private_model: hkask_inference::model_constants::private_classifier_model()
                .and_then(|raw| validate_private_classifier_model(&raw).map(str::to_string)),
        }
    }
}

/// D100 local-provider predicate for `HKASK_PRIVATE_CLASSIFIER_MODEL`: must be
/// prefixed with `ollama/`, `llama.cpp/`, or `llama_cpp/`, carry a non-empty
/// model name, and (for Ollama) never end in a `:cloud`/`-cloud` token.
fn is_local_private_classifier_model(model: &str) -> bool {
    let trimmed = model.trim();
    let Some((provider, model_name)) = trimmed.split_once('/') else {
        return false;
    };
    let model_name = model_name.trim();
    if model_name.is_empty() {
        return false;
    }
    if provider.eq_ignore_ascii_case("ollama") {
        let is_cloud = model_name
            .rsplit([':', '-'])
            .next()
            .is_some_and(|last| last.eq_ignore_ascii_case("cloud"));
        !is_cloud
    } else {
        provider.eq_ignore_ascii_case("llama.cpp") || provider.eq_ignore_ascii_case("llama_cpp")
    }
}

fn validate_private_classifier_model(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_local_private_classifier_model(trimmed) {
        Some(trimmed)
    } else {
        tracing::warn!(
            target: "hkask.mcp.curator.distillation",
            model = %trimmed,
            "Refusing non-local kask.private_inference.classifier_model \
             (HKASK_PRIVATE_CLASSIFIER_MODEL) — expected local ollama/<model> or \
             llama.cpp/<model> without :cloud/-cloud suffix; private batches will skip \
             without cloud dispatch"
        );
        None
    }
}

fn parse_u64_value(name: &str, raw: &str, default: u64) -> u64 {
    match raw.trim().parse::<u64>() {
        Ok(value) => value,
        Err(_) => {
            tracing::warn!(
                target: "hkask.mcp.curator.distillation",
                env = name,
                value = %raw,
                "Malformed distillation setting — using default"
            );
            default
        }
    }
}

/// An idle threshold as a chrono duration, when the value is inside both
/// `i64` and the `DateTime` range the cutoff subtraction needs.
fn secs_duration(secs: u64) -> Option<chrono::Duration> {
    let secs = i64::try_from(secs).ok()?;
    let delta = chrono::Duration::try_seconds(secs)?;
    chrono::DateTime::<chrono::Utc>::UNIX_EPOCH.checked_sub_signed(delta)?;
    Some(delta)
}

/// The idle threshold feeds `chrono::Duration::seconds`, whose range is
/// narrower than u64. Parse it through the same warn-and-default path.
fn parse_idle_secs_value(raw: &str) -> u64 {
    let value = parse_u64_value(
        "HKASK_MEMORY_DISTILLATION_IDLE_SECS",
        raw,
        DEFAULT_DISTILLATION_IDLE_SECS,
    );
    if secs_duration(value).is_some() {
        return value;
    }
    tracing::warn!(
        target: "hkask.mcp.curator.distillation",
        env = "HKASK_MEMORY_DISTILLATION_IDLE_SECS",
        value = %raw,
        "Out-of-range idle setting — using default"
    );
    DEFAULT_DISTILLATION_IDLE_SECS
}

fn parse_env_idle_secs() -> u64 {
    match std::env::var("HKASK_MEMORY_DISTILLATION_IDLE_SECS") {
        Ok(raw) => parse_idle_secs_value(&raw),
        Err(_) => DEFAULT_DISTILLATION_IDLE_SECS,
    }
}

/// Start the background distillation timer. Called from the server
/// factory, where the DB handle, inference port, and webid are all in
/// hand. Cadence 0 disables the pass with an info line, not silence.
pub(crate) fn spawn_distillation_timer(
    db: Arc<CuratorDb>,
    inference_port: Arc<dyn hkask_types::InferencePort>,
    webid: WebID,
    config: DistillationConfig,
) {
    if config.cadence_secs == 0 {
        tracing::info!(
            target: "hkask.mcp.curator.distillation",
            "Memory distillation pass disabled (cadence 0)"
        );
        return;
    }
    let handle = match tokio::runtime::Handle::try_current() {
        Ok(handle) => handle,
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.curator.distillation",
                %error,
                "No tokio runtime at server construction — memory distillation pass NOT started"
            );
            return;
        }
    };
    let cadence = config.cadence_secs;
    let idle_secs = config.idle_secs;
    let model = config.model;
    let private_model = config.private_model;
    // Forgetting rides the distillation timer — it consumes what
    // distillation produces (the watermark is the extraction proof), so
    // cadence 0 disables both.
    let forgetting_days = crate::forgetting::ForgettingConfig::from_env().days;
    if forgetting_days == 0 {
        tracing::info!(
            target: "hkask.mcp.curator.forgetting",
            "Memory forgetting pass disabled (forgetting days 0)"
        );
    }
    handle.spawn(async move {
        // Poll at the configured cadence, clamped to the shared maintenance
        // floor (`hkask_memory::MIN_MAINTENANCE_CADENCE_SECS`). The cursor,
        // not the poll interval, bounds what a pass sees, so a long cadence
        // must not be silently shortened — the same one-hour-cap defect the
        // consolidation repair removed.
        let poll_interval =
            std::time::Duration::from_secs(cadence.max(hkask_memory::MIN_MAINTENANCE_CADENCE_SECS));
        let mut interval = tokio::time::interval(poll_interval);
        interval.tick().await; // skip first tick
        let mut cursor = DistillationCursor::new();
        loop {
            interval.tick().await;
            let now = chrono::Utc::now();
            let outcome = run_pass(
                &db,
                inference_port.as_ref(),
                webid,
                &mut cursor,
                now,
                idle_secs,
                model.as_deref(),
                private_model.as_deref(),
            )
            .await;
            tracing::info!(
                target: "hkask.mcp.curator.distillation",
                threads_examined = outcome.threads_examined,
                threads_distilled = outcome.threads_distilled,
                lessons_inserted = outcome.lessons_inserted,
                lessons_skipped = outcome.lessons_skipped,
                extraction_failures = outcome.extraction_failures,
                publication_failures = outcome.publication_failures,
                threads_pending = cursor.pending.len(),
                private_batches_skipped = outcome.private_batches_skipped,
                "Memory distillation pass complete"
            );
            // Distillation-gated forgetting (operator ruling 2026-09-04):
            // delete the shared-copy turns of threads whose
            // distillation watermark has aged past the forgetting
            // threshold — the goldfish principle's automatic leg.
            if forgetting_days > 0 {
                let forgetting_outcome =
                    crate::forgetting::run_forgetting_pass(&db, now, forgetting_days);
                tracing::info!(
                    target: "hkask.mcp.curator.forgetting",
                    threads_examined = forgetting_outcome.threads_examined,
                    threads_forgotten = forgetting_outcome.threads_forgotten,
                    turns_deleted = forgetting_outcome.turns_deleted,
                    embeddings_deleted = forgetting_outcome.embeddings_deleted,
                    orphans_swept = forgetting_outcome.orphans_swept,
                    "Memory forgetting pass complete"
                );
            }
            // Read-only condensation-candidate detection (at most one
            // record per UTC day). It never edits or deletes a lesson —
            // therapy consumes the record and the operator approves every
            // condensation.
            let condensation = crate::condensation::run_condensation_scan(&db, webid, now);
            if condensation.record_written {
                tracing::info!(
                    target: "hkask.mcp.curator.condensation",
                    knowledge_rows = condensation.knowledge_rows,
                    clusters_total = condensation.clusters_total,
                    rows_in_clusters = condensation.rows_in_clusters,
                    near_duplicate_clusters = condensation.near_duplicate_clusters,
                    related_clusters = condensation.related_clusters,
                    "Condensation-candidate scan complete"
                );
            }
        }
    });
}

/// Cross-pass state for the distillation timer: the scan cursor plus the
/// threads whose un-distilled turns fell behind it.
///
/// `last_pass` bounds the next scan (turns observed at or after it are
/// visible). Threads skipped as active, or failing before the watermark
/// advanced, are carried in `pending` and re-examined explicitly — their
/// turns are older than the cursor, so the scan alone would never see
/// them again. Pending state is in-memory: a restart clears it, and the
/// first pass recovers from durable state instead — it scans from the
/// oldest stored turn and the per-thread watermark check skips every
/// thread already proven distilled (the fixed 6h startup lookback it
/// replaced permanently missed older threads, observed live 2026-09-09:
/// watermarks stopped advancing for 5 days across restarts).
pub(crate) struct DistillationCursor {
    last_pass: Option<chrono::DateTime<chrono::Utc>>,
    /// thread_id -> when the thread was first noticed pending (eviction
    /// order; preserved across passes).
    pending: HashMap<String, chrono::DateTime<chrono::Utc>>,
}

impl DistillationCursor {
    pub(crate) fn new() -> Self {
        Self {
            last_pass: None,
            pending: HashMap::new(),
        }
    }

    /// The scan window start for a pass at `now`: the previous pass's
    /// time, or the Unix epoch on the first pass after a restart — the
    /// durable recovery. The scan loads every stored turn, but the
    /// per-thread watermark check skips covered threads in O(1), and the
    /// forgetting pass (watermark-gated) bounds the turn store to the
    /// forgetting horizon, so the recovery scan stays proportional to
    /// live episodic memory, not history.
    fn scan_since(&self, _now: chrono::DateTime<chrono::Utc>) -> chrono::DateTime<chrono::Utc> {
        self.last_pass
            .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).expect("epoch is valid"))
    }

    /// Merge a pass outcome. A failed scan leaves the cursor untouched —
    /// turns stored during the outage must stay ahead of the cursor so
    /// the healed pass sees them. Resolved threads leave `pending`;
    /// still-unresolved threads enter it, keeping their earlier
    /// first-seen time. Overflow evicts the longest-pending threads with
    /// a warn naming each.
    fn merge(&mut self, outcome: &DistillationOutcome, now: chrono::DateTime<chrono::Utc>) {
        if outcome.scan_failed {
            return;
        }
        self.last_pass = Some(now);
        let mut merged: HashMap<String, chrono::DateTime<chrono::Utc>> = outcome
            .threads_pending
            .iter()
            .map(|(thread_id, at)| {
                (
                    thread_id.clone(),
                    self.pending.get(thread_id).copied().unwrap_or(*at),
                )
            })
            .collect();
        if merged.len() > MAX_PENDING_THREADS {
            let mut by_age: Vec<(String, chrono::DateTime<chrono::Utc>)> =
                merged.into_iter().collect();
            by_age.sort_by_key(|(_, at)| *at);
            let evicted = by_age.len() - MAX_PENDING_THREADS;
            for (thread_id, _) in by_age.drain(..evicted) {
                tracing::warn!(
                    target: "hkask.mcp.curator.distillation",
                    thread_id = %thread_id,
                    pending_threads = MAX_PENDING_THREADS,
                    "Pending-distillation set full — longest-pending thread \
                     evicted; it is re-discovered by a new turn or the \
                     first-pass recovery scan"
                );
            }
            merged = by_age.into_iter().collect();
        }
        self.pending = merged;
    }
}

/// One production pass over the curator's own DB, updating the cursor.
///
/// A pass that cannot read the store (or whose scan query fails) leaves
/// the cursor unchanged — the next pass rescans the same window, so
/// turns stored during the outage stay visible. Store failures warn and
/// skip; the timer must survive every outcome.
async fn run_pass(
    db: &CuratorDb,
    inference_port: &dyn hkask_types::InferencePort,
    webid: WebID,
    cursor: &mut DistillationCursor,
    now: chrono::DateTime<chrono::Utc>,
    idle_secs: u64,
    model: Option<&str>,
    private_model: Option<&str>,
) -> DistillationOutcome {
    let stores = db.get();
    let Some(memory) = stores.memory.as_ref() else {
        tracing::warn!(
            target: "hkask.mcp.curator.distillation",
            "Curator memory store unavailable — distillation pass skipped (store self-heals on next open)"
        );
        let mut outcome = DistillationOutcome::default();
        outcome.scan_failed = true;
        return outcome;
    };
    let since = cursor.scan_since(now);
    let revisit: Vec<String> = cursor.pending.keys().cloned().collect();
    let outcome = distill_store(
        memory,
        inference_port,
        webid,
        now,
        idle_secs,
        since,
        &revisit,
        model,
        private_model,
    )
    .await;
    cursor.merge(&outcome, now);
    outcome
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct DistillationOutcome {
    pub threads_examined: usize,
    pub threads_distilled: usize,
    pub lessons_inserted: usize,
    pub lessons_skipped: usize,
    /// CU-19 (b): batches skipped because they hold private-marked turns
    /// and no private classifier model is configured. Surfaced here and in
    /// the pass log — never a silent skip; the thread stays pending.
    pub private_batches_skipped: usize,
    /// The pass could not read the store — or refused for missing
    /// configuration (unset classifier model) — the caller's cursor must not
    /// advance, or turns stored during the outage (or left un-distilled by
    /// the refusal) would fall behind it.
    pub scan_failed: bool,
    /// Threads still holding un-distilled turns after this pass (skipped
    /// as active, or failed before the watermark advanced), mapped to
    /// the pass time. The caller's cursor merges these, preserving
    /// earlier first-seen times for eviction ordering.
    pub threads_pending: HashMap<String, chrono::DateTime<chrono::Utc>>,
    /// Generate/parse failures this pass — threads that could not be
    /// extracted (model rejection, unparseable output).
    pub extraction_failures: usize,
    /// Atomic lesson-plus-watermark publications that failed. These threads
    /// remain pending and no watermark from the failed batch survives.
    pub publication_failures: usize,
}

/// The distillation core, directly testable against a `MemoryStore`.
///
/// Accepted lessons are additive. Their control watermark replaces the prior
/// marker in the same atomic batch, preserving one proven coverage boundary.
pub(crate) async fn distill_store(
    memory: &hkask_memory::MemoryStore,
    inference_port: &dyn hkask_types::InferencePort,
    webid: WebID,
    now: chrono::DateTime<chrono::Utc>,
    idle_secs: u64,
    since: chrono::DateTime<chrono::Utc>,
    revisit: &[String],
    model: Option<&str>,
    private_model: Option<&str>,
) -> DistillationOutcome {
    let Some(idle_delta) = secs_duration(idle_secs) else {
        tracing::warn!(
            target: "hkask.mcp.curator.distillation",
            idle_secs,
            "Out-of-range idle threshold — distillation pass skipped"
        );
        return DistillationOutcome::default();
    };
    let Some(idle_cutoff) = now.checked_sub_signed(idle_delta) else {
        tracing::warn!(
            target: "hkask.mcp.curator.distillation",
            idle_secs,
            "Idle cutoff outside the calendar range — distillation pass skipped"
        );
        return DistillationOutcome::default();
    };
    // Refuse, never fall back (operator ruling 2026-10-09, the d58fd87b
    // class): lesson extraction needs the non-thinking classifier model; an
    // unset `HKASK_CLASSIFIER_MODEL` must not fall back to the port-default
    // chat model, which can be thinking-mandatory (OpenRouter 400) and
    // failed every batch per pass. The refusal holds the cursor
    // (`scan_failed`) so un-distilled turns stay visible to a healed pass.
    let Some(model) = model else {
        tracing::warn!(
            target: "hkask.mcp.curator.distillation",
            "Distillation pass refused — kask.models.classifier_model \
             (HKASK_CLASSIFIER_MODEL) is not set; set the setting to enable lesson \
             extraction (the default chat model is never substituted)"
        );
        let mut outcome = DistillationOutcome::default();
        outcome.scan_failed = true;
        return outcome;
    };
    let private_model = private_model.and_then(validate_private_classifier_model);
    let mut outcome = DistillationOutcome::default();
    // Turn discovery is the shared contract (`thread_turns`): the scan runs
    // over the shared-copy prefix, which ingest writes for EVERY turn —
    // curator and non-curator alike — so no turn is invisible to the pass.
    let mut by_thread = match crate::thread_turns::shared_turns_by_thread_since(memory, since) {
        Ok(by_thread) => by_thread,
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.curator.distillation",
                %error,
                "Failed to query recent thread turns — distillation pass skipped"
            );
            outcome.scan_failed = true;
            return outcome;
        }
    };
    // Pending threads from earlier passes: their turns fall behind the
    // cursor, so reload each thread's complete turn set (a superset of
    // whatever the window scan returned for it).
    for thread_id in revisit {
        match crate::thread_turns::thread_turns(memory, thread_id) {
            Ok(turns) => {
                by_thread.insert(thread_id.clone(), turns);
            }
            Err(error) => {
                tracing::warn!(
                    target: "hkask.mcp.curator.distillation",
                    thread_id = %thread_id,
                    %error,
                    "Failed to re-read pending thread's turns — retried next pass"
                );
                outcome.threads_pending.insert(thread_id.clone(), now);
            }
        }
    }
    outcome.threads_examined = by_thread.len();
    for (thread_id, mut turns) in by_thread {
        turns.sort_by_key(|turn| turn.observed_at);
        // An active conversation is not a finished thread — distilling it
        // would race with turns still arriving.
        let Some(newest) = turns.last().map(|turn| turn.observed_at) else {
            continue;
        };
        if newest > idle_cutoff {
            outcome.threads_pending.insert(thread_id, now);
            continue;
        }
        let watermark_entity = format!("{WATERMARK_PREFIX}{thread_id}");
        // Exact read: one thread's watermark, by the entity index. A thread
        // id that begins another's never reads the other's marker.
        let watermarks = match memory.h_mems_by_entity(&watermark_entity) {
            Ok(watermarks) => watermarks
                .into_iter()
                .filter(|watermark| watermark.attribute == "distilled_through")
                .collect::<Vec<_>>(),
            Err(error) => {
                tracing::warn!(
                    target: "hkask.mcp.curator.distillation",
                    thread_id = %thread_id,
                    %error,
                    "Failed to read distillation watermark — thread retried next pass"
                );
                outcome.threads_pending.insert(thread_id, now);
                continue;
            }
        };
        let mut through = match watermarks.as_slice() {
            [] => None,
            [watermark] => match parse_watermark_coverage(watermark) {
                Some(coverage) => Some(coverage),
                None => {
                    tracing::warn!(
                        target: "hkask.mcp.curator.distillation",
                        thread_id = %thread_id,
                        "Distillation watermark is malformed — thread not modified"
                    );
                    outcome.threads_pending.insert(thread_id, now);
                    continue;
                }
            },
            _ => {
                tracing::warn!(
                    target: "hkask.mcp.curator.distillation",
                    thread_id = %thread_id,
                    count = watermarks.len(),
                    "Multiple distillation watermarks violate the latest-only invariant — run therapy hygiene"
                );
                outcome.threads_pending.insert(thread_id, now);
                continue;
            }
        };
        let pending: Vec<&HMem> = turns
            .iter()
            .filter(|turn| {
                through
                    .as_ref()
                    .map_or(true, |watermark| !watermark.covers(turn))
            })
            .collect();
        if pending.is_empty() {
            continue;
        }
        // Batch oldest-first so every pending turn is shown to the model
        // exactly once before the watermark covering it advances. The
        // single-prompt form showed only the last MAX_TURNS_PER_PROMPT
        // turns while the watermark covered ALL of them — early turns of
        // long threads were marked extracted without ever being seen,
        // then forgotten as covered (22 threads affected at the
        // 2026-09-09 audit). A batch failure stops the thread there:
        // earlier batches are already covered by their own watermarks,
        // and the failed batch's turns stay pending for the next pass.
        let mut thread_distilled = true;
        // Seed the prompt with durable lessons from earlier passes over this
        // exact source thread, then extend that context with lessons accepted
        // by earlier batches in this pass. The bounded source-thread query
        // closes the cross-pass slug-drift gap without inventing a global
        // semantic-similarity threshold.
        let mut prior_lessons: Vec<(String, String, String, hkask_types::InferenceProvenance)> =
            match memory.h_mems_by_source_thread(&thread_id, MAX_TURNS_PER_PROMPT) {
                Ok(lessons) => lessons
                    .into_iter()
                    .filter_map(|lesson| {
                        lesson
                            .value
                            .get("text")
                            .and_then(serde_json::Value::as_str)
                            .map(|text| {
                                (
                                    lesson.entity.to_string(),
                                    lesson.attribute,
                                    text.to_string(),
                                    lesson.inference_provenance,
                                )
                            })
                    })
                    .collect(),
                Err(error) => {
                    tracing::warn!(
                        target: "hkask.mcp.curator.distillation",
                        thread_id = %thread_id,
                        %error,
                        "Failed to load prior lessons — thread retried to avoid cross-pass duplicates"
                    );
                    outcome.extraction_failures += 1;
                    outcome.threads_pending.insert(thread_id.clone(), now);
                    continue;
                }
            };
        for batch in pending.chunks(MAX_TURNS_PER_PROMPT) {
            // FR-4 (D-2): the batch's inference provenance — a lesson
            // distilled from ANY private-marked turn chunk carries that
            // origin (fail-closed: private if any source is private). The
            // mark was stamped at the turn-completion ingest seam; this is
            // derivation, never caller-supplied.
            let batch_inference_provenance = if batch.iter().any(|chunk| {
                chunk.inference_provenance == hkask_types::InferenceProvenance::PrivateInference
            }) {
                hkask_types::InferenceProvenance::PrivateInference
            } else {
                hkask_types::InferenceProvenance::PublicProvider
            };
            // CU-19 (b): the batch prompt carries the turns' content — a
            // private-marked batch generates through the private leg's
            // LOCAL classifier model only; an unset or non-local private model
            // halts the thread (`break;`) with a surfaced warn (never the
            // configured cloud classifier, never advancing the watermark past
            // un-extracted private turns via a subsequent public batch).
            let batch_model: &str = if batch_inference_provenance
                == hkask_types::InferenceProvenance::PrivateInference
            {
                match private_model {
                    Some(private) => private,
                    None => {
                        outcome.private_batches_skipped += 1;
                        outcome.threads_pending.insert(thread_id.clone(), now);
                        thread_distilled = false;
                        tracing::warn!(
                            target: "hkask.mcp.curator.distillation",
                            thread_id = %thread_id,
                            turns = batch.len(),
                            "Private batch skipped — kask.private_inference.classifier_model \
                             (HKASK_PRIVATE_CLASSIFIER_MODEL) is not set to a local model; set \
                             the setting to enable private lesson extraction (the configured \
                             cloud classifier is never substituted and watermark progression halts)"
                        );
                        break;
                    }
                }
            } else {
                model
            };
            let visible_prior_lessons: Vec<(String, String, String)> = prior_lessons
                .iter()
                .filter(|(_, _, _, prov)| {
                    batch_inference_provenance == hkask_types::InferenceProvenance::PrivateInference
                        || *prov != hkask_types::InferenceProvenance::PrivateInference
                })
                .map(|(entity, attribute, text, _)| {
                    (entity.clone(), attribute.clone(), text.clone())
                })
                .collect();
            let prompt = build_distillation_prompt(&thread_id, batch, &visible_prior_lessons);
            // `model` is resolved above (the pass refused at the top when
            // unset) — the extraction call always carries the non-thinking
            // classifier model, never the port-default chat model.
            let generated = match inference_port
                .generate_with_model(&prompt, &LLMParameters::default(), Some(batch_model), None)
                .await
            {
                Ok(result) => result,
                Err(error) => {
                    tracing::warn!(
                        target: "hkask.mcp.curator.distillation",
                        thread_id = %thread_id,
                        %error,
                        "Distillation inference failed — batch retried next pass (watermark not advanced)"
                    );
                    outcome.extraction_failures += 1;
                    outcome.threads_pending.insert(thread_id.clone(), now);
                    thread_distilled = false;
                    break;
                }
            };
            let mut candidates = match parse_lessons(&generated.text) {
                Ok(candidates) => candidates,
                Err(error) => {
                    tracing::warn!(
                        target: "hkask.mcp.curator.distillation",
                        thread_id = %thread_id,
                        %error,
                        "Distillation output unparseable — batch retried next pass (watermark not advanced)"
                    );
                    outcome.extraction_failures += 1;
                    outcome.threads_pending.insert(thread_id.clone(), now);
                    thread_distilled = false;
                    break;
                }
            };
            // Recover model-formatted and character-corrupted evidence IDs
            // against the batch's actual turn IDs before validating and
            // preparing the durable records.
            for candidate in &mut candidates {
                recover_evidence_ids(candidate, batch);
            }
            let mut prepared: Vec<PreparedLesson> = Vec::new();
            let mut preparation_failed = false;
            for candidate in candidates.into_iter().take(MAX_LESSONS_PER_THREAD) {
                match prepare_lesson(
                    memory,
                    batch,
                    &candidate,
                    &thread_id,
                    webid,
                    batch_inference_provenance,
                ) {
                    Ok(Some(lesson)) => {
                        // Within-batch dedup (therapy 2026-10-08, F001):
                        // identical candidates in one extraction batch are
                        // one lesson — measured live as an identical pair
                        // published 8 seconds apart from the same batch.
                        if prepared.iter().any(|existing| {
                            existing.entity == lesson.entity
                                && existing.attribute == lesson.attribute
                                && existing.text == lesson.text
                        }) {
                            outcome.lessons_skipped += 1;
                        } else {
                            prepared.push(lesson);
                        }
                    }
                    Ok(None) => outcome.lessons_skipped += 1,
                    Err(error) => {
                        tracing::warn!(
                            target: "hkask.mcp.curator.distillation",
                            thread_id = %thread_id,
                            %error,
                            "Failed to validate distilled lesson — batch retried next pass"
                        );
                        outcome.publication_failures += 1;
                        outcome.threads_pending.insert(thread_id.clone(), now);
                        thread_distilled = false;
                        preparation_failed = true;
                        break;
                    }
                }
            }
            if preparation_failed {
                break;
            }

            // The watermark is the commit marker consumed by the forgetting
            // pass. Publish every accepted lesson and replace the prior marker
            // in one transaction so no covered turn can exist without its
            // durable lessons, failed batches preserve the old boundary, and
            // control-row history stays bounded to one marker per thread.
            let through_newest = batch
                .last()
                .expect("chunks yields non-empty slices")
                .observed_at;
            // A timestamp alone cannot distinguish a distilled boundary turn
            // from a later turn written in the same clock tick. Record the
            // ids at the boundary so forgetting deletes exactly the turns
            // this batch proved distilled.
            let mut boundary_ids: HashSet<String> = batch
                .iter()
                .filter(|turn| turn.observed_at == through_newest)
                .map(|turn| turn.id.to_string())
                .collect();
            // A later batch at the same timestamp replaces the watermark;
            // keep the earlier batch's boundary ids so its turns stay covered.
            if let Some(previous) = &through
                && previous.through == through_newest
            {
                boundary_ids.extend(previous.boundary_ids.iter().cloned());
            }
            let boundary_ids: Vec<String> = boundary_ids.into_iter().collect();
            let watermark = HMem::new(
                &watermark_entity,
                "distilled_through",
                serde_json::json!({
                    "through": through_newest.to_rfc3339(),
                    "turns": batch.len(),
                    "boundary_ids": boundary_ids,
                }),
                webid,
            )
            // Write invariant 7: tagged as written — a platform record of one
            // execution of the distillation procedure (process axis).
            .with_ontology(hkask_types::HMemOntology::process(
                "distillation",
                "distilled_through",
                "curator-mcp:distillation",
            ))
            .with_confidence(hkask_types::Confidence::new(0.5))
            .with_visibility(hkask_types::Visibility::Private)
            // A platform record of what was processed — not a synthesis.
            .with_provenance(Provenance::ToolObserved);
            // Embed-at-publish — the goal-event contract (therapy 2026-10-08,
            // F002): every lesson is embedded BEFORE the atomic publication,
            // and an embedding failure fails the batch (watermark unadvanced,
            // thread pending, retried next pass) so no lesson can land
            // invisible to curator_semantic_search. The prior
            // publish-then-embed ordering discarded the embed result after
            // the rows were durable — 27 lessons measured embedding-invisible
            // on 2026-10-08. An embedding stored for a batch that then fails
            // to publish is a harmless orphan (KNN drops entity refs with no
            // h_mem; the retry re-embeds).
            let mut embedding_failed = false;
            for lesson in &prepared {
                if !crate::embed_for_semantic_recall(
                    inference_port,
                    memory,
                    &lesson.entity,
                    &lesson.recall_text,
                    lesson.h_mem.inference_provenance,
                )
                .await
                {
                    tracing::warn!(
                        target: "hkask.mcp.curator.distillation",
                        thread_id = %thread_id,
                        entity = %lesson.entity,
                        "Lesson embedding failed — batch retried next pass (watermark not advanced; no lesson publishes without its embedding)"
                    );
                    embedding_failed = true;
                    break;
                }
            }
            if embedding_failed {
                outcome.publication_failures += 1;
                outcome.threads_pending.insert(thread_id.clone(), now);
                thread_distilled = false;
                break;
            }
            let mut publication: Vec<HMem> =
                prepared.iter().map(|lesson| lesson.h_mem.clone()).collect();
            publication.push(watermark);
            if let Err(error) = memory.store_batch_replacing_key_atomic(
                &publication,
                &watermark_entity,
                "distilled_through",
            ) {
                tracing::warn!(
                    target: "hkask.mcp.curator.distillation",
                    thread_id = %thread_id,
                    %error,
                    "Failed to publish distilled lessons and watermark atomically — batch retried next pass"
                );
                outcome.publication_failures += 1;
                outcome.threads_pending.insert(thread_id.clone(), now);
                thread_distilled = false;
                break;
            }

            outcome.lessons_inserted += prepared.len();
            // Advance `through` in memory so subsequent batches for this thread
            // at the same `observed_at` preserve earlier batches' boundary_ids (GI-201).
            through = Some(CoverageWatermark {
                through: through_newest,
                boundary_ids: boundary_ids.into_iter().collect(),
            });
            for lesson in prepared {
                prior_lessons.push((
                    lesson.entity.clone(),
                    lesson.attribute.clone(),
                    lesson.text.clone(),
                    lesson.h_mem.inference_provenance,
                ));
            }
        }
        if thread_distilled {
            outcome.threads_distilled += 1;
        }
    }
    if outcome.threads_distilled > 0 {
        RegulationSpan::Curation.emit("memory_distilled");
    }
    if outcome.extraction_failures > 0 || outcome.publication_failures > 0 {
        RegulationSpan::Curation.emit("memory_distillation_stalled");
    }
    outcome
}

/// Parse a watermark's `through` position — the `observed_at` of the newest
/// turn the pass distilled.
pub(crate) fn parse_watermark_through(h_mem: &HMem) -> Option<chrono::DateTime<chrono::Utc>> {
    h_mem
        .value
        .get("through")
        .and_then(|value| value.as_str())
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|parsed| parsed.with_timezone(&chrono::Utc))
}

/// The coverage a watermark proves: every turn strictly before `through`,
/// plus the turns at `through` whose ids the batch recorded. A timestamp
/// alone cannot distinguish a distilled boundary turn from a later turn
/// written in the same clock tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CoverageWatermark {
    pub(crate) through: chrono::DateTime<chrono::Utc>,
    pub(crate) boundary_ids: HashSet<String>,
}

impl CoverageWatermark {
    pub(crate) fn covers(&self, turn: &HMem) -> bool {
        turn.observed_at < self.through
            || (turn.observed_at == self.through
                && self.boundary_ids.contains(&turn.id.to_string()))
    }
}

/// Parse the full coverage proof. Watermarks written before `boundary_ids`
/// existed carry an empty set: their boundary turns stay pending (and are
/// re-distilled) rather than being presumed covered.
pub(crate) fn parse_watermark_coverage(h_mem: &HMem) -> Option<CoverageWatermark> {
    let through = parse_watermark_through(h_mem)?;
    let boundary_ids = h_mem
        .value
        .get("boundary_ids")
        .and_then(|value| value.as_array())
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Some(CoverageWatermark {
        through,
        boundary_ids,
    })
}

mod lessons;
use lessons::*;

#[cfg(test)]
pub(crate) mod tests;
