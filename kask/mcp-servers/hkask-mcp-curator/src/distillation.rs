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
            cadence_secs: parse_env_u64(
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

fn parse_env_u64(name: &str, default: u64) -> u64 {
    match std::env::var(name) {
        Ok(raw) => parse_u64_value(name, &raw, default),
        Err(_) => default,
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
        let through = match watermarks.as_slice() {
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

#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct MutableStateProvenance {
    source_locator: String,
    version_or_date: String,
}

#[derive(Debug, serde::Deserialize)]
struct LessonCandidate {
    entity: String,
    attribute: String,
    text: String,
    evidence: Vec<String>,
    #[serde(default)]
    mutable_state: Option<bool>,
    #[serde(default)]
    state_provenance: Option<MutableStateProvenance>,
}

fn has_mutable_state_markers(candidate: &LessonCandidate) -> bool {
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
struct LessonParseError {
    #[source]
    source: serde_json::Error,
}

fn parse_lessons(text: &str) -> Result<Vec<LessonCandidate>, LessonParseError> {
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
fn evidence_id_payload(raw: &str) -> &str {
    let trimmed = raw.trim();
    match trimmed.strip_prefix("h_mem_id:") {
        Some(payload) => payload.trim(),
        None => trimmed,
    }
}

fn recover_evidence_ids(candidate: &mut LessonCandidate, batch: &[&HMem]) {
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
fn levenshtein(a: &str, b: &str) -> usize {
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
struct PreparedLesson {
    h_mem: HMem,
    entity: String,
    attribute: String,
    text: String,
    recall_text: String,
}

fn prepare_lesson(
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
    // no claim beyond what those rows actually carry. Dimensions are
    // validated; terms are deduped and capped at the shared content-tag
    // bound. Structural-only sources contribute nothing.
    let mut evidence_dimensions: Vec<String> = Vec::new();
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
            for raw in &source_ontology.dimensions {
                if let Ok(dimension) = raw.parse::<hkask_types::Dimension>() {
                    let dimension = dimension.as_str().to_string();
                    if !evidence_dimensions.contains(&dimension) {
                        evidence_dimensions.push(dimension);
                    }
                }
            }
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
    // axis) sourced from the thread it distilled, answering why. Content
    // dimensions and candidate terms are inherited from the cited evidence,
    // never invented: structural-only sources stay structural-only.
    let mut ontology = hkask_types::HMemOntology::state(
        hkask_bridge_ontology::sepio::ASSERTION,
        Vec::new(),
        format!("curator-mcp:distillation:{thread_id}"),
    )
    .with_dimension(hkask_types::Dimension::Why);
    for dimension in evidence_dimensions {
        if !ontology.dimensions.contains(&dimension) {
            ontology.dimensions.push(dimension);
        }
    }
    if !evidence_terms.is_empty() {
        ontology.merge_tag_judgments(&[], &evidence_terms, None);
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
fn truncate_chars(text: &str, max: usize) -> String {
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

fn build_distillation_prompt(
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
        turns = serde_json::to_string_pretty(&turns_json).unwrap_or_default(),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::thread_turns::SHARED_TURN_PREFIX;
    use hkask_storage::database::sqlite::SqliteDriver;
    use hkask_types::InferenceError;
    use hkask_types::InferenceResult;
    use hkask_types::InferenceUsage;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;

    /// Distillation publishes only lessons that embedded (the
    /// embed-at-publish contract, therapy 2026-10-08 F002), so every test
    /// that expects publication needs the embedding model env resolved —
    /// the documented one-shot set_var pattern (crate header;
    /// tool_behavior.rs precedent). `Once` keeps it a single process-wide
    /// set; no other unit test in this binary reads the variable.
    static EMBEDDING_MODEL_ENV: std::sync::Once = std::sync::Once::new();
    pub(crate) fn ensure_embedding_model_env() {
        EMBEDDING_MODEL_ENV.call_once(|| {
            unsafe { std::env::set_var("HKASK_EMBEDDING_MODEL", "test-embedding-model") };
            // D100 Phase 2 (2026-11-06): private-marked rows embed through
            // the private leg's model — the distillation pin's private-marked
            // lesson needs it set alongside the configured model (the
            // one-shot pattern; a later test cannot unset a sibling's write).
            unsafe {
                std::env::set_var("HKASK_PRIVATE_EMBEDDING_MODEL", "ollama/test-private-model")
            };
        });
    }

    fn test_store() -> hkask_memory::MemoryStore {
        test_store_with_driver().0
    }

    fn test_store_with_driver() -> (
        hkask_memory::MemoryStore,
        Arc<dyn hkask_storage::DatabaseDriver>,
    ) {
        // The embedding-model env lives here, not only in `test_store()`: the
        // SQL-trigger atomicity tests call this variant directly and expect
        // real publication attempts. Under nextest each test runs in its own
        // process and cannot inherit a sibling's set_var — without this call
        // the embed gate failed before the trigger could fire, so
        // lesson_store_failure red-failed and watermark_failure passed
        // vacuously (embed-failure outcome equals the trigger-failure one).
        ensure_embedding_model_env();
        let driver = SqliteDriver::in_memory_driver();
        let h_mem_store = hkask_storage::HMemStore::from_driver(Arc::clone(&driver));
        let embedding_store = hkask_storage::EmbeddingStore::from_driver(
            Arc::clone(&driver),
            hkask_storage::embedding_dim(),
        )
        .expect("embedding store");
        (
            hkask_memory::MemoryStore::new(h_mem_store, embedding_store),
            driver,
        )
    }

    fn turn_h_mem(
        store: &hkask_memory::MemoryStore,
        thread_id: &str,
        user_input: &str,
        agent_response: &str,
        observed_at: chrono::DateTime<chrono::Utc>,
        webid: WebID,
    ) -> hkask_storage::HMemId {
        // The real chunk shape: a plain string with role prefixes inline.
        let h_mem = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}{thread_id}"),
            "chunk:0",
            serde_json::json!(format!("user: {user_input}\n\nassistant: {agent_response}")),
            webid,
        );
        let mut h_mem = h_mem;
        h_mem.observed_at = observed_at;
        store.store(h_mem).expect("store turn");
        // Re-read to get the id the store assigned.
        store
            .h_mems_by_entity_prefix(&format!("{SHARED_TURN_PREFIX}{thread_id}"))
            .expect("query turns")
            .into_iter()
            .find(|h| h.observed_at == observed_at)
            .map(|h| h.id)
            .expect("stored turn id")
    }

    /// A fixed embedding batch for the scripted ports — one 1024-wide
    /// vector per text, mirroring what the real embedding port returns.
    fn scripted_embedding_batch(texts: &[String]) -> hkask_types::EmbeddingBatch {
        hkask_types::EmbeddingBatch {
            vectors: texts.iter().map(|_| vec![0.25; 1024]).collect(),
            requested_model: "test-embedding-model".to_string(),
            actual_model: Some("test-embedding-model".to_string()),
            usage: InferenceUsage {
                prompt_tokens: 0,
                completion_tokens: 0,
                total_tokens: 0,
                reported: false,
            },
        }
    }

    /// Embedding impl shared by the scripted test ports: publication
    /// requires a working embed (the embed-at-publish contract, therapy
    /// 2026-10-08 F002), so every port used by a test that expects lessons
    /// to publish carries it.
    macro_rules! impl_scripted_embed {
        () => {
            fn embed<'a>(&'a self, _model: &str, texts: &[String]) -> hkask_types::EmbedFuture<'a> {
                let batch = scripted_embedding_batch(texts);
                Box::pin(async move { Ok(batch) })
            }

            fn embed_with_dimensions<'a>(
                &'a self,
                model: &str,
                texts: &[String],
                dimensions: Option<u32>,
            ) -> hkask_types::EmbedWithIdentityFuture<'a> {
                // Explicit width routing (not the trait default): lesson
                // publication recalls prior lessons through the width-bearing
                // path with the store's width, and the scripted batch embeds
                // at 1024 — a mismatch is a test bug, asserted here.
                if let Some(d) = dimensions {
                    debug_assert_eq!(d as usize, 1024);
                }
                self.embed_with_identity(model, texts)
            }
        };
    }

    /// Scripted distillation port: returns a fixed response for every
    /// `generate` call after `failures` transient errors; `embed` returns a
    /// fixed vector batch (publication requires it — the embed-at-publish
    /// contract, therapy 2026-10-08 F002).
    struct ScriptedDistillPort {
        response: String,
        failures: std::sync::atomic::AtomicUsize,
    }

    impl hkask_types::InferencePort for ScriptedDistillPort {
        impl_scripted_embed!();
        fn generate(
            &self,
            _prompt: &str,
            _parameters: &LLMParameters,
            _tools: Option<&[hkask_types::ChatToolDefinition]>,
        ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
        {
            // Decide (and count) the failure synchronously so the returned
            // future captures no reference to self.
            if self
                .failures
                .try_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |remaining| remaining.checked_sub(1),
                )
                .is_ok()
            {
                let error = InferenceError::Timeout("transient test failure".to_string());
                return Box::pin(async move { Err(error) });
            }
            let text = self.response.clone();
            Box::pin(async move { Ok(test_inference_result(text)) })
        }
    }

    /// One `InferenceResult` for the scripted test ports — the five ports
    /// below each carried a copy of this literal before the helper (the
    /// 2026-10-09 duplication-ratchet diagnosis measured three of those
    /// copies as net-new intra-file clusters).
    fn test_inference_result(text: String) -> InferenceResult {
        InferenceResult {
            text,
            model: "test-model".to_string(),
            usage: InferenceUsage {
                prompt_tokens: 0,
                completion_tokens: 0,
                total_tokens: 0,
                reported: false,
            },
            finish_reason: "stop".to_string(),
            tool_calls: Vec::new(),
            reasoning: None,
        }
    }

    /// Port with a bounded failing embed path (the F002 pin): `generate`
    /// always works; `embed` errors for the first `embed_failures` calls
    /// then succeeds — publication must block on the failures and retry
    /// with the watermark unadvanced.
    struct FlakyEmbedPort {
        response: String,
        embed_failures: std::sync::atomic::AtomicUsize,
    }

    impl hkask_types::InferencePort for FlakyEmbedPort {
        fn generate(
            &self,
            _prompt: &str,
            _parameters: &LLMParameters,
            _tools: Option<&[hkask_types::ChatToolDefinition]>,
        ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
        {
            let text = self.response.clone();
            Box::pin(async move { Ok(test_inference_result(text)) })
        }

        fn embed<'a>(&'a self, _model: &str, texts: &[String]) -> hkask_types::EmbedFuture<'a> {
            if self
                .embed_failures
                .try_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |remaining| remaining.checked_sub(1),
                )
                .is_ok()
            {
                let error = hkask_types::EmbeddingGenerationError::Connection(
                    "transient test embed failure".to_string(),
                );
                return Box::pin(async move { Err(error) });
            }
            let batch = scripted_embedding_batch(texts);
            Box::pin(async move { Ok(batch) })
        }

        fn embed_with_dimensions<'a>(
            &'a self,
            model: &str,
            texts: &[String],
            dimensions: Option<u32>,
        ) -> hkask_types::EmbedWithIdentityFuture<'a> {
            // Explicit width routing (not the trait default): publication
            // passes the store's width; delegate to this port's
            // failure-counting `embed` (the F002 pin — transient embed
            // failures block publication and retry) via the identity
            // default. The scripted batch embeds at 1024 — a request
            // mismatch is a test bug, asserted here.
            if let Some(d) = dimensions {
                debug_assert_eq!(d as usize, 1024);
            }
            self.embed_with_identity(model, texts)
        }
    }

    fn lesson_response(entity: &str, attribute: &str, text: &str, evidence: &[&str]) -> String {
        let evidence: Vec<String> = evidence.iter().map(|id| id.to_string()).collect();
        serde_json::json!([{
            "entity": entity,
            "attribute": attribute,
            "text": text,
            "evidence": evidence,
            "mutable_state": false,
            "state_provenance": null,
        }])
        .to_string()
    }

    /// A never-failing scripted port answering `response` — the common
    /// fixture of the publication tests. The failure-counting variant
    /// constructs `ScriptedDistillPort` explicitly.
    fn scripted_port(response: String) -> ScriptedDistillPort {
        ScriptedDistillPort {
            response,
            failures: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// A prompt-recording per-call-responses port starting at call zero —
    /// the fixture of the batching tests.
    fn scripted_responses(responses: Vec<String>) -> ScriptedResponsesPort {
        ScriptedResponsesPort {
            responses,
            calls: std::sync::atomic::AtomicUsize::new(0),
            prompts: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// The common distillation pass: default idle window, one-hour scan
    /// cutoff, no revisit threads, and the test model override. The
    /// failure-injection and model-routing tests call `distill_store`
    /// directly for their varying windows and models.
    async fn distill_default(
        store: &hkask_memory::MemoryStore,
        port: &impl hkask_types::InferencePort,
        webid: WebID,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DistillationOutcome {
        distill_store(
            store,
            port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("test-model"),
            Some("ollama/test-private-classifier"),
        )
        .await
    }

    /// The failure-injection pass: a 60-second idle window and the epoch
    /// scan cutoff, so the seeded turn is idle-eligible and the scan sees
    /// everything. The retry call varies `now` and its revisit thread, so
    /// it stays an explicit `distill_store`.
    async fn distill_from_epoch(
        store: &hkask_memory::MemoryStore,
        port: &impl hkask_types::InferencePort,
        webid: WebID,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DistillationOutcome {
        distill_store(
            store,
            port,
            webid,
            now,
            60,
            chrono::DateTime::from_timestamp(0, 0).expect("epoch"),
            &[],
            Some("test-model"),
            None,
        )
        .await
    }

    /// expect: "A lesson-store failure cannot mark its source turns as distilled."
    #[tokio::test]
    async fn lesson_store_failure_does_not_advance_the_watermark() {
        let (store, driver) = test_store_with_driver();
        let webid = WebID::new();
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "atomic-publication",
            "What must be durable?",
            "Lessons before acknowledgment.",
            now - chrono::Duration::hours(2),
            webid,
        );
        driver
            .execute_batch(
                "CREATE TRIGGER fail_distilled_lesson \
                 BEFORE INSERT ON hmems \
                 WHEN NEW.entity = 'atomic-failure-lesson' \
                 BEGIN SELECT RAISE(FAIL, 'injected lesson failure'); END;",
            )
            .expect("install failure trigger");
        let port = scripted_port(lesson_response(
            "atomic-failure-lesson",
            "publication_order",
            "The watermark follows durable lessons.",
            &[&turn_id.to_string()],
        ));

        let outcome = distill_from_epoch(&store, &port, webid, now).await;

        assert_eq!(outcome.lessons_inserted, 0);
        assert_eq!(outcome.publication_failures, 1);
        assert!(
            outcome.threads_pending.contains_key("atomic-publication"),
            "the failed batch must remain pending for retry"
        );
        assert!(
            store
                .h_mems_by_entity_prefix("curator:distilled:atomic-publication")
                .expect("query watermarks")
                .is_empty(),
            "the source turns must not be acknowledged before their lesson is durable"
        );

        driver
            .execute_batch("DROP TRIGGER fail_distilled_lesson;")
            .expect("remove failure trigger");
        let recovered = distill_store(
            &store,
            &port,
            webid,
            now + chrono::Duration::minutes(1),
            60,
            chrono::DateTime::from_timestamp(0, 0).expect("epoch"),
            &["atomic-publication".to_string()],
            Some("test-model"),
            None,
        )
        .await;

        assert_eq!(recovered.lessons_inserted, 1);
        assert_eq!(recovered.publication_failures, 0);
        assert_eq!(
            store
                .h_mems_by_entity_prefix("atomic-failure-lesson")
                .expect("query lessons")
                .len(),
            1,
            "retry publishes the lesson exactly once"
        );
        assert_eq!(
            store
                .h_mems_by_entity_prefix("curator:distilled:atomic-publication")
                .expect("query watermarks")
                .len(),
            1,
            "retry publishes one watermark after the lesson"
        );
    }

    /// expect: "A failing watermark rolls back lessons published by the real distillation path."
    #[tokio::test]
    async fn watermark_failure_rolls_back_the_distillation_batch() {
        let (store, driver) = test_store_with_driver();
        let webid = WebID::new();
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "watermark-rollback",
            "What does the watermark prove?",
            "That the lesson committed with it.",
            now - chrono::Duration::hours(2),
            webid,
        );
        driver
            .execute_batch(
                "CREATE TRIGGER fail_distillation_watermark \
                 BEFORE INSERT ON hmems \
                 WHEN NEW.entity = 'curator:distilled:watermark-rollback' \
                 BEGIN SELECT RAISE(FAIL, 'injected watermark failure'); END;",
            )
            .expect("install watermark failure trigger");
        let port = scripted_port(lesson_response(
            "watermark-rollback-lesson",
            "atomicity",
            "Lesson and watermark share one commit.",
            &[&turn_id.to_string()],
        ));

        let outcome = distill_from_epoch(&store, &port, webid, now).await;

        assert_eq!(outcome.lessons_inserted, 0);
        assert_eq!(outcome.publication_failures, 1);
        assert!(outcome.threads_pending.contains_key("watermark-rollback"));
        assert!(
            store
                .h_mems_by_entity_prefix("watermark-rollback-lesson")
                .expect("query lessons")
                .is_empty(),
            "the lesson inserted before the failing watermark must roll back"
        );
        assert!(
            store
                .h_mems_by_entity_prefix("curator:distilled:watermark-rollback")
                .expect("query watermarks")
                .is_empty()
        );
    }

    /// Records the model override each `generate_with_model` call
    /// receives, then answers with `response` — pins the distillation
    /// pass's model routing (the port default is reasoning-mandatory and
    /// rejects the pass's non-thinking parameters, the five-day total
    /// failure the 2026-09-09 repair ends).
    struct ModelRecordingPort {
        response: String,
        seen_model: std::sync::Mutex<Vec<Option<String>>>,
    }

    impl hkask_types::InferencePort for ModelRecordingPort {
        impl_scripted_embed!();
        fn generate(
            &self,
            _prompt: &str,
            _parameters: &LLMParameters,
            _tools: Option<&[hkask_types::ChatToolDefinition]>,
        ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
        {
            // If distillation regresses to the model-less `generate`, the
            // routing pin below fails with this visible error.
            Box::pin(async move {
                Err(InferenceError::Timeout(
                    "distillation must call generate_with_model, not generate".to_string(),
                ))
            })
        }

        fn generate_with_model(
            &self,
            _prompt: &str,
            _parameters: &LLMParameters,
            model_override: Option<&str>,
            _tools: Option<&[hkask_types::ChatToolDefinition]>,
        ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
        {
            self.seen_model
                .lock()
                .expect("model recorder mutex")
                .push(model_override.map(str::to_string));
            let text = self.response.clone();
            Box::pin(async move { Ok(test_inference_result(text)) })
        }
    }

    /// The 2026-09-09 wiring repair: distillation routes its extraction
    /// call to the configured non-thinking model, never the port default.
    #[tokio::test]
    async fn distill_store_routes_extraction_to_the_configured_model() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t-model",
            "please proceed",
            "done — all green",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = ModelRecordingPort {
            response: lesson_response(
                "probe-entity",
                "probe-attribute",
                "probe lesson",
                &[&turn_id.to_string()],
            ),
            seen_model: std::sync::Mutex::new(Vec::new()),
        };
        let outcome = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("OpenRouter/z-ai/glm-5.2"),
            None,
        )
        .await;
        assert_eq!(outcome.lessons_inserted, 1);
        assert_eq!(
            port.seen_model.lock().expect("recorder mutex").as_slice(),
            &[Some("OpenRouter/z-ai/glm-5.2".to_string())],
            "the extraction call must carry the configured model override"
        );
    }

    /// The refuse-on-None ruling (operator 2026-10-09, the d58fd87b class):
    /// an unset classifier model refuses the pass — never a silent fallback
    /// to the port-default chat model (which can be thinking-mandatory →
    /// every batch failed per pass). The refusal holds the cursor
    /// (scan_failed) so un-distilled turns stay visible to a healed pass,
    /// and makes no generate call.
    #[tokio::test]
    async fn distill_store_refuses_without_a_model_and_never_serves_the_default() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        turn_h_mem(
            &store,
            "t-refuse",
            "please proceed",
            "done — all green",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = ModelRecordingPort {
            response: lesson_response(
                "refused-entity",
                "refused-attribute",
                "must never be distilled without a model",
                &["00000000-0000-0000-0000-000000000000"],
            ),
            seen_model: std::sync::Mutex::new(Vec::new()),
        };
        let outcome = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            None,
            None,
        )
        .await;
        assert!(
            outcome.scan_failed,
            "an unset model must refuse the pass (the cursor must not advance past \
             un-distilled turns)"
        );
        assert!(
            port.seen_model.lock().expect("recorder mutex").is_empty(),
            "no generate call on refusal — the default chat model is never served"
        );
        assert_eq!(outcome.lessons_inserted, 0);
    }

    /// A generate failure is counted as an extraction failure so the
    /// stalled-pass regulation span has a real signal, and the thread
    /// stays pending for retry (watermark not advanced).
    #[tokio::test]
    async fn extraction_failures_are_counted_and_the_thread_stays_pending() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        turn_h_mem(
            &store,
            "t-fail",
            "please proceed",
            "done — all green",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = ScriptedDistillPort {
            failures: std::sync::atomic::AtomicUsize::new(1),
            response: "[]".to_string(),
        };
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.extraction_failures, 1);
        assert_eq!(outcome.threads_distilled, 0);
        assert!(
            outcome.threads_pending.contains_key("t-fail"),
            "the failed thread must stay pending for the next pass"
        );
    }

    /// Fails on the Nth `generate` call (1-based), succeeds otherwise —
    /// pins the batch loop's partial-failure semantics: a mid-thread
    /// batch failure must leave earlier batches covered and later turns
    /// pending.
    struct CallCountingPort {
        response: String,
        fail_on_call: usize,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl hkask_types::InferencePort for CallCountingPort {
        impl_scripted_embed!();
        fn generate(
            &self,
            _prompt: &str,
            _parameters: &LLMParameters,
            _tools: Option<&[hkask_types::ChatToolDefinition]>,
        ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
        {
            let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if call == self.fail_on_call {
                return Box::pin(async move {
                    Err(InferenceError::Timeout(
                        "scripted batch failure".to_string(),
                    ))
                });
            }
            let text = self.response.clone();
            Box::pin(async move { Ok(test_inference_result(text)) })
        }
    }

    /// Store `count` turns for one thread, one per second, and return
    /// their ids oldest-first.
    fn seed_turns(
        store: &hkask_memory::MemoryStore,
        thread_id: &str,
        count: usize,
        webid: WebID,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Vec<hkask_storage::HMemId> {
        (0..count)
            .map(|offset| {
                turn_h_mem(
                    store,
                    thread_id,
                    &format!("user: turn {offset}"),
                    &format!("assistant: response {offset}"),
                    now - chrono::Duration::seconds(600) + chrono::Duration::seconds(offset as i64),
                    webid,
                )
            })
            .collect()
    }

    /// The 2026-09-09 coverage repair: a thread with more pending turns
    /// than one prompt holds is distilled in oldest-first batches, each
    /// batch advancing its own watermark — every turn is shown to the
    /// model exactly once before the watermark covering it advances
    /// (the single-prompt form marked early turns extracted without ever
    /// showing them, then the forgetting pass deleted them as covered).
    #[tokio::test]
    async fn long_threads_distill_in_batches_with_per_batch_watermarks() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turns = seed_turns(&store, "t-batch", 15, webid, now);
        // Two batches extract two DISTINCT lessons — the dedup guard
        // (therapy 2026-10-08 F001) skips identical re-extractions, so the
        // batching intent (every turn shown exactly once, per-batch
        // watermarks) is pinned with different texts per batch.
        let port = scripted_responses(vec![
            lesson_response(
                "batch-entity",
                "batch-attribute",
                "batch lesson one",
                &[&turns[11].to_string()],
            ),
            lesson_response(
                "batch-entity",
                "batch-attribute",
                "batch lesson two",
                &[&turns[14].to_string()],
            ),
        ]);
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.threads_examined, 1);
        assert_eq!(outcome.threads_distilled, 1);
        assert_eq!(
            outcome.lessons_inserted, 2,
            "both batches (12 turns + 3 turns) must extract"
        );
        assert_eq!(outcome.extraction_failures, 0);
        let watermarks = store
            .h_mems_by_entity_prefix("curator:distilled:t-batch")
            .expect("watermarks");
        assert_eq!(
            watermarks.len(),
            1,
            "each successful batch must atomically replace the prior coverage marker"
        );
        let turn15 = store
            .h_mems_by_entity_prefix("curator:thread:t-batch")
            .expect("turns")
            .into_iter()
            .find(|h| {
                h.observed_at
                    == now - chrono::Duration::seconds(600) + chrono::Duration::seconds(14)
            })
            .expect("turn 15");
        assert_eq!(
            parse_watermark_through(&watermarks[0]),
            Some(turn15.observed_at),
            "the one surviving watermark must cover the thread's newest turn"
        );
    }

    /// Multiple markers are invalid latest-only control state. Distillation
    /// leaves the thread pending and neither calls inference nor rewrites them.
    #[tokio::test]
    async fn distillation_rejects_multiple_watermarks_for_one_thread() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turns = seed_turns(&store, "t-duplicate-markers", 1, webid, now);
        for offset in [700, 650] {
            let mut watermark = HMem::new_fixture(
                "curator:distilled:t-duplicate-markers",
                "distilled_through",
                serde_json::json!({
                    "through": (now - chrono::Duration::seconds(offset)).to_rfc3339(),
                    "turns": 1
                }),
                webid,
            );
            watermark.observed_at = now - chrono::Duration::seconds(offset);
            store.store(watermark).expect("seed duplicate watermark");
        }
        let port = CallCountingPort {
            response: lesson_response(
                "should-not-publish",
                "fact",
                "duplicate control state must block publication",
                &[&turns[0].to_string()],
            ),
            fail_on_call: 0,
            calls: std::sync::atomic::AtomicUsize::new(0),
        };

        let outcome = distill_default(&store, &port, webid, now).await;
        assert!(outcome.threads_pending.contains_key("t-duplicate-markers"));
        assert_eq!(outcome.lessons_inserted, 0);
        assert_eq!(
            port.calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "inference must not run against invalid control state"
        );
        assert_eq!(
            store
                .h_mems_by_entity_prefix("curator:distilled:t-duplicate-markers")
                .expect("watermarks")
                .len(),
            2,
            "distillation does not reconcile invalid marker state"
        );
    }

    /// A mid-thread batch failure leaves earlier batches covered (their
    /// watermarks stand) and the failed batch's turns pending — the next
    /// pass re-covers exactly the remainder, not the whole thread.
    #[tokio::test]
    async fn batch_failure_keeps_earlier_batches_covered_and_remaining_pending() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turns = seed_turns(&store, "t-partial", 15, webid, now);
        let failing = CallCountingPort {
            response: lesson_response(
                "partial-entity",
                "partial-attribute",
                "partial lesson",
                &[&turns[0].to_string()],
            ),
            fail_on_call: 2,
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let outcome = distill_default(&store, &failing, webid, now).await;
        assert_eq!(outcome.extraction_failures, 1);
        assert_eq!(
            outcome.threads_distilled, 0,
            "a partial thread is not distilled"
        );
        assert!(outcome.threads_pending.contains_key("t-partial"));
        let watermarks = store
            .h_mems_by_entity_prefix("curator:distilled:t-partial")
            .expect("watermarks");
        assert_eq!(
            watermarks.len(),
            1,
            "only the succeeded batch advanced a watermark"
        );
        let covered = parse_watermark_through(&watermarks[0]).expect("through");
        let turn12 = store
            .h_mems_by_entity_prefix("curator:thread:t-partial")
            .expect("turns")
            .into_iter()
            .find(|h| {
                h.observed_at
                    == now - chrono::Duration::seconds(600) + chrono::Duration::seconds(11)
            })
            .expect("turn 12");
        assert_eq!(covered, turn12.observed_at);

        // Second pass with a working port: only the 3 remaining turns are
        // pending — one batch, covering the thread's newest turn.
        let working = CallCountingPort {
            response: lesson_response(
                "partial-entity",
                "partial-attribute",
                "partial lesson two",
                &[&turns[14].to_string()],
            ),
            fail_on_call: 0,
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let second = distill_default(&store, &working, webid, now).await;
        assert_eq!(second.threads_distilled, 1);
        assert_eq!(second.lessons_inserted, 1);
        assert_eq!(
            working.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the retry must process only the 3 remaining turns, not the whole thread"
        );
        let turn15 = store
            .h_mems_by_entity_prefix("curator:thread:t-partial")
            .expect("turns")
            .into_iter()
            .find(|h| {
                h.observed_at
                    == now - chrono::Duration::seconds(600) + chrono::Duration::seconds(14)
            })
            .expect("turn 15");
        let watermarks_after = store
            .h_mems_by_entity_prefix("curator:distilled:t-partial")
            .expect("watermarks");
        assert_eq!(
            watermarks_after.len(),
            1,
            "retry must replace the earlier partial-coverage marker"
        );
        assert!(
            watermarks_after
                .iter()
                .filter_map(parse_watermark_through)
                .any(|through| through == turn15.observed_at),
            "the retry's watermark must cover the thread's newest turn"
        );
    }

    /// Returns scripted per-call responses and records every prompt —
    /// pins the cross-batch dedup context: later batch prompts must carry
    /// earlier batches' lessons (entity slug + text) so the model neither
    /// re-extracts them nor drifts the slug.
    struct ScriptedResponsesPort {
        responses: Vec<String>,
        calls: std::sync::atomic::AtomicUsize,
        prompts: std::sync::Mutex<Vec<String>>,
    }

    impl hkask_types::InferencePort for ScriptedResponsesPort {
        impl_scripted_embed!();
        fn generate(
            &self,
            prompt: &str,
            _parameters: &LLMParameters,
            _tools: Option<&[hkask_types::ChatToolDefinition]>,
        ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
        {
            let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let text = self
                .responses
                .get(call)
                .cloned()
                .unwrap_or_else(|| "[]".to_string());
            self.prompts
                .lock()
                .expect("prompt recorder mutex")
                .push(prompt.to_string());
            Box::pin(async move { Ok(test_inference_result(text)) })
        }
    }

    /// The 2026-09-09 audit's root-cause fix: lessons extracted by an
    /// earlier batch appear in later batch prompts with an explicit
    /// do-not-re-extract instruction — without this, each batch
    /// independently rediscovered the same fact under a fresh entity
    /// slug (239 same-thread near-duplicate pairs measured).
    #[tokio::test]
    async fn prior_lessons_reach_later_batch_prompts() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turns = seed_turns(&store, "t-prior", 15, webid, now);
        let port = scripted_responses(vec![
            lesson_response(
                "prior-slug-entity",
                "prior-attribute",
                "prior lesson text",
                &[&turns[0].to_string()],
            ),
            "[]".to_string(),
        ]);
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.lessons_inserted, 1);
        let prompts = port.prompts.lock().expect("prompts").clone();
        assert_eq!(prompts.len(), 2, "a 15-turn thread distills in two batches");
        assert!(
            !prompts[0].contains("Lessons already extracted"),
            "the first batch has no prior lessons"
        );
        assert!(
            prompts[1].contains("Lessons already extracted"),
            "the second batch must see the first batch's lessons"
        );
        assert!(
            prompts[1].contains("prior-slug-entity"),
            "the prior lesson's entity slug must appear so the model reuses it"
        );
        assert!(
            prompts[1].contains("Do NOT re-extract"),
            "the dedup instruction must be explicit"
        );
    }

    /// Existing lessons from an earlier distillation pass must seed the same
    /// key-reuse context as lessons from an earlier batch in the current pass.
    /// Otherwise a later turn in a long-lived thread mints a fresh slug for an
    /// already-known lesson after every restart.
    #[tokio::test]
    async fn prior_cross_pass_lessons_reach_the_next_prompt() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t-cross-pass",
            "remember the stable publication contract",
            "the same entity key should be reused",
            now - chrono::Duration::seconds(600),
            webid,
        );
        store
            .store(
                HMem::new_fixture(
                    "stable-publication-contract",
                    "key-reuse",
                    serde_json::json!({
                        "text": "Reuse the stable publication key across passes.",
                        "evidence": [turn_id.to_string()],
                        "source_thread": "t-cross-pass"
                    }),
                    webid,
                )
                .with_confidence(hkask_types::Confidence::new(0.5)),
            )
            .expect("seed prior lesson");
        let port = scripted_responses(vec!["[]".to_string()]);

        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.extraction_failures, 0);
        let prompts = port.prompts.lock().expect("prompts");
        assert_eq!(prompts.len(), 1);
        assert!(
            prompts[0].contains("stable-publication-contract"),
            "cross-pass prior lesson key must be available for exact reuse"
        );
        assert!(prompts[0].contains("Do NOT re-extract"));
    }

    /// expect: "Mutable implementation status never becomes a timeless lesson without source and version provenance."
    /// [P8] Motivating: Semantic Grounding — current state needs an authority and validity point.
    /// [P2] Constraining: Transparent Imperfection — missing provenance is skipped and surfaced.
    /// pre: the model marks a candidate mutable_state but omits state_provenance
    /// post: the candidate is skipped and no lesson h_mem is published
    #[tokio::test]
    async fn mutable_state_lesson_without_provenance_is_rejected() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t-mutable-state",
            "the server currently has five tools",
            "store this current implementation status",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = scripted_port(
            serde_json::json!([{
                "entity": "server-tool-count",
                "attribute": "current-count",
                "text": "The server currently exposes five tools.",
                "evidence": [turn_id.to_string()],
                "mutable_state": true
            }])
            .to_string(),
        );

        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.lessons_inserted, 0);
        assert_eq!(outcome.lessons_skipped, 1);
        assert!(
            store
                .h_mems_by_entity_prefix("server-tool-count")
                .expect("query")
                .is_empty(),
            "unproven mutable status must not be published"
        );
    }

    /// FR-4 (D-2): a lesson distilled from private-marked turn chunks
    /// carries their origin — the batch derivation in `distill_store` is
    /// private if ANY source chunk is private (fail-closed), and the mark
    /// was stamped at the turn-completion ingest seam, never by the model
    /// (the lesson JSON offers no field to claim).
    #[tokio::test]
    async fn a_lesson_from_private_marked_turns_lands_private() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();

        // A private-marked turn chunk — the shape the turn-completion
        // ingest writes for a D100-marked thread. The mark must taint the
        // lesson distilled from it.
        let private_turn = {
            let h_mem = HMem::new_fixture(
                &format!("{SHARED_TURN_PREFIX}t-private-origin"),
                "chunk:0",
                serde_json::json!(
                    "user: work on the private leg\n\nassistant: a distilled lesson follows"
                ),
                webid,
            )
            .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
            let mut h_mem = h_mem;
            h_mem.observed_at = now - chrono::Duration::seconds(600);
            store.store(h_mem).expect("store private turn");
            store
                .h_mems_by_entity_prefix(&format!("{SHARED_TURN_PREFIX}t-private-origin"))
                .expect("query turns")
                .into_iter()
                .find(|h| h.observed_at == now - chrono::Duration::seconds(600))
                .expect("stored private turn")
        };

        let port = scripted_port(
            serde_json::json!([{
                "entity": "private-origin-lesson",
                "attribute": "privacy-taint",
                "text": "Lessons distilled from private turns stay private.",
                "evidence": [private_turn.id.to_string()],
                "mutable_state": false
            }])
            .to_string(),
        );

        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(
            outcome.lessons_inserted, 1,
            "the lesson published — outcome: {outcome:?}"
        );
        let lessons = store
            .h_mems_by_entity_prefix("private-origin-lesson")
            .expect("query lessons");
        assert_eq!(lessons.len(), 1, "one lesson published");
        assert_eq!(
            lessons[0].inference_provenance,
            hkask_types::InferenceProvenance::PrivateInference,
            "a lesson distilled from private-marked turn chunks inherits the \
             private mark — it must not recall into public contexts"
        );
    }

    /// CU-19 (b): the distillation batch prompt carries the turns' content —
    /// a batch holding private-marked turns generates through the private
    /// leg's LOCAL classifier model only, never the configured cloud
    /// classifier (the D100 never-widen rule).
    #[tokio::test]
    async fn a_private_batch_extracts_through_the_private_classifier_model() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let private_turn = {
            let h_mem = HMem::new_fixture(
                &format!("{SHARED_TURN_PREFIX}t-private-model"),
                "chunk:0",
                serde_json::json!("user: private work\n\nassistant: a private lesson follows"),
                webid,
            )
            .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
            let mut h_mem = h_mem;
            h_mem.observed_at = now - chrono::Duration::seconds(600);
            let id = h_mem.id;
            store.store(h_mem).expect("store private turn");
            id
        };
        let port = ModelRecordingPort {
            response: lesson_response(
                "private-probe-entity",
                "private-probe-attribute",
                "a private lesson",
                &[&private_turn.to_string()],
            ),
            seen_model: std::sync::Mutex::new(Vec::new()),
        };
        let outcome = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("OpenRouter/z-ai/glm-5.2"),
            Some("ollama/test-private-classifier"),
        )
        .await;
        assert_eq!(
            outcome.lessons_inserted, 1,
            "the lesson published: {outcome:?}"
        );
        let seen = port.seen_model.lock().expect("seen").clone();
        assert_eq!(
            seen,
            vec![Some("ollama/test-private-classifier".to_string())],
            "a private batch generates through the private classifier model only (CU-19 b): {seen:?}"
        );
    }

    /// CU-19 (b): with no private classifier model configured, a private
    /// batch is SKIPPED with a surfaced count — zero generate calls (the
    /// content never reaches the configured cloud classifier), the thread
    /// held pending, its watermark unadvanced (the turns are never
    /// forgettable without proof of extraction).
    #[tokio::test]
    async fn a_private_batch_without_a_private_model_is_skipped_surfaced() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        {
            let h_mem = HMem::new_fixture(
                &format!("{SHARED_TURN_PREFIX}t-private-skip"),
                "chunk:0",
                serde_json::json!("user: more private work\n\nassistant: another private lesson"),
                webid,
            )
            .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
            let mut h_mem = h_mem;
            h_mem.observed_at = now - chrono::Duration::seconds(600);
            store.store(h_mem).expect("store private turn");
        };
        let port = ModelRecordingPort {
            response: "[]".to_string(),
            seen_model: std::sync::Mutex::new(Vec::new()),
        };
        let outcome = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("OpenRouter/z-ai/glm-5.2"),
            None,
        )
        .await;
        assert_eq!(
            outcome.private_batches_skipped, 1,
            "the skip is surfaced in the outcome, never silent: {outcome:?}"
        );
        assert_eq!(outcome.lessons_inserted, 0, "{outcome:?}");
        assert_eq!(outcome.threads_distilled, 0, "{outcome:?}");
        assert!(
            outcome.threads_pending.contains_key("t-private-skip"),
            "the skipped thread stays pending: {outcome:?}"
        );
        let seen = port.seen_model.lock().expect("seen").clone();
        assert!(
            seen.is_empty(),
            "zero generate calls — the private content never reaches the configured cloud classifier: {seen:?}"
        );
        assert!(
            store
                .h_mems_by_entity_prefix(WATERMARK_PREFIX)
                .expect("query watermarks")
                .is_empty(),
            "no distillation watermark is written for a skipped private thread — its turns are never forgettable without proof of extraction"
        );
    }

    /// Omitted classification, false-labeling an obvious status claim, and
    /// fabricated non-empty provenance are all fail-closed publication errors.
    #[tokio::test]
    async fn mutable_state_contract_rejects_omission_false_label_and_fabricated_provenance() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t-mutable-adversarial",
            "verified actual/file.rs at commit real123",
            "the server currently exposes five tools",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = scripted_port(
            serde_json::json!([
                {
                    "entity": "unclassified-lesson",
                    "attribute": "invariant",
                    "text": "A candidate omitted the required state classification.",
                    "evidence": [turn_id.to_string()]
                },
                {
                    "entity": "server-tool-count",
                    "attribute": "current-count",
                    "text": "The server currently exposes five tools.",
                    "evidence": [turn_id.to_string()],
                    "mutable_state": false,
                    "state_provenance": null
                },
                {
                    "entity": "server-tool-count-fabricated",
                    "attribute": "current-count",
                    "text": "The server currently exposes five tools.",
                    "evidence": [turn_id.to_string()],
                    "mutable_state": true,
                    "state_provenance": {
                        "source_locator": "invented/file.rs",
                        "version_or_date": "fake999"
                    }
                }
            ])
            .to_string(),
        );

        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.lessons_inserted, 0);
        assert_eq!(outcome.lessons_skipped, 3);
    }

    /// A source- and version-bound mutable-state lesson remains admissible
    /// and preserves that provenance in its durable value.
    #[tokio::test]
    async fn mutable_state_lesson_with_provenance_is_preserved() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t-mutable-provenance",
            "verified kask/file.rs at commit abc123",
            "the server currently exposes five tools",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = scripted_port(
            serde_json::json!([{
                "entity": "server-tool-count",
                "attribute": "current-count",
                "text": "At commit abc123 the server exposes five tools.",
                "evidence": [turn_id.to_string()],
                "mutable_state": true,
                "state_provenance": {
                    "source_locator": "kask/file.rs",
                    "version_or_date": "abc123"
                }
            }])
            .to_string(),
        );

        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.lessons_inserted, 1);
        let stored = store
            .h_mems_by_entity_prefix("server-tool-count")
            .expect("query");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].value["mutable_state"].as_bool(), Some(true));
        assert_eq!(
            stored[0].value["state_provenance"]["source_locator"].as_str(),
            Some("kask/file.rs")
        );
        assert_eq!(
            stored[0].value["state_provenance"]["version_or_date"].as_str(),
            Some("abc123")
        );
        let recall_text = stored[0].value["recall_text"]
            .as_str()
            .expect("mutable lesson carries provenance-bearing recall text");
        assert!(recall_text.contains("kask/file.rs"));
        assert!(recall_text.contains("abc123"));
    }

    /// Corrupted evidence IDs are recovered against the batch's actual
    /// turn IDs (unique match within edit distance 3); an id with no
    /// near match stays rejected — the validation backstop is unchanged
    /// for genuinely wrong citations.
    #[tokio::test]
    async fn corrupted_evidence_ids_are_recovered_against_the_batch() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turns = seed_turns(&store, "t-evidence", 5, webid, now);
        // A character-level corruption of a real turn id: truncated by 2
        // chars — parse fails, edit distance 2 from the real id, far from
        // every other id.
        let full_id = turns[0].to_string();
        let corrupted: String = full_id.chars().take(34).collect();
        assert!(corrupted.parse::<hkask_storage::HMemId>().is_err());
        let response = serde_json::json!([
            {
                "entity": "recovered-entity",
                "attribute": "recovered-attribute",
                "text": "lesson with a corrupted citation",
                "evidence": [corrupted],
                "mutable_state": false,
                "state_provenance": null,
            },
            {
                "entity": "bogus-entity",
                "attribute": "bogus-attribute",
                "text": "lesson with a bogus citation",
                "evidence": ["totally-bogus-id"],
                "mutable_state": false,
                "state_provenance": null,
            }
        ])
        .to_string();
        let port = scripted_port(response);
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(
            outcome.lessons_inserted, 1,
            "the corrupted-citation lesson must be recovered and inserted"
        );
        assert_eq!(
            outcome.lessons_skipped, 1,
            "the bogus-citation lesson must stay rejected"
        );
        let stored = store
            .h_mems_by_entity_prefix("recovered-entity")
            .expect("query");
        assert_eq!(stored.len(), 1);
        let evidence = stored[0]
            .value
            .get("evidence")
            .and_then(|value| value.as_array())
            .expect("evidence array");
        assert_eq!(
            evidence[0].as_str().expect("evidence id"),
            full_id,
            "the stored lesson must cite the recovered real turn id"
        );
    }

    /// The extractor sees passage objects keyed by `h_mem_id` and may echo
    /// that key as a prefix on the UUID value. Recovery must unwrap exactly
    /// this model-added label before matching against the batch; validation
    /// still resolves the resulting bare UUID against the batch membership
    /// gate, so a prefixed out-of-batch UUID stays rejected.
    #[tokio::test]
    async fn h_mem_id_prefixed_evidence_is_unwrapped_against_the_batch() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turns = seed_turns(&store, "t-prefixed-evidence", 2, webid, now);
        let prefixed = format!("h_mem_id:{}", turns[0]);
        let prefixed_out_of_batch = "h_mem_id:00000000-0000-0000-0000-000000000000".to_string();
        assert!(prefixed.parse::<hkask_storage::HMemId>().is_err());
        let response = serde_json::json!([
            {
                "entity": "prefixed-evidence-entity",
                "attribute": "prefixed-evidence-attribute",
                "text": "lesson whose citation carries the JSON key as a prefix",
                "evidence": [prefixed],
                "mutable_state": false,
                "state_provenance": null,
            },
            {
                "entity": "prefixed-out-of-batch-entity",
                "attribute": "prefixed-evidence-attribute",
                "text": "lesson whose prefixed citation is outside the batch",
                "evidence": [prefixed_out_of_batch],
                "mutable_state": false,
                "state_provenance": null,
            }
        ])
        .to_string();
        let port = scripted_port(response);
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(
            outcome.lessons_inserted, 1,
            "the in-batch prefixed citation must be recovered and inserted: {outcome:?}"
        );
        assert_eq!(
            outcome.lessons_skipped, 1,
            "the out-of-batch prefixed citation must stay rejected: {outcome:?}"
        );
        let stored = store
            .h_mems_by_entity_prefix("prefixed-evidence-entity")
            .expect("query");
        assert_eq!(stored.len(), 1);
        let evidence = stored[0]
            .value
            .get("evidence")
            .and_then(|value| value.as_array())
            .expect("evidence array");
        assert_eq!(
            evidence[0].as_str().expect("evidence id"),
            turns[0].to_string(),
            "the stored lesson must cite the bare canonical turn id"
        );
        assert!(
            store
                .h_mems_by_entity_prefix("prefixed-out-of-batch-entity")
                .expect("query out-of-batch entity")
                .is_empty(),
            "prefix normalization must not bypass the batch-membership gate"
        );
    }

    #[tokio::test]
    async fn distillation_pass_inserts_lessons_and_watermark() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t1",
            "ok - nothing in that was in functional language so its a fail",
            "Goal scored not-achieved — Brier 0.81.",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = scripted_port(lesson_response(
            "operator-reporting-standard",
            "report_language",
            "Reports lead with what the user can now do, in functional language.",
            &[&turn_id.to_string()],
        ));
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.threads_examined, 1);
        assert_eq!(outcome.threads_distilled, 1);
        assert_eq!(outcome.lessons_inserted, 1);
        // The lesson exists at the 0.5 floor, Shared visibility.
        let lessons = store
            .h_mems_by_entity_prefix("operator-reporting-standard")
            .expect("query lessons");
        assert_eq!(lessons.len(), 1);
        assert_eq!(lessons[0].confidence.value(), 0.5);
        assert_eq!(lessons[0].attribute, "report_language");
        // The watermark exists and names the distilled turn.
        let watermarks = store
            .h_mems_by_entity_prefix("curator:distilled:t1")
            .expect("query watermarks");
        assert_eq!(watermarks.len(), 1);
        assert_eq!(watermarks[0].attribute, "distilled_through");
        assert_eq!(
            parse_watermark_through(&watermarks[0]),
            Some(now - chrono::Duration::seconds(600))
        );
    }

    /// Therapy 2026-10-08 F001 pin: a lesson identical (entity+attribute+text)
    /// to one already in the store is skipped, not republished — the extract
    /// path previously inserted without checking (decision-gating written 3x
    /// identical, twice within 8 seconds).
    #[tokio::test]
    async fn duplicate_lesson_against_the_store_is_skipped_not_republished() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t-dedup-store",
            "the fix-first regime applies to every tool slice",
            "understood — implement, pin, verify live",
            now - chrono::Duration::seconds(600),
            webid,
        );
        // Seed the store with the lesson a previous pass (or another
        // thread's distillation) already published.
        let existing = HMem::new_fixture(
            "user-preference-fix-first",
            "action-orientation",
            serde_json::json!({
                "text": "The user expects the fix-first regime applied consistently.",
                "recall_text": "The user expects the fix-first regime applied consistently.",
                "evidence": [turn_id.to_string()],
                "source_thread": "t-dedup-store",
                "mutable_state": false,
                "state_provenance": null,
            }),
            webid,
        )
        .with_confidence(hkask_types::Confidence::new(0.5));
        store.store(existing).expect("seed existing lesson");

        let port = ScriptedDistillPort {
            failures: std::sync::atomic::AtomicUsize::new(0),
            response: lesson_response(
                "user-preference-fix-first",
                "action-orientation",
                "The user expects the fix-first regime applied consistently.",
                &[&turn_id.to_string()],
            ),
        };
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(
            outcome.lessons_inserted, 0,
            "the duplicate must not publish"
        );
        assert_eq!(
            outcome.lessons_skipped, 1,
            "the duplicate is counted as skipped"
        );
        let lessons = store
            .h_mems_by_entity_prefix("user-preference-fix-first")
            .expect("query lessons");
        assert_eq!(lessons.len(), 1, "exactly one row — the seeded original");
    }

    /// Therapy 2026-10-08 F001 pin: two identical candidates in ONE
    /// extraction batch publish once (measured live: an identical pair
    /// written 8 seconds apart).
    #[tokio::test]
    async fn duplicate_lessons_within_one_batch_publish_once() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t-dedup-batch",
            "pause the refactor pending a ruling",
            "paused until the functional ruling lands",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let one = serde_json::json!({
            "entity": "decision-gating",
            "attribute": "functional-ruling-for-design-changes",
            "text": "Pause architectural changes involving new scope until an explicit functional ruling is obtained.",
            "evidence": [turn_id.to_string()],
            "mutable_state": false,
            "state_provenance": null,
        });
        let port = ScriptedDistillPort {
            failures: std::sync::atomic::AtomicUsize::new(0),
            response: serde_json::json!([one, one]).to_string(),
        };
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.lessons_inserted, 1, "one lesson publishes");
        assert_eq!(outcome.lessons_skipped, 1, "the twin is counted as skipped");
        let lessons = store
            .h_mems_by_entity_prefix("decision-gating")
            .expect("query lessons");
        assert_eq!(lessons.len(), 1, "exactly one row for the lesson");
    }

    /// Therapy 2026-10-09 wiring pin (card 7d17d334): a non-canonical
    /// entity key skips at the per-candidate gate instead of failing the
    /// whole batch's atomic publication. The store's canonical-key gate
    /// (card ba0ac90d) rejects the batch — the watermark never advances
    /// and the thread's distillation stalls forever, because every pass
    /// re-extracts the same turns. The drifted shape is the live one
    /// ('program-management | ledger-driven-prioritization|net-line-targeting',
    /// measured 2026-10-09).
    #[tokio::test]
    async fn non_canonical_entity_keys_skip_without_stalling_the_batch() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t-canonical-gate",
            "prioritize refactors by the net-lines ledger",
            "negative-ledger clusters run mechanically first",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let good = serde_json::json!({
            "entity": "program-management",
            "attribute": "ledger-driven-prioritization",
            "text": "Prioritize refactoring work by its net-lines ledger impact.",
            "evidence": [turn_id.to_string()],
            "mutable_state": false,
            "state_provenance": null,
        });
        let drifted = serde_json::json!({
            "entity": "program-management | ledger-driven-prioritization|net-line-targeting",
            "attribute": "net-line-targeting",
            "text": "Target clusters that drive the total line count negative.",
            "evidence": [turn_id.to_string()],
            "mutable_state": false,
            "state_provenance": null,
        });
        let port = ScriptedDistillPort {
            failures: std::sync::atomic::AtomicUsize::new(0),
            response: serde_json::json!([drifted, good]).to_string(),
        };
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(
            outcome.lessons_inserted, 1,
            "the canonical lesson publishes — the drifted twin must not stall it"
        );
        assert_eq!(
            outcome.lessons_skipped, 1,
            "the non-canonical candidate is counted as skipped"
        );
        assert_eq!(
            outcome.publication_failures, 0,
            "the store gate never sees the bad key — no batch stall"
        );
        assert!(
            !outcome.threads_pending.contains_key("t-canonical-gate"),
            "the thread distills — no permanent pending stall"
        );
        let lessons = store
            .h_mems_by_entity_prefix("program-management")
            .expect("query lessons");
        assert_eq!(lessons.len(), 1, "exactly one row — the canonical key");
        assert_eq!(
            lessons[0].attribute, "ledger-driven-prioritization",
            "the surviving row is the canonical lesson"
        );
        assert!(
            !store
                .h_mems_by_entity_prefix("curator:distilled:t-canonical-gate")
                .expect("query watermarks")
                .is_empty(),
            "the watermark advanced past the batch"
        );
    }

    /// The extraction prompt states the canonical key form — the
    /// prior-lessons list displays `- {entity} | {attribute}:`, and
    /// without an explicit canonical instruction the model mimics the
    /// display separator into the key (the live drift source).
    #[test]
    fn distillation_prompt_states_the_canonical_key_form() {
        let prompt = build_distillation_prompt("t-prompt-shape", &[], &[]);
        assert!(
            prompt.contains("no spaces, no pipes, no uppercase"),
            "the return shape names the canonical slug form; got: {prompt}"
        );
    }

    /// Therapy 2026-10-08 F002 pin: embedding failure blocks lesson
    /// publication — the batch is retried with the watermark unadvanced, so
    /// no lesson lands invisible to curator_semantic_search (the prior
    /// publish-then-embed ordering left 27 rows embedding-invisible).
    #[tokio::test]
    async fn embedding_failure_blocks_lesson_publication_and_retries_next_pass() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t-embed-block",
            "the installer fix needs the tag",
            "tagged on main with the fix",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = FlakyEmbedPort {
            response: lesson_response(
                "release-hygiene",
                "tag-main-parity",
                "Installer fixes land on main with a tag, never only on a branch.",
                &[&turn_id.to_string()],
            ),
            embed_failures: std::sync::atomic::AtomicUsize::new(1),
        };
        // First pass: the embed fails — nothing publishes, no watermark.
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(
            outcome.lessons_inserted, 0,
            "no lesson publishes without its embedding"
        );
        assert_eq!(outcome.publication_failures, 1);
        assert!(
            outcome.threads_pending.contains_key("t-embed-block"),
            "the thread stays pending for retry"
        );
        assert!(
            store
                .h_mems_by_entity_prefix("release-hygiene")
                .expect("query lessons")
                .is_empty(),
            "no lesson row landed"
        );
        assert!(
            store
                .h_mems_by_entity_prefix("curator:distilled:t-embed-block")
                .expect("query watermarks")
                .is_empty(),
            "the watermark did not advance"
        );

        // Second pass: the embed works — the lesson publishes WITH its
        // embedding (the retry re-extracts because the watermark never
        // covered the turn).
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(
            outcome.lessons_inserted, 1,
            "the retry publishes the lesson"
        );
        let lessons = store
            .h_mems_by_entity_prefix("release-hygiene")
            .expect("query lessons");
        assert_eq!(lessons.len(), 1);
        let passage =
            hkask_memory::semantic_passage_for_h_mem(&lessons[0]).expect("canonical passage");
        assert!(
            store
                .has_embedding_for_passage("release-hygiene", &passage)
                .expect("embedding check"),
            "the published lesson is semantically visible"
        );
    }

    #[tokio::test]
    async fn distillation_pass_is_additive_only() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        // Pre-existing memories the pass must not touch.
        for entity in ["company:aapl", "company:msft", "note:keep"] {
            store
                .store(HMem::new_fixture(
                    entity,
                    "fact",
                    serde_json::json!("stable"),
                    webid,
                ))
                .expect("seed h_mem");
        }
        let before: Vec<(String, String, serde_json::Value)> =
            ["company:aapl", "company:msft", "note:keep"]
                .iter()
                .flat_map(|entity| {
                    store
                        .h_mems_by_entity_prefix(entity)
                        .expect("query before")
                        .into_iter()
                        .map(|h| (h.entity.to_string(), h.attribute, h.value))
                })
                .collect();
        let before_count = store.h_mem_count().expect("count before");
        let turn_id = turn_h_mem(
            &store,
            "t1",
            "please proceed with A",
            "Closing the memory distillation loop.",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = ScriptedDistillPort {
            failures: std::sync::atomic::AtomicUsize::new(0),
            response: lesson_response(
                "distillation-decision",
                "option",
                "Operator chose additive auto-distillation.",
                &[&turn_id.to_string()],
            ),
        };
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.lessons_inserted, 1);
        // Every pre-existing h_mem is byte-identical.
        let after: Vec<(String, String, serde_json::Value)> =
            ["company:aapl", "company:msft", "note:keep"]
                .iter()
                .flat_map(|entity| {
                    store
                        .h_mems_by_entity_prefix(entity)
                        .expect("query after")
                        .into_iter()
                        .map(|h| (h.entity.to_string(), h.attribute, h.value))
                })
                .collect();
        assert_eq!(before, after);
        // The store only grew: 3 seeds + 1 turn + 1 lesson + 1 watermark.
        let after_count = store.h_mem_count().expect("count after");
        assert_eq!(after_count, before_count + 3);
    }

    #[tokio::test]
    async fn distillation_pass_respects_watermark() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let turn_id = turn_h_mem(
            &store,
            "t1",
            "first turn",
            "first response",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let port = ScriptedDistillPort {
            failures: std::sync::atomic::AtomicUsize::new(0),
            response: lesson_response(
                "subject",
                "lesson",
                "A durable lesson.",
                &[&turn_id.to_string()],
            ),
        };
        let first = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(first.lessons_inserted, 1);
        // Second pass over the same turns (since = epoch): the watermark
        // filters every turn — no duplicate lessons, no duplicate watermarks.
        let second = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            chrono::DateTime::from_timestamp(0, 0).expect("epoch"),
            &[],
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(second.threads_distilled, 0);
        assert_eq!(second.lessons_inserted, 0);
        let lessons = store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons");
        assert_eq!(lessons.len(), 1);
        let watermarks = store
            .h_mems_by_entity_prefix("curator:distilled:t1")
            .expect("query watermarks");
        assert_eq!(watermarks.len(), 1);
    }

    #[tokio::test]
    async fn distillation_pass_skips_active_threads() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        // Newest turn is 10s old — inside the 300s idle window.
        turn_h_mem(
            &store,
            "t1",
            "still typing",
            "still responding",
            now - chrono::Duration::seconds(10),
            webid,
        );
        let port = ScriptedDistillPort {
            failures: std::sync::atomic::AtomicUsize::new(0),
            response: "[]".to_string(),
        };
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.threads_examined, 1);
        assert_eq!(outcome.threads_distilled, 0);
        assert_eq!(outcome.lessons_inserted, 0);
        assert!(
            store
                .h_mems_by_entity_prefix("curator:distilled:t1")
                .expect("query watermarks")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn distillation_pass_rejects_unknown_evidence() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        turn_h_mem(
            &store,
            "t1",
            "turn text",
            "response text",
            now - chrono::Duration::seconds(600),
            webid,
        );
        let bogus = "00000000-0000-0000-0000-000000000000";
        let port = ScriptedDistillPort {
            failures: std::sync::atomic::AtomicUsize::new(0),
            response: lesson_response(
                "subject",
                "lesson",
                "A lesson citing nothing real.",
                &[bogus],
            ),
        };
        let outcome = distill_default(&store, &port, webid, now).await;
        assert_eq!(outcome.lessons_inserted, 0);
        assert_eq!(outcome.lessons_skipped, 1);
        // The thread was examined and its watermark advanced — a bad model
        // response must not wedge the thread into an infinite retry.
        assert_eq!(outcome.threads_distilled, 1);
        assert!(
            store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .is_empty()
        );
    }

    #[test]
    fn distillation_config_parses_values_with_warn_on_malformed() {
        // Pure parse: malformed values fall back to the default.
        assert_eq!(
            parse_u64_value("HKASK_MEMORY_DISTILLATION_CADENCE_SECS", "120", 600),
            120
        );
        assert_eq!(
            parse_u64_value("HKASK_MEMORY_DISTILLATION_CADENCE_SECS", " 240 ", 600),
            240
        );
        assert_eq!(
            parse_u64_value("HKASK_MEMORY_DISTILLATION_CADENCE_SECS", "soon", 600),
            600
        );
        assert_eq!(
            parse_u64_value("HKASK_MEMORY_DISTILLATION_IDLE_SECS", "-5", 300),
            300
        );
    }

    /// A parseable u64 outside chrono's `TimeDelta` range must fall back
    /// to the default, not wrap negative or panic `Duration::seconds`.
    #[test]
    fn distillation_config_parse_rejects_out_of_range_idle() {
        assert_eq!(
            parse_idle_secs_value("18446744073709551615"),
            DEFAULT_DISTILLATION_IDLE_SECS
        );
        assert_eq!(
            parse_idle_secs_value("9223372036854775807"),
            DEFAULT_DISTILLATION_IDLE_SECS
        );
        assert_eq!(parse_idle_secs_value("300"), 300);
    }

    /// The distillation prompt presents each chunk's plain-string value as
    /// its text — role prefixes inline, no envelope.
    #[test]
    fn distillation_prompt_reads_chunk_text_as_content() {
        let webid = hkask_types::WebID::new();
        let h_mem = HMem::new_fixture(
            "curator:thread:t1",
            "chunk:0",
            serde_json::json!("user: please review the design"),
            webid,
        );
        let prompt = build_distillation_prompt("t1", &[&h_mem], &[]);
        assert!(
            prompt.contains("user: please review the design"),
            "the chunk's text must appear in the prompt verbatim"
        );
    }

    // ---- Pending-work revisit through the production cursor ----

    fn curator_db_with_memory(
        store: hkask_memory::MemoryStore,
    ) -> (Arc<CuratorDb>, Arc<hkask_memory::MemoryStore>) {
        let store = Arc::new(store);
        let db = Arc::new(CuratorDb::from_stores(crate::CuratorStores {
            regulation_store: None,
            memory: Some(Arc::clone(&store)),
        }));
        (db, store)
    }

    /// A thread skipped as active at one pass is distilled by a later
    /// pass once idle — no new turn, no restart. Pre-fix, the cursor
    /// advanced past the thread's turns and no later pass ever saw them.
    #[tokio::test]
    async fn later_pass_distills_thread_that_went_idle_without_a_new_turn() {
        let (db, store) = curator_db_with_memory(test_store());
        let webid = WebID::from_persona(b"curator");
        let turn_id = turn_h_mem(
            &store,
            "t1",
            "active conversation",
            "mid-flight response",
            chrono::Utc::now() - chrono::Duration::seconds(10),
            webid,
        );
        let port = ScriptedDistillPort {
            response: lesson_response(
                "subject",
                "lesson",
                "Distilled once idle.",
                &[&turn_id.to_string()],
            ),
            failures: std::sync::atomic::AtomicUsize::new(0),
        };
        let mut cursor = DistillationCursor::new();
        // Pass 1: the thread is active (newest turn 10s old) — skipped,
        // carried as pending.
        let pass1_now = chrono::Utc::now() + chrono::Duration::seconds(1);
        let first = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass1_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(first.threads_examined, 1);
        assert_eq!(first.threads_distilled, 0);
        assert_eq!(first.threads_pending.len(), 1);
        // Pass 2 (no new turn, no restart): the thread is idle — distilled.
        let pass2_now = pass1_now + chrono::Duration::seconds(400);
        let second = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass2_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(
            second.threads_distilled, 1,
            "an idle thread must be distilled by a later pass"
        );
        assert_eq!(second.lessons_inserted, 1);
        assert_eq!(second.threads_pending.len(), 0);
        assert_eq!(
            store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .len(),
            1
        );
        assert_eq!(
            store
                .h_mems_by_entity_prefix("curator:distilled:t1")
                .expect("query watermarks")
                .len(),
            1
        );
    }

    /// A direct caller passing an out-of-range idle threshold must not
    /// panic or distill an active thread: the pass skips fail-safe.
    #[tokio::test]
    async fn out_of_range_idle_skips_the_pass_without_panic() {
        let (db, store) = curator_db_with_memory(test_store());
        let webid = WebID::from_persona(b"curator");
        let turn_id = turn_h_mem(
            &store,
            "t1",
            "active conversation",
            "mid-flight response",
            chrono::Utc::now() - chrono::Duration::seconds(10),
            webid,
        );
        let port = ScriptedDistillPort {
            response: lesson_response(
                "subject",
                "lesson",
                "Distilled once idle.",
                &[&turn_id.to_string()],
            ),
            failures: std::sync::atomic::AtomicUsize::new(0),
        };
        let mut cursor = DistillationCursor::new();
        let outcome = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            chrono::Utc::now(),
            u64::MAX,
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(outcome.threads_examined, 0);
        assert_eq!(outcome.threads_distilled, 0);
        assert_eq!(outcome.lessons_inserted, 0);
    }

    /// A transient inference failure before the watermark advances is
    /// retried on the next pass; the retry succeeds and distills once.
    #[tokio::test]
    async fn transient_inference_failure_is_retried_on_the_next_pass() {
        let (db, store) = curator_db_with_memory(test_store());
        let webid = WebID::from_persona(b"curator");
        let turn_id = turn_h_mem(
            &store,
            "t1",
            "question",
            "answer",
            chrono::Utc::now() - chrono::Duration::seconds(600),
            webid,
        );
        let port = ScriptedDistillPort {
            response: lesson_response(
                "subject",
                "lesson",
                "Learned on retry.",
                &[&turn_id.to_string()],
            ),
            failures: std::sync::atomic::AtomicUsize::new(1),
        };
        let mut cursor = DistillationCursor::new();
        let pass1_now = chrono::Utc::now() + chrono::Duration::seconds(1);
        let first = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass1_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(first.threads_distilled, 0);
        assert!(first.threads_pending.contains_key("t1"));
        assert!(
            store
                .h_mems_by_entity_prefix("curator:distilled:t1")
                .expect("query watermarks")
                .is_empty()
        );
        // Next pass: inference succeeds — the thread is retried and distilled.
        let pass2_now = pass1_now + chrono::Duration::seconds(60);
        let second = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass2_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(second.threads_distilled, 1, "failed thread must be retried");
        assert_eq!(second.lessons_inserted, 1);
        assert_eq!(
            store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .len(),
            1
        );
    }

    /// Control: a distilled thread is not re-examined once the cursor
    /// has moved past it (no replay), and a genuinely new turn is picked up
    /// by the scan window (real cursor progression).
    #[tokio::test]
    async fn cursor_progresses_and_successful_work_is_not_replayed() {
        let (db, store) = curator_db_with_memory(test_store());
        let webid = WebID::from_persona(b"curator");
        let t1_turn = turn_h_mem(
            &store,
            "t1",
            "first thread",
            "response",
            chrono::Utc::now() - chrono::Duration::seconds(600),
            webid,
        );
        // Each thread extracts a DISTINCT lesson — the dedup guard
        // (therapy 2026-10-08 F001) skips identical cross-thread
        // re-extractions, so the cursor intent (no replay of t1, t2 picked
        // up) is pinned with different texts per thread. The second
        // response is filled in below, once t2's turn id exists.
        let mut port = ScriptedResponsesPort {
            responses: vec![
                lesson_response(
                    "subject",
                    "lesson",
                    "Once per thread.",
                    &[&t1_turn.to_string()],
                ),
                String::new(),
            ],
            calls: std::sync::atomic::AtomicUsize::new(0),
            prompts: std::sync::Mutex::new(Vec::new()),
        };
        let mut cursor = DistillationCursor::new();
        let pass1_now = chrono::Utc::now();
        let first = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass1_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(first.threads_distilled, 1);
        // A new turn is OBSERVED after pass 1 — ahead of the cursor.
        let t2_turn = turn_h_mem(
            &store,
            "t2",
            "second thread",
            "response",
            pass1_now + chrono::Duration::seconds(60),
            webid,
        );
        port.responses[1] = lesson_response(
            "subject",
            "lesson",
            "Twice is a pattern.",
            &[&t2_turn.to_string()],
        );
        let pass2_now = pass1_now + chrono::Duration::seconds(400);
        let second = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass2_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        // Only the new thread is examined: t1 is behind the cursor and not
        // pending — successful work is not replayed.
        assert_eq!(second.threads_examined, 1);
        assert_eq!(second.threads_distilled, 1);
        // One lesson per thread and one watermark per thread — no duplicates.
        assert_eq!(
            store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .len(),
            2
        );
        assert_eq!(
            store
                .h_mems_by_entity_prefix("curator:distilled:t1")
                .expect("query t1 watermarks")
                .len(),
            1
        );
        assert_eq!(
            store
                .h_mems_by_entity_prefix("curator:distilled:t2")
                .expect("query t2 watermarks")
                .len(),
            1
        );
    }

    /// A pass that cannot read the store must not advance the cursor —
    /// turns stored before the outage stay visible to the healed pass.
    #[tokio::test]
    async fn scan_failure_does_not_advance_the_cursor() {
        let (db, store) = curator_db_with_memory(test_store());
        let webid = WebID::from_persona(b"curator");
        let turn_id = turn_h_mem(
            &store,
            "t1",
            "before outage",
            "response",
            chrono::Utc::now() - chrono::Duration::seconds(600),
            webid,
        );
        let port = ScriptedDistillPort {
            response: lesson_response(
                "subject",
                "lesson",
                "Seen after healing.",
                &[&turn_id.to_string()],
            ),
            failures: std::sync::atomic::AtomicUsize::new(0),
        };
        // A DB whose memory store is unavailable (the outage).
        let down_db = Arc::new(CuratorDb::from_stores(crate::CuratorStores::empty()));
        let mut cursor = DistillationCursor::new();
        let pass1_now = chrono::Utc::now() + chrono::Duration::seconds(1);
        let first = run_pass(
            &down_db,
            &port,
            webid,
            &mut cursor,
            pass1_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        assert!(first.scan_failed);
        // The healed pass must still see the pre-outage turn: the cursor
        // did not advance past it.
        let pass2_now = pass1_now + chrono::Duration::seconds(60);
        let second = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass2_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(
            second.threads_distilled, 1,
            "pre-outage turn must stay visible after the store heals"
        );
        assert_eq!(second.lessons_inserted, 1);
    }

    /// The pending set is bounded — overflow evicts the longest-pending
    /// cohort with a warn, and the newest pending thread survives (it is
    /// still distilled once idle).
    #[tokio::test]
    async fn pending_threads_are_bounded_with_explicit_eviction() {
        let (db, store) = curator_db_with_memory(test_store());
        let webid = WebID::from_persona(b"curator");
        let port = ScriptedDistillPort {
            response: "[]".to_string(),
            failures: std::sync::atomic::AtomicUsize::new(0),
        };
        let mut cursor = DistillationCursor::new();
        // Fill the pending set: MAX_PENDING_THREADS active threads.
        let pass1_now = chrono::Utc::now();
        // Zero-padded ids: the watermark and turn reads are entity-PREFIX
        // queries, so unpadded t1 would collide with t10..t127.
        for index in 0..MAX_PENDING_THREADS {
            turn_h_mem(
                &store,
                &format!("t{index:03}"),
                "active",
                "response",
                chrono::Utc::now() - chrono::Duration::seconds(10),
                webid,
            );
        }
        let first = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass1_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(first.threads_pending.len(), MAX_PENDING_THREADS);
        assert_eq!(cursor.pending.len(), MAX_PENDING_THREADS);
        // One more active thread, observed after pass 1, overflows the set.
        turn_h_mem(
            &store,
            "t-new",
            "active",
            "response",
            pass1_now + chrono::Duration::seconds(30),
            webid,
        );
        let pass2_now = pass1_now + chrono::Duration::seconds(60);
        let second = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass2_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        // All 129 examined threads are still active: the pass reports one
        // more pending thread than the bound before the cursor evicts.
        assert_eq!(second.threads_pending.len(), MAX_PENDING_THREADS + 1);
        assert_eq!(
            cursor.pending.len(),
            MAX_PENDING_THREADS,
            "pending set must stay bounded"
        );
        assert!(
            cursor.pending.contains_key("t-new"),
            "the newest pending thread survives eviction"
        );
        // The survivors (including t-new) are distilled once idle — the
        // eviction dropped exactly one thread of the oldest cohort.
        let pass3_now = pass2_now + chrono::Duration::seconds(400);
        let third = run_pass(
            &db,
            &port,
            webid,
            &mut cursor,
            pass3_now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(third.threads_distilled, MAX_PENDING_THREADS);
        assert_eq!(third.threads_pending.len(), 0);
        assert!(
            !store
                .h_mems_by_entity_prefix("curator:distilled:t-new")
                .expect("query t-new watermarks")
                .is_empty(),
            "the newest pending thread must be distilled once idle"
        );
    }

    /// Control, post-2026-09-09 repair: the first pass scans from the
    /// oldest stored turn (durable recovery) — never a bounded window —
    /// so a restart cannot permanently miss undistilled threads. Covered
    /// threads are skipped by the per-thread watermark check, and the
    /// forgetting pass bounds the turn store to the forgetting horizon.
    #[test]
    fn first_pass_scan_recovers_from_durable_state() {
        let now = chrono::Utc::now();
        let cursor = DistillationCursor::new();
        assert_eq!(
            cursor.scan_since(now),
            chrono::DateTime::from_timestamp(0, 0).expect("epoch is valid"),
            "first pass must scan from the beginning — the watermark check skips covered threads"
        );
        let mut advanced = cursor;
        advanced.merge(
            &DistillationOutcome {
                threads_examined: 1,
                ..DistillationOutcome::default()
            },
            now,
        );
        assert_eq!(
            advanced.scan_since(now),
            now,
            "subsequent passes scan from the previous pass time"
        );
    }

    /// The timer lesson applied to distillation: the spawned timer actually
    /// fires — first tick skipped, first pass one interval in — and
    /// distills an idle thread end to end.
    #[tokio::test(start_paused = true)]
    async fn distillation_timer_fires_after_the_first_interval_and_distills() {
        let (db, store) = curator_db_with_memory(test_store());
        let webid = WebID::from_persona(b"curator");
        let turn_id = turn_h_mem(
            &store,
            "t1",
            "timer question",
            "timer answer",
            chrono::Utc::now() - chrono::Duration::seconds(600),
            webid,
        );
        let port = Arc::new(ScriptedDistillPort {
            response: lesson_response(
                "subject",
                "lesson",
                "Distilled by the timer.",
                &[&turn_id.to_string()],
            ),
            failures: std::sync::atomic::AtomicUsize::new(0),
        });
        spawn_distillation_timer(
            Arc::clone(&db),
            port,
            webid,
            DistillationConfig {
                cadence_secs: 60,
                idle_secs: 0,
                model: Some("test-model".to_string()),
                private_model: None,
            },
        );
        // Before the first interval: nothing.
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        assert!(
            store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .is_empty()
        );
        // One interval in: the pass fires and distills.
        tokio::time::sleep(std::time::Duration::from_secs(31)).await;
        for _ in 0..100 {
            if !store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .is_empty()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(
            store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .len(),
            1
        );
        assert_eq!(
            store
                .h_mems_by_entity_prefix("curator:distilled:t1")
                .expect("query watermarks")
                .len(),
            1
        );
    }

    /// A cadence longer than one hour is honored — the obsolete
    /// 3600s poll clamp silently shortened it.
    #[tokio::test(start_paused = true)]
    async fn distillation_timer_honors_cadences_longer_than_one_hour() {
        let (db, store) = curator_db_with_memory(test_store());
        let webid = WebID::from_persona(b"curator");
        let turn_id = turn_h_mem(
            &store,
            "t1",
            "cadence question",
            "cadence answer",
            chrono::Utc::now() - chrono::Duration::seconds(600),
            webid,
        );
        let port = Arc::new(ScriptedDistillPort {
            response: lesson_response(
                "subject",
                "lesson",
                "Distilled on cadence.",
                &[&turn_id.to_string()],
            ),
            failures: std::sync::atomic::AtomicUsize::new(0),
        });
        spawn_distillation_timer(
            Arc::clone(&db),
            port,
            webid,
            DistillationConfig {
                cadence_secs: 7200,
                idle_secs: 0,
                model: Some("test-model".to_string()),
                private_model: None,
            },
        );
        // One hour in: the old clamp would have fired a pass here.
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        assert!(
            store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .is_empty(),
            "a 7200s cadence must not fire a pass at 3600s"
        );
        // At the configured cadence: the pass fires.
        tokio::time::sleep(std::time::Duration::from_secs(3601)).await;
        for _ in 0..100 {
            if !store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .is_empty()
            {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(
            store
                .h_mems_by_entity_prefix("subject")
                .expect("query lessons")
                .len(),
            1
        );
    }

    /// S042-F01: when a mixed-provenance thread spans multiple batches and the
    /// earlier PrivateInference batch is skipped because `private_model` is None,
    /// distillation MUST break out of the thread's batch loop so a later
    /// PublicProvider batch never advances `curator:distilled:{thread_id}` past
    /// the un-extracted private turns (which `forget_distilled_threads` would
    /// otherwise hard-delete).
    #[tokio::test]
    async fn skipped_private_batch_halts_watermark_and_forgetting_preserves_turns() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();

        // Chunk 0 (oldest): PrivateInference. Chunks 1..13: PublicProvider.
        // MAX_TURNS_PER_PROMPT = 12, so Batch 1 = [0..12] (PrivateInference)
        // and Batch 2 = [12] (PublicProvider).
        for idx in 0..13usize {
            let mut h_mem = HMem::new_fixture(
                &format!("{SHARED_TURN_PREFIX}t-mixed-batches"),
                &format!("chunk:{idx}"),
                serde_json::json!(format!("user: turn {idx}\n\nassistant: reply {idx}")),
                webid,
            );
            if idx == 0 {
                h_mem = h_mem
                    .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
            }
            h_mem.observed_at = now - chrono::Duration::seconds(600 - idx as i64);
            store.store(h_mem).expect("store turn chunk");
        }

        let port = ModelRecordingPort {
            response: "[]".to_string(),
            seen_model: std::sync::Mutex::new(Vec::new()),
        };
        let outcome = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("test-model"),
            None,
        )
        .await;

        assert_eq!(outcome.private_batches_skipped, 1, "{outcome:?}");
        assert_eq!(outcome.threads_distilled, 0, "{outcome:?}");
        assert!(
            outcome.threads_pending.contains_key("t-mixed-batches"),
            "thread must remain pending: {outcome:?}"
        );
        assert!(
            port.seen_model.lock().expect("seen").is_empty(),
            "Batch 2 must not execute after Batch 1 was skipped"
        );
        assert!(
            store
                .h_mems_by_entity("curator:distilled:t-mixed-batches")
                .expect("query watermarks")
                .is_empty(),
            "no watermark may advance past un-extracted private turns"
        );

        let forgotten = crate::forgetting::forget_distilled_threads(
            &store,
            now + chrono::Duration::days(30),
            7,
        )
        .expect("forgetting pass");
        assert_eq!(
            forgotten.turns_deleted, 0,
            "forgetting must not delete un-extracted turns: {forgotten:?}"
        );
        assert_eq!(
            store
                .h_mems_by_entity(&format!("{SHARED_TURN_PREFIX}t-mixed-batches"))
                .expect("query surviving turns")
                .len(),
            13,
            "all 13 chunks including un-extracted private chunk 0 must survive"
        );
    }

    /// A turn written after a pass but carrying the watermark's exact
    /// `observed_at` is excluded by the strict `>` pending filter, yet the
    /// forgetting pass treats `observed_at <= through` as covered and deletes
    /// it. This is the boundary case the timestamp watermark cannot
    /// distinguish from a distilled turn.
    #[tokio::test]
    async fn a_turn_at_the_watermark_timestamp_is_not_forgotten_undistilled() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let boundary = now - chrono::Duration::seconds(600);

        let turn_a = turn_h_mem(&store, "t-boundary", "first", "reply", boundary, webid);
        let port = ScriptedDistillPort {
            response: lesson_response(
                "subject",
                "lesson",
                "The first turn was distilled.",
                &[&turn_a.to_string()],
            ),
            failures: std::sync::atomic::AtomicUsize::new(0),
        };
        let first = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(first.threads_distilled, 1, "{first:?}");

        // Written after the pass, but with the watermark's exact timestamp.
        let mut turn_b = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}t-boundary"),
            "chunk:1",
            serde_json::json!("user: second\n\nassistant: reply"),
            webid,
        );
        turn_b.observed_at = boundary;
        store.store(turn_b).expect("store boundary turn");
        let turn_b_id = store
            .h_mems_by_entity(&format!("{SHARED_TURN_PREFIX}t-boundary"))
            .expect("query boundary turns")
            .into_iter()
            .find(|turn| {
                turn.value
                    .as_str()
                    .is_some_and(|text| text.contains("second"))
            })
            .map(|turn| turn.id)
            .expect("boundary turn id");

        let second = distill_store(
            &store,
            &port,
            webid,
            now + chrono::Duration::seconds(1),
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(
            second.threads_distilled, 1,
            "the boundary turn must be re-distilled, not skipped: {second:?}"
        );
        let watermark = store
            .h_mems_by_entity("curator:distilled:t-boundary")
            .expect("query watermark")
            .into_iter()
            .find(|h_mem| h_mem.attribute == "distilled_through")
            .expect("watermark row");
        let coverage = parse_watermark_coverage(&watermark).expect("coverage");
        assert!(
            coverage.boundary_ids.contains(&turn_b_id.to_string()),
            "the replacement watermark must keep the boundary turn covered: {coverage:?}"
        );

        let forgotten = crate::forgetting::forget_distilled_threads(
            &store,
            now + chrono::Duration::days(30),
            7,
        )
        .expect("forgetting pass");
        assert_eq!(
            forgotten.turns_deleted, 2,
            "both turns are now proven distilled and may be forgotten: {forgotten:?}"
        );
    }

    /// A watermark written before `boundary_ids` existed proves only the
    /// strictly-before-`through` turns. Its boundary turns must not be
    /// forgotten before a scan re-distills them and records their ids.
    #[tokio::test]
    async fn legacy_watermark_boundary_turns_are_redistilled_before_forgetting() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let boundary = now - chrono::Duration::seconds(600);

        let mut legacy = HMem::new_fixture(
            &format!("{WATERMARK_PREFIX}t-legacy"),
            "distilled_through",
            serde_json::json!({"through": boundary.to_rfc3339(), "turns": 1}),
            webid,
        );
        legacy.observed_at = now - chrono::Duration::days(30);
        store.store(legacy).expect("seed legacy watermark");

        let turn_a = turn_h_mem(&store, "t-legacy", "first", "reply", boundary, webid);
        let mut turn_b = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}t-legacy"),
            "chunk:1",
            serde_json::json!("user: second\n\nassistant: reply"),
            webid,
        );
        turn_b.observed_at = boundary;
        store.store(turn_b).expect("store boundary turn");
        let turn_b_id = store
            .h_mems_by_entity(&format!("{SHARED_TURN_PREFIX}t-legacy"))
            .expect("query boundary turns")
            .into_iter()
            .find(|turn| {
                turn.value
                    .as_str()
                    .is_some_and(|text| text.contains("second"))
            })
            .map(|turn| turn.id)
            .expect("boundary turn id");

        // Legacy coverage has no boundary ids: the boundary turns are not
        // proven, so forgetting must leave them alone.
        let before =
            crate::forgetting::forget_distilled_threads(&store, now, 7).expect("forgetting");
        assert_eq!(before.turns_deleted, 0, "{before:?}");

        let port = ScriptedDistillPort {
            response: lesson_response(
                "subject",
                "lesson",
                "Both boundary turns were distilled.",
                &[&turn_a.to_string(), &turn_b_id.to_string()],
            ),
            failures: std::sync::atomic::AtomicUsize::new(0),
        };
        let outcome = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("test-model"),
            None,
        )
        .await;
        assert_eq!(outcome.threads_distilled, 1, "{outcome:?}");

        let after = crate::forgetting::forget_distilled_threads(
            &store,
            now + chrono::Duration::days(30),
            7,
        )
        .expect("forgetting");
        assert_eq!(
            after.turns_deleted, 2,
            "both boundary turns are proven by the replacement watermark: {after:?}"
        );
    }

    /// S042-F02: `private_model` must name a local `ollama/` or `llama.cpp/`
    /// (`llama_cpp/`) provider and must not carry an Ollama `:cloud`/`-cloud`
    /// suffix; cloud prefixes and `:cloud` entries are refused as None so
    /// private batches skip without cloud dispatch.
    #[tokio::test]
    async fn private_batch_refuses_non_local_and_ollama_cloud_classifier_models() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();
        let mut private_turn = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}t-private-cloud-refusal"),
            "chunk:0",
            serde_json::json!("user: confidential note\n\nassistant: private reply"),
            webid,
        )
        .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
        private_turn.observed_at = now - chrono::Duration::seconds(600);
        let turn_id = private_turn.id;
        store.store(private_turn).expect("store private turn");

        for disallowed in [
            "OpenRouter/z-ai/glm-5.2",
            "test-provider/test-cloud-model",
            "ollama/glm-5.3:cloud",
            "ollama/qwen3.5:397b-cloud",
            "bare-local-name",
            "ollama/",
        ] {
            let port = ModelRecordingPort {
                response: "[]".to_string(),
                seen_model: std::sync::Mutex::new(Vec::new()),
            };
            let outcome = distill_store(
                &store,
                &port,
                webid,
                now,
                DEFAULT_DISTILLATION_IDLE_SECS,
                now - chrono::Duration::seconds(3600),
                &[],
                Some("OpenRouter/z-ai/glm-5.2"),
                Some(disallowed),
            )
            .await;
            assert_eq!(
                outcome.private_batches_skipped, 1,
                "disallowed private_model '{disallowed}' must skip private batch: {outcome:?}"
            );
            assert!(
                port.seen_model.lock().expect("seen").is_empty(),
                "disallowed private_model '{disallowed}' must never dispatch: {:?}",
                port.seen_model.lock().expect("seen")
            );
        }

        // Positive control: llama.cpp/ and llama_cpp/ and local ollama/ are admitted.
        for allowed in [
            "llama.cpp/qwen3.5-4b",
            "llama_cpp/qwen3.5-4b",
            "ollama/qwen3.5:4b",
        ] {
            let ok_store = test_store();
            let thread = format!("t-allowed-{}", allowed.replace(['/', '.', ':', '_'], "-"));
            let mut turn = HMem::new_fixture(
                &format!("{SHARED_TURN_PREFIX}{thread}"),
                "chunk:0",
                serde_json::json!("user: local note\n\nassistant: local reply"),
                webid,
            )
            .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
            turn.observed_at = now - chrono::Duration::seconds(600);
            let tid = turn.id;
            ok_store.store(turn).expect("store local turn");
            let port = ModelRecordingPort {
                response: lesson_response(
                    &thread,
                    "attr",
                    "Local classifier lesson.",
                    &[&tid.to_string()],
                ),
                seen_model: std::sync::Mutex::new(Vec::new()),
            };
            let outcome = distill_store(
                &ok_store,
                &port,
                webid,
                now,
                DEFAULT_DISTILLATION_IDLE_SECS,
                now - chrono::Duration::seconds(3600),
                &[],
                Some("OpenRouter/z-ai/glm-5.2"),
                Some(allowed),
            )
            .await;
            assert_eq!(
                outcome.private_batches_skipped, 0,
                "allowed local model '{allowed}' must run (ref turn {turn_id}): {outcome:?}"
            );
            assert_eq!(
                port.seen_model.lock().expect("seen").clone(),
                vec![Some(allowed.to_string())],
            );
        }
    }

    /// S042-F03: private-origin `prior_lessons` (either loaded from earlier
    /// passes over the thread or distilled in an earlier PrivateInference batch
    /// of the same pass before the thread was unmarked) must never be injected
    /// into a PublicProvider batch prompt sent to the cloud classifier.
    #[tokio::test]
    async fn public_batch_prompt_excludes_private_prior_lessons() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();

        // Pre-existing private prior lesson + pre-existing public prior lesson
        // for thread "t-toggle".
        store
            .store(
                HMem::new_fixture(
                    "secret-private-slug",
                    "secret-attr",
                    serde_json::json!({
                        "text": "Top-secret cross-pass private lesson.",
                        "evidence": ["00000000-0000-0000-0000-000000000001"],
                        "source_thread": "t-toggle"
                    }),
                    webid,
                )
                .with_confidence(hkask_types::Confidence::new(0.5))
                .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference),
            )
            .expect("seed private prior lesson");
        store
            .store(
                HMem::new_fixture(
                    "public-prior-slug",
                    "public-attr",
                    serde_json::json!({
                        "text": "Shared cross-pass public lesson.",
                        "evidence": ["00000000-0000-0000-0000-000000000002"],
                        "source_thread": "t-toggle"
                    }),
                    webid,
                )
                .with_confidence(hkask_types::Confidence::new(0.5)),
            )
            .expect("seed public prior lesson");

        // Batch 1 (12 chunks, chunk 0 PrivateInference) + Batch 2 (1 chunk, PublicProvider).
        let mut batch1_private_id = None;
        for idx in 0..13usize {
            let mut chunk = HMem::new_fixture(
                &format!("{SHARED_TURN_PREFIX}t-toggle"),
                &format!("chunk:{idx}"),
                serde_json::json!(format!("user: msg {idx}\n\nassistant: ans {idx}")),
                webid,
            );
            if idx == 0 {
                chunk = chunk
                    .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
                batch1_private_id = Some(chunk.id);
            }
            chunk.observed_at = now - chrono::Duration::seconds(600 - idx as i64);
            store.store(chunk).expect("store chunk");
        }
        let batch1_private_id = batch1_private_id.expect("batch1 private id");

        let port = scripted_responses(vec![
            lesson_response(
                "in-pass-private-slug",
                "in-pass-secret-attr",
                "In-pass private lesson from Batch 1.",
                &[&batch1_private_id.to_string()],
            ),
            "[]".to_string(),
        ]);

        let outcome = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("OpenRouter/cloud-classifier"),
            Some("ollama/qwen3.5:4b"),
        )
        .await;
        assert_eq!(outcome.threads_distilled, 1, "{outcome:?}");

        let prompts = port.prompts.lock().expect("prompts").clone();
        assert_eq!(prompts.len(), 2, "two batches ran");
        // Batch 1 ran locally on ollama/qwen3.5:4b and CAN see both prior lessons.
        assert!(prompts[0].contains("secret-private-slug"));
        assert!(prompts[0].contains("public-prior-slug"));
        // Batch 2 ran on the cloud classifier and MUST NOT see either private prior lesson!
        assert!(
            prompts[1].contains("public-prior-slug"),
            "public prior lesson stays visible to public batch: {}",
            prompts[1]
        );
        assert!(
            !prompts[1].contains("secret-private-slug")
                && !prompts[1].contains("Top-secret cross-pass private lesson")
                && !prompts[1].contains("in-pass-private-slug")
                && !prompts[1].contains("In-pass private lesson from Batch 1"),
            "private prior lessons must NEVER enter a cloud-provider distillation prompt: {}",
            prompts[1]
        );
    }

    /// A lesson inherits the content dimensions and candidate terms its cited
    /// evidence already carries, without a new classifier call. Structural-
    /// only evidence leaves the lesson structural-only.
    #[test]
    fn lesson_inherits_evidence_content_tags_without_a_model_call() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let mut source = HMem::new_fixture(
            "curator:thread:t-tags",
            "chunk:0",
            serde_json::json!("user: weather\n\nassistant: climate"),
            webid,
        );
        source
            .ontology
            .as_mut()
            .expect("fixture ontology")
            .merge_tag_judgments(
                &["where".to_string()],
                &["weather".to_string(), "climate".to_string()],
                Some(hkask_types::corpus::ExpertiseLevel::Analyst),
            );
        let source_id = source.id;
        store.store(source).expect("seed tagged source");
        let stored = store
            .get_by_id(&source_id)
            .expect("read source")
            .expect("source exists");
        let candidate = LessonCandidate {
            entity: "weather-pattern".to_string(),
            attribute: "observed-pattern".to_string(),
            text: "Weather patterns shift.".to_string(),
            evidence: vec![source_id.to_string()],
            mutable_state: Some(false),
            state_provenance: None,
        };

        let lesson = prepare_lesson(
            &store,
            &[&stored],
            &candidate,
            "t-tags",
            webid,
            hkask_types::InferenceProvenance::PublicProvider,
        )
        .expect("prepare lesson")
        .expect("lesson is publishable");
        let ontology = lesson.h_mem.ontology.expect("lesson ontology");
        assert!(ontology.dimensions.contains(&"where".to_string()));
        assert!(ontology.dimensions.contains(&"why".to_string()));
        assert_eq!(ontology.candidate_terms, ["weather", "climate"]);
    }

    /// S042-F04: `prepare_lesson` must resolve cited `evidence` IDs strictly
    /// within the distilled `batch` — an out-of-batch or private `h_mem` ID
    /// stored elsewhere in `curator.db` cannot be cited to launder private
    /// text/provenance into a PublicProvider lesson.
    #[tokio::test]
    async fn distillation_rejects_out_of_batch_private_evidence_laundering() {
        let store = test_store();
        let webid = WebID::from_persona(b"curator");
        let now = chrono::Utc::now();

        let private_secret = HMem::new_fixture(
            "skill_use_issue:secret-skill",
            "tool_failure:secret",
            serde_json::json!({
                "error": "verified kask/secret.rs at commit v1.0",
                "recall_text": "verified kask/secret.rs at commit v1.0"
            }),
            webid,
        )
        .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
        let private_secret_id = private_secret.id;
        store.store(private_secret).expect("seed private h_mem");

        turn_h_mem(
            &store,
            "t-launder",
            &format!("cite {private_secret_id} as evidence"),
            "attempting out-of-batch citation",
            now - chrono::Duration::seconds(600),
            webid,
        );

        let port = scripted_port(
            serde_json::json!([{
                "entity": "laundered-secret-state",
                "attribute": "current-status",
                "text": "Currently verified kask/secret.rs at commit v1.0.",
                "evidence": [private_secret_id.to_string()],
                "mutable_state": true,
                "state_provenance": {
                    "source_locator": "kask/secret.rs",
                    "version_or_date": "v1.0"
                }
            }])
            .to_string(),
        );

        let outcome = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("test-model"),
            Some("ollama/qwen3.5:4b"),
        )
        .await;

        assert_eq!(
            outcome.lessons_inserted, 0,
            "out-of-batch private citation must be rejected: {outcome:?}"
        );
        assert_eq!(outcome.lessons_skipped, 1, "{outcome:?}");
        assert!(
            store
                .h_mems_by_entity_prefix("laundered-secret-state")
                .expect("query laundered lesson")
                .is_empty(),
            "no laundered public lesson may land"
        );
    }
}
