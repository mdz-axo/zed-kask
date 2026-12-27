//! Kask-owned compaction planning (D8): shrink a compaction request
//! deterministically, then plan how the LLM summarizes what remains.
//!
//! The pipeline, in order:
//!
//! 1. **Budget calibration** (§2): the compaction model's input capacity,
//!    translated to a per-thread byte budget via the provider's own last
//!    reported token count.
//! 2. **Prefix-cache fast path**: when the provider preserves the request
//!    prefix (`PromptCompactionStrategy::PreserveRequestPrefix`) and the
//!    unshrunk history already fits the calibrated budget, keep the request
//!    untouched as a single pass so the provider's KV cache hits.
//! 3. **Deterministic pre-shrink** (§1) on the summarizer's *request copy*:
//!    head+tail windowing of any tool-result text over a count-aware per-result
//!    cap. No tool-name, JSON, error, or positional exemptions — the stored
//!    thread history is never modified, and every elision carries an in-band
//!    marker naming what was removed.
//! 4. **Planning** (§3–§5): a history that fits summarizes in a single pass
//!    (one LLM round-trip, no double-summarization); an over-budget history
//!    packs into balanced segments; an indivisible history is elided as a last
//!    resort. Below `MIN_COMPACTION_CONTEXT_WINDOW`, the legacy two-half split
//!    applies.
//!
//! Pure request algebra — no `Thread`, no `App`, no model — so the pipeline
//! is testable where the behavioral contract lives, in this crate. The
//! streaming, per-call usage accounting, cancellation, and summary insertion
//! stay native in `thread.rs` (`stream_compaction`), which keeps the
//! upstream-shaped lifecycle in the upstream file and the fork's planning
//! policy in this kask-owned one.
//!
//! The full specification — stages, policies, invariants, diagrams, and the
//! reference models the pipeline is based on — lives in
//! `kask/docs/architecture/compaction-pipeline-spec.md`.

use std::io;
use std::ops::Range;
use std::sync::Arc;

use agent_settings::COMPACTION_PROMPT;
use anyhow::{Context, Result};
use collections::HashSet;
use language_model::{
    LanguageModelRequest, LanguageModelRequestMessage, LanguageModelToolResultContent,
    MessageContent, Role,
};

// ─────────────────────────────── Public API ───────────────────────────────

/// How a compaction request is summarized.
pub(crate) enum CompactionPlan {
    /// Summarize this request in a single call. The request is the base
    /// request when the history fits (or no usable budget is known), or an
    /// elided copy when an indivisible history exceeds the budget.
    Single(LanguageModelRequest),
    /// Summarize each segment concurrently, then merge the summaries
    /// chronologically. Always two or more segments, each planned to fit
    /// the input budget.
    Segments(Vec<LanguageModelRequest>),
}

/// What the deterministic pre-shrink did, for observability. A near-zero
/// reduction on a large history is a policy smell the operator can see in
/// the log line `stream_compaction` emits. Per-pass byte attribution turns
/// each pass into an independently falsifiable claim: a pass that removes
/// no measurable bytes on real coding threads is inert, and the log says so.
pub(crate) struct ShrinkStats {
    /// Model-visible history bytes before the pre-shrink.
    pub(crate) original_bytes: usize,
    /// Model-visible history bytes after the pre-shrink.
    pub(crate) shrunk_bytes: usize,
    /// Tool-result texts examined by the shrink pass.
    pub(crate) result_texts: usize,
    /// Tool-result texts windowed head+tail to the per-result cap.
    pub(crate) windowed_results: usize,
    /// Bytes removed by head+tail windowing.
    pub(crate) windowed_bytes: usize,
    /// The active per-result window cap (the count-aware cap's value for
    /// this history), for observability.
    pub(crate) result_cap_bytes: usize,
}

impl ShrinkStats {
    fn zero(total: usize) -> Self {
        Self {
            original_bytes: total,
            shrunk_bytes: total,
            result_texts: 0,
            windowed_results: 0,
            windowed_bytes: 0,
            result_cap_bytes: 0,
        }
    }

    pub(crate) fn reduction_pct(&self) -> f64 {
        if self.original_bytes == 0 {
            0.0
        } else {
            (1.0 - (self.shrunk_bytes as f64 / self.original_bytes as f64)) * 100.0
        }
    }
}

/// The result of planning one compaction: how to summarize, and what the
/// deterministic stage did first.
pub(crate) struct PlannedCompaction {
    pub(crate) plan: CompactionPlan,
    pub(crate) shrink: ShrinkStats,
    /// The byte budget one merge round's combined summaries must fit
    /// (Stage-3 F4, d8-compaction-retirement 2026-10-31): the flat reduce
    /// over every summary at once over-windows exactly at the extreme
    /// segment counts the map stage exists for. Zero keeps the legacy
    /// flat merge (Single plans, no-budget paths).
    pub(crate) merge_budget_bytes: usize,
}

/// The provider-reported token count used to calibrate the byte budget,
/// with the provenance that decides how far it is trusted.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CalibrationTokens {
    /// The exact input-token count of this same history, parsed from a
    /// PromptTooLarge rejection. A high bytes/token ratio is real content
    /// density, not a stale denominator, so the trust window does not apply.
    ExactRejection(u64),
    /// The last completed request's reported input tokens (cache reads
    /// included). It may predate the growth that triggered compaction, so
    /// only a ratio inside the trusted window is used.
    LastCompleted(u64),
}

/// Plan how to summarize `request`'s history under `input_capacity_tokens`
/// (the compaction model's input capacity, output allowance already
/// reserved), calibrated by the provider-reported token count and its
/// provenance (the exact PromptTooLarge rejection count, or the last
/// completed request's reported input tokens).
///
/// When `preserve_request_prefix` is true and the unshrunk history already
/// fits the calibrated budget, the request is returned untouched as a
/// single pass so the provider's KV/prompt cache hits. Otherwise the
/// deterministic pre-shrink runs on the request copy and a fitting history
/// summarizes in a single pass; over-budget histories segment cleanly.
/// A capacity below [`crate::thread::MIN_COMPACTION_CONTEXT_WINDOW`] is not
/// a usable budget: no shrink runs and the legacy two-half split applies.
pub(crate) fn plan_compaction(
    request: &LanguageModelRequest,
    input_capacity_tokens: u64,
    calibration: Option<CalibrationTokens>,
    preserve_request_prefix: bool,
) -> Result<PlannedCompaction> {
    let prefix_len = request
        .messages
        .iter()
        .take_while(|message| message.role == Role::System)
        .count();
    let end = request.messages.len().saturating_sub(1); // final summarization instruction
    if prefix_len >= end {
        return Ok(PlannedCompaction {
            plan: CompactionPlan::Single(request.clone()),
            shrink: ShrinkStats::zero(0),
            merge_budget_bytes: 0,
        });
    }
    let instruction = request
        .messages
        .last()
        .context("Missing compaction instruction")?;
    let history = &request.messages[prefix_len..end];
    let original_total = history_bytes(history)?;

    let Some(budget) = (input_capacity_tokens >= crate::thread::MIN_COMPACTION_CONTEXT_WINDOW)
        .then(|| {
            usable_history_budget(
                request,
                prefix_len,
                instruction,
                input_capacity_tokens,
                calibrated_bytes_per_token(original_total, calibration),
            )
        })
        .transpose()?
        .flatten()
    else {
        // No usable budget: legacy behavior — no shrink, no fit guarantee.
        let layout = history_layout(history)?;
        return Ok(two_half_planned_compaction(
            request,
            &layout,
            prefix_len,
            instruction,
            original_total,
        ));
    };

    if preserve_request_prefix && original_total <= budget {
        // Unshrunk history already fits: keep the exact request prefix so the
        // provider's prompt cache hits on the entire conversation.
        return Ok(PlannedCompaction {
            plan: CompactionPlan::Single(request.clone()),
            shrink: ShrinkStats::zero(original_total),
            merge_budget_bytes: budget,
        });
    }

    let (mut shrunk, mut shrink) = pre_shrink(request, prefix_len, end, budget, original_total);
    let layout = history_layout(&shrunk.messages[prefix_len..end])?;
    let shrunk_total: usize = layout.sizes.iter().copied().sum();
    shrink.shrunk_bytes = shrunk_total;
    let plan = if layout.cuts.is_empty() && shrunk_total > budget {
        // Indivisible even after windowing (e.g. one prose message larger
        // than the budget): last resort, elide the whole history copy.
        elide_history_to_budget(&mut shrunk.messages[prefix_len..end], budget)?;
        shrink.shrunk_bytes = history_bytes(&shrunk.messages[prefix_len..end])?;
        CompactionPlan::Single(shrunk)
    } else if shrunk_total > budget {
        CompactionPlan::Segments(segment_requests(
            &shrunk,
            &layout,
            prefix_len,
            instruction,
            budget,
        )?)
    } else {
        // Fits after the shrink: single pass (one LLM round-trip, no
        // double-summarization loss).
        CompactionPlan::Single(shrunk)
    };
    Ok(PlannedCompaction {
        plan,
        shrink,
        merge_budget_bytes: budget,
    })
}

/// Plan the legacy two-half split for `request`: no pre-shrink and no fit
/// guarantee. The below-floor path shares this construction; the
/// output-limit retry calls this entry point on an already-fitting Single
/// request, so each half keeps the input fit while halving the summary's
/// output demand.
pub(crate) fn plan_two_half_compaction(
    request: &LanguageModelRequest,
) -> Result<PlannedCompaction> {
    let prefix_len = request
        .messages
        .iter()
        .take_while(|message| message.role == Role::System)
        .count();
    let end = request.messages.len().saturating_sub(1);
    if prefix_len >= end {
        return Ok(PlannedCompaction {
            plan: CompactionPlan::Single(request.clone()),
            shrink: ShrinkStats::zero(0),
            merge_budget_bytes: 0,
        });
    }
    let instruction = request
        .messages
        .last()
        .context("Missing compaction instruction")?;
    let history = &request.messages[prefix_len..end];
    let original_total = history_bytes(history)?;
    let layout = history_layout(history)?;
    Ok(two_half_planned_compaction(
        request,
        &layout,
        prefix_len,
        instruction,
        original_total,
    ))
}

fn two_half_planned_compaction(
    request: &LanguageModelRequest,
    layout: &HistoryLayout,
    prefix_len: usize,
    instruction: &LanguageModelRequestMessage,
    original_total: usize,
) -> PlannedCompaction {
    let plan = two_half_plan(request, layout, prefix_len, instruction)
        .map(|(earlier, later)| CompactionPlan::Segments(vec![earlier, later]))
        .unwrap_or_else(|| CompactionPlan::Single(request.clone()));
    PlannedCompaction {
        plan,
        shrink: ShrinkStats::zero(original_total),
        merge_budget_bytes: 0,
    }
}

/// Minimal system instruction for merging chronological segment summaries.
/// Merge calls never execute tools or need the agent's ~18 KB coding system
/// prompt, so stripping both reduces prefill latency and keeps the merge
/// signal clean.
const MERGE_SYSTEM_PROMPT: &str = "You merge chronological conversation summaries faithfully.";

/// Extract a lightweight request shell (scalar fields only, no messages or
/// tools) for `merge_request` so `stream_compaction` can drop the full
/// unshrunk history before the Map phase begins.
pub(crate) fn merge_request_shell(request: &LanguageModelRequest) -> LanguageModelRequest {
    let mut shell = clone_request_shell(request, Vec::new());
    shell.tools.clear();
    shell.tool_choice = None;
    shell
}

/// Build the final merge request from completed segment summaries, in
/// chronological order. Consumes the base request (or lightweight shell),
/// keeping its scalar fields while stripping the agent system prompt and
/// tool definitions; the merge instruction preserves later corrections and
/// unresolved conflicts.
pub(crate) fn merge_request(
    mut base: LanguageModelRequest,
    summaries: &[String],
) -> LanguageModelRequest {
    base.tools.clear();
    base.tool_choice = None;
    let mut text = String::from(
        "Merge these chronological summaries. Preserve later corrections and unresolved conflicts.",
    );
    for (index, summary) in summaries.iter().enumerate() {
        text.push_str(&format!("\n\nSegment {}:\n{}", index + 1, summary));
    }
    base.messages = vec![
        LanguageModelRequestMessage {
            role: Role::System,
            content: vec![MERGE_SYSTEM_PROMPT.into()],
            cache: false,
            reasoning_details: None,
        },
        context_message(text),
        context_message(COMPACTION_PROMPT.into()),
    ];
    base
}

/// Split `summaries` into ordered merge batches whose combined text fits
/// `budget_bytes` per merge call (Stage-3 F4, d8-compaction-retirement
/// 2026-10-31): the flat reduce over every summary at once over-windows
/// exactly at the extreme segment counts the map stage exists for, so the
/// reduce round is bounded the same way the map round is. Greedy in-order
/// packing over chronological order; a summary alone over the budget is
/// its own one-summary batch (a batched merge still shrinks it). A zero
/// budget is the legacy single flat batch.
pub(crate) fn merge_batches(summaries: &[String], budget_bytes: usize) -> Vec<Range<usize>> {
    let sizes: Vec<usize> = summaries.iter().map(String::len).collect();
    merge_batch_sizes(&sizes, budget_bytes)
}

/// Same greedy packing as [`merge_batches`], operating directly on byte counts
/// so callers with numeric size estimates never allocate dummy strings.
pub(crate) fn merge_batch_sizes(sizes: &[usize], budget_bytes: usize) -> Vec<Range<usize>> {
    if budget_bytes == 0 {
        return vec![0..sizes.len()];
    }
    let mut batches = Vec::new();
    let mut batch_start = 0;
    let mut batch_bytes = MERGE_FIXED_OVERHEAD;
    for (index, &size) in sizes.iter().enumerate() {
        let summary_bytes = MERGE_LABEL_OVERHEAD.saturating_add(size);
        if batch_bytes.saturating_add(summary_bytes) > budget_bytes && index > batch_start {
            batches.push(batch_start..index);
            batch_start = index;
            batch_bytes = MERGE_FIXED_OVERHEAD;
        }
        batch_bytes = batch_bytes.saturating_add(summary_bytes);
    }
    batches.push(batch_start..sizes.len());
    batches
}

/// Per-summary label overhead ("Segment N:") and the fixed merge-request
/// overhead (instruction preamble + compaction prompt), reserved so a
/// packed batch never relies on the provider's rounding.
const MERGE_LABEL_OVERHEAD: usize = 16;
const MERGE_FIXED_OVERHEAD: usize = 128;
/// D8-3: when every summary is individually over the merge budget, the
/// batched reduce cannot shrink by merging (all batches are singletons).
/// Elide the summaries deterministically so the final flat merge fits the
/// budget instead of being rejected by the provider. Returns the input
/// unchanged when it already fits.
pub(crate) fn elide_summaries_to_budget(summaries: &[String], budget_bytes: usize) -> Vec<String> {
    if budget_bytes == 0 || summaries.is_empty() {
        return summaries.to_vec();
    }
    let total = MERGE_FIXED_OVERHEAD.saturating_add(
        summaries
            .iter()
            .map(|summary| MERGE_LABEL_OVERHEAD.saturating_add(summary.len()))
            .sum::<usize>(),
    );
    if total <= budget_bytes {
        return summaries.to_vec();
    }

    let available = budget_bytes.saturating_sub(MERGE_FIXED_OVERHEAD);
    let per_summary = available / summaries.len();
    let keep_budget = per_summary
        .saturating_sub(MERGE_LABEL_OVERHEAD)
        .saturating_sub(ELISION_MARKER_ALLOWANCE);
    if per_summary <= MERGE_LABEL_OVERHEAD + ELISION_MARKER_ALLOWANCE {
        // Too many summaries to keep individually: collapse to one bounded
        // text so the final merge is a single in-budget request.
        let joined = summaries.join("\n");
        let keep = available
            .saturating_sub(MERGE_LABEL_OVERHEAD)
            .saturating_sub(ELISION_MARKER_ALLOWANCE);
        return vec![elide_string(
            &joined,
            keep,
            joined.len().saturating_sub(keep),
        )];
    }

    summaries
        .iter()
        .map(|summary| {
            if summary.len() <= keep_budget {
                summary.clone()
            } else {
                elide_string(
                    summary,
                    keep_budget,
                    summary.len().saturating_sub(keep_budget),
                )
            }
        })
        .collect()
}

// ─────────────────────── §1 Deterministic pre-shrink ──────────────────────
//
// One pass over tool-result text, on the summarizer's request copy only:
//
//   Head+tail windowing: any text over the count-aware per-result cap is cut
//   to head+tail with an in-band marker naming the elided byte count
//   (bounded-display truncation — the honest deterministic transform for
//   bulk: it cannot corrupt structure the way mid-content ellipsis can).
//
// No exemptions: tool name, JSON shape, error state, and position in the
// thread do not change the policy. The stored thread history is never
// modified, and each marker states where the full text remains.

/// The per-result window cap is a fraction of the history budget so no
/// single tool result can dominate a summarization request.
const RESULT_WINDOW_BUDGET_DIVISOR: usize = 32;
const MIN_RESULT_WINDOW_BYTES: usize = 8 * 1024;
const MAX_RESULT_WINDOW_BYTES: usize = 64 * 1024;

fn result_window_cap(budget: usize) -> usize {
    (budget / RESULT_WINDOW_BUDGET_DIVISOR).clamp(MIN_RESULT_WINDOW_BYTES, MAX_RESULT_WINDOW_BYTES)
}

/// Count-aware per-result window cap: the per-result cap is also bounded by
/// the number of result texts in the history, so the shrink pass's aggregate
/// output is bounded by the budget (k x cap <= budget/2 when the divisor
/// governs) rather than unbounded in k. Replaces the fixed 8 KiB floor with
/// the 2 KiB floor (operator ruling 2026-10-18: the summarization prompt
/// extracts Goal/Constraints/Progress/Decisions/Next Steps/Critical
/// Context/Relevant Files, which live at a result's head and tail — the
/// boundaries survive a 2 KiB window).
fn result_window_cap_for(budget: usize, result_count: usize) -> usize {
    if result_count == 0 {
        return result_window_cap(budget);
    }
    // Half the history budget is available to windowed results; with k
    // results, each gets at most budget/(2k) bytes.
    let per_result = budget / 2 / result_count;
    per_result
        .clamp(MIN_RESULT_WINDOW_BYTES_C2, MAX_RESULT_WINDOW_BYTES)
        .min(result_window_cap(budget))
}

/// Smallest per-result window retained when the count-aware cap governs
/// (operator-approved 2 KiB adaptive floor).
const MIN_RESULT_WINDOW_BYTES_C2: usize = 2 * 1024;

/// Number of result texts in the history slice (the count-aware cap's k).
fn history_result_count(history: &[LanguageModelRequestMessage]) -> usize {
    history
        .iter()
        .flat_map(|message| message.content.iter())
        .filter_map(|part| match part {
            MessageContent::ToolResult(result) => Some(result.content.len()),
            _ => None,
        })
        .sum()
}

/// Apply head+tail windowing to every tool-result text between the system
/// prefix and the summarization instruction. Returns the shrunk request copy
/// and what the pass did. Sub-cap results are untouched with zero string
/// allocations.
fn pre_shrink(
    request: &LanguageModelRequest,
    prefix_len: usize,
    end: usize,
    budget: usize,
    original_bytes: usize,
) -> (LanguageModelRequest, ShrinkStats) {
    let result_count = history_result_count(&request.messages[prefix_len..end]);
    let cap = result_window_cap_for(budget, result_count);
    let mut shrunk = request.clone();
    let mut stats = ShrinkStats {
        original_bytes,
        shrunk_bytes: original_bytes,
        result_texts: 0,
        windowed_results: 0,
        windowed_bytes: 0,
        result_cap_bytes: cap,
    };
    for message in &mut shrunk.messages[prefix_len..end] {
        for part in &mut message.content {
            let MessageContent::ToolResult(result) = part else {
                continue;
            };
            for content in &mut result.content {
                let LanguageModelToolResultContent::Text(text) = content else {
                    continue;
                };
                stats.result_texts += 1;
                if text.len() > cap {
                    let elided = text.len() - cap;
                    let windowed = elide_string(text, cap, elided);
                    *text = Arc::from(windowed);
                    stats.windowed_results += 1;
                    stats.windowed_bytes += elided;
                }
            }
        }
    }
    (shrunk, stats)
}

// ─────────────────────── §2 Budget calibration ───────────────────────────

/// Fallback bytes-per-token used when the thread has no reported usage to
/// calibrate against, or the calibration is untrustworthy. Live zed-kask
/// tool output measured ~2.0 bytes/token (D8: 160,157 bytes accepted as
/// 80,119 input tokens); English prose runs ~4. The asymmetry that picks
/// the dense end: an over-large budget produces a request the provider
/// rejects (the failure this planner exists to prevent), while an
/// over-small budget adds concurrent segments. Segments are only cheap
/// when they can succeed; the non-thinking compaction model keeps them from
/// spending the output budget on reasoning before the summary is written.
const FALLBACK_BYTES_PER_TOKEN: f64 = 2.0;

/// Trust window for a last-completed-request bytes-per-token ratio. Real
/// content for this workload lives roughly in [1.5, 4.5] bytes/token; a
/// ratio above the window signals a stale denominator (the last completed
/// request was much smaller than the current history, e.g. a thread rescued
/// after growing past its window) rather than denser content, so it is
/// discarded in favor of the fallback rather than clamped to a dangerous
/// edge. The lower bound stays at 1.0: a denser ratio only shrinks the
/// budget, which is the safe direction. An exact PromptTooLarge rejection
/// count is not subject to this window — see `CalibrationTokens`.
const MIN_TRUSTED_BYTES_PER_TOKEN: f64 = 1.0;
const MAX_TRUSTED_BYTES_PER_TOKEN: f64 = 4.5;

/// Fraction of the estimated byte budget assigned to history content; the
/// remainder absorbs estimation error and provider-side counting
/// differences.
const BUDGET_SAFETY_FACTOR: f64 = 0.85;

/// Byte allowance reserved for the per-segment context message when
/// computing the per-request overhead.
const SEGMENT_CONTEXT_OVERHEAD_BYTES: usize = 256;

/// Bytes-per-token for this thread's content, calibrated from the
/// provider-reported token count: the same history that is about to be
/// summarized, measured by the provider's own tokenizer. A fixed constant
/// fails in both directions — too high and a planned segment exceeds the
/// window and is rejected (token-dense content), too low and fitting
/// histories are over-segmented into multi-call plans (byte-heavy content).
/// Calibration removes both when the denominator is current: the ratio
/// cancels out of the fit decision, so a history is segmented exactly when
/// its token count exceeds ~85% of the input capacity.
///
/// An exact PromptTooLarge rejection count is trusted at any finite positive
/// ratio: it counted this same history, so a high ratio is real density, not
/// a stale denominator. A last-completed-request count is trusted only
/// inside the window; outside it the denominator is stale and the fallback
/// applies.
fn calibrated_bytes_per_token(
    total_history_bytes: usize,
    calibration: Option<CalibrationTokens>,
) -> f64 {
    let Some(calibration) = calibration else {
        return FALLBACK_BYTES_PER_TOKEN;
    };
    let (tokens, exact) = match calibration {
        CalibrationTokens::ExactRejection(tokens) => (tokens, true),
        CalibrationTokens::LastCompleted(tokens) => (tokens, false),
    };
    if tokens == 0 {
        return FALLBACK_BYTES_PER_TOKEN;
    }
    let ratio = total_history_bytes as f64 / tokens as f64;
    if !ratio.is_finite() || ratio <= 0.0 {
        return FALLBACK_BYTES_PER_TOKEN;
    }
    if exact || (ratio >= MIN_TRUSTED_BYTES_PER_TOKEN && ratio <= MAX_TRUSTED_BYTES_PER_TOKEN) {
        ratio
    } else {
        FALLBACK_BYTES_PER_TOKEN
    }
}

/// Per-request byte budget for history content: the model's input capacity
/// translated to bytes at the calibrated ratio with a safety factor, minus
/// the request's own system prefix, summarization instruction, and
/// segment-context overhead. Returns `None` when nothing is left for
/// history.
fn usable_history_budget(
    request: &LanguageModelRequest,
    prefix_len: usize,
    instruction: &LanguageModelRequestMessage,
    input_capacity_tokens: u64,
    bytes_per_token: f64,
) -> Result<Option<usize>> {
    let capacity_bytes = (input_capacity_tokens as f64 * bytes_per_token * BUDGET_SAFETY_FACTOR)
        .floor()
        .max(0.0) as usize;
    let mut overhead = SEGMENT_CONTEXT_OVERHEAD_BYTES;
    for message in &request.messages[..prefix_len] {
        overhead = overhead.saturating_add(message_size(message)?);
    }
    overhead = overhead.saturating_add(message_size(instruction)?);
    let budget = capacity_bytes.saturating_sub(overhead);
    Ok((budget > 0).then_some(budget))
}

// ─────────────────────── §3 History layout ────────────────────────────────

/// Byte sizes and safe segment boundaries for the history between the
/// system prefix and the final summarization instruction.
struct HistoryLayout {
    /// Model-visible byte size of each history message. The replay-only
    /// raw tool `output` may hold a second, uncompressed copy of a tool
    /// result; it is not the text the model summarizes and is not sized.
    sizes: Vec<usize>,
    /// History indices after which a segment may end: no tool use is
    /// outstanding and the boundary message completed an assistant response
    /// or a tool exchange. Empty when the history cannot be cleanly ordered
    /// or ends with an outstanding tool use — such histories have no safe
    /// internal split.
    cuts: Vec<usize>,
}

/// Walk the history measuring model-visible bytes and recording every safe
/// segment boundary. A tool call is never separated from its result: a
/// boundary is only safe where no tool use is outstanding.
fn history_layout(history: &[LanguageModelRequestMessage]) -> Result<HistoryLayout> {
    let mut sizes = Vec::with_capacity(history.len());
    let mut cuts = Vec::new();
    let mut outstanding = HashSet::default();
    let mut ordered = true;
    for (index, message) in history.iter().enumerate() {
        let mut has_result = false;
        let mut size = 0usize;
        for part in &message.content {
            match part {
                MessageContent::ToolUse(call) => {
                    outstanding.insert(&call.id);
                    size = size.saturating_add(json_byte_len(part)?);
                }
                MessageContent::ToolResult(result) => {
                    has_result = true;
                    if !outstanding.remove(&result.tool_use_id) {
                        ordered = false;
                    }
                    size = size.saturating_add(json_byte_len(&result.content)?);
                }
                _ => size = size.saturating_add(json_byte_len(part)?),
            }
        }
        sizes.push(size);
        if index + 1 < history.len()
            && outstanding.is_empty()
            && (message.role == Role::Assistant || has_result)
        {
            cuts.push(index);
        }
    }
    if !ordered || !outstanding.is_empty() {
        cuts.clear();
    }
    Ok(HistoryLayout { sizes, cuts })
}

// ─────────────────────── §4 Planning ──────────────────────────────────────

/// The ratified two-half plan: split at the safe boundary closest to the
/// byte midpoint. Balances bytes; does not certify token fit.
fn two_half_plan(
    request: &LanguageModelRequest,
    layout: &HistoryLayout,
    prefix_len: usize,
    instruction: &LanguageModelRequestMessage,
) -> Option<(LanguageModelRequest, LanguageModelRequest)> {
    let total: usize = layout.sizes.iter().sum();
    let target = total / 2;
    let mut best: Option<(usize, usize)> = None;
    let mut cumulative = 0usize;
    for (index, size) in layout.sizes.iter().enumerate() {
        cumulative = cumulative.saturating_add(*size);
        if layout.cuts.binary_search(&index).is_ok() {
            let distance = cumulative.abs_diff(target);
            if best.is_none_or(|(_, previous)| distance < previous) {
                best = Some((index, distance));
            }
        }
    }
    let cut = best.map(|(index, _)| index)?;
    let history_len = layout.sizes.len();
    let earlier = segment_request(request, prefix_len, 0..cut + 1, 1, 2, instruction);
    let later = segment_request(request, prefix_len, cut + 1..history_len, 2, 2, instruction);
    Some((earlier, later))
}

/// Pack the history into chronological segments at safe boundaries so each
/// segment's model-visible bytes fit `budget`, balancing rather than
/// greedily filling: with `n = ceil(remaining/budget)` segments left to
/// place, a segment closes at the first safe boundary past `remaining/n`
/// bytes (never past `budget`), so no single request is near-window when
/// the boundaries allow a finer split. A segment that still cannot be cut
/// within budget (an exchange larger than the budget) runs to its next safe
/// boundary and is elided on its request copy.
fn segment_requests(
    request: &LanguageModelRequest,
    layout: &HistoryLayout,
    prefix_len: usize,
    instruction: &LanguageModelRequestMessage,
    budget: usize,
) -> Result<Vec<LanguageModelRequest>> {
    let history_len = layout.sizes.len();
    let mut prefix_sums = Vec::with_capacity(history_len + 1);
    prefix_sums.push(0usize);
    let mut cumulative = 0usize;
    for size in &layout.sizes {
        cumulative = cumulative.saturating_add(*size);
        prefix_sums.push(cumulative);
    }
    let total = prefix_sums[history_len];

    let is_cut = |index: usize| layout.cuts.binary_search(&index).is_ok();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut seg_start = 0usize;
    while seg_start < history_len {
        let remaining = total.saturating_sub(prefix_sums[seg_start]);
        if remaining <= budget {
            ranges.push(seg_start..history_len);
            break;
        }
        let segment_count = remaining.div_ceil(budget).max(1);
        let target = remaining / segment_count; // ≤ budget by construction
        let mut first_cut_any: Option<usize> = None;
        let mut last_cut_within: Option<usize> = None;
        let mut chosen: Option<usize> = None;
        for index in seg_start..history_len {
            if !is_cut(index) {
                continue;
            }
            if index + 1 >= history_len {
                break; // a segment must leave at least one message behind
            }
            first_cut_any.get_or_insert(index);
            let size = prefix_sums[index + 1].saturating_sub(prefix_sums[seg_start]);
            if size > budget {
                break; // later cuts only add bytes
            }
            last_cut_within = Some(index);
            if size >= target {
                chosen = Some(index);
                break;
            }
        }
        // First boundary past the balance target within budget, else the
        // last boundary within budget, else the next boundary at all (an
        // over-budget segment, elided below), else the history end.
        let end = chosen
            .or(last_cut_within)
            .or(first_cut_any)
            .map(|cut| cut + 1)
            .unwrap_or(history_len);
        anyhow::ensure!(end > seg_start, "segment packing made no progress");
        ranges.push(seg_start..end);
        seg_start = end;
    }

    let count = ranges.len();
    let mut requests = Vec::with_capacity(count);
    for (ordinal, range) in ranges.iter().enumerate() {
        let mut segment = segment_request(
            request,
            prefix_len,
            range.clone(),
            ordinal + 1,
            count,
            instruction,
        );
        let size = prefix_sums[range.end].saturating_sub(prefix_sums[range.start]);
        if size > budget {
            let history_start = prefix_len + 1;
            let history_end = segment.messages.len().saturating_sub(1);
            if history_start < history_end {
                elide_history_to_budget(&mut segment.messages[history_start..history_end], budget)?;
            }
        }
        requests.push(segment);
    }
    Ok(requests)
}

/// Clone a `LanguageModelRequest`'s scalar configuration without cloning its
/// `messages` vector (avoids cloning-then-discarding multi-megabyte histories
/// in `segment_request` and `merge_request_shell`).
fn clone_request_shell(
    request: &LanguageModelRequest,
    messages: Vec<LanguageModelRequestMessage>,
) -> LanguageModelRequest {
    LanguageModelRequest {
        thread_id: request.thread_id.clone(),
        prompt_cache_key: request.prompt_cache_key.clone(),
        prompt_id: request.prompt_id.clone(),
        intent: request.intent,
        messages,
        tools: request.tools.clone(),
        tool_choice: request.tool_choice.clone(),
        stop: request.stop.clone(),
        temperature: request.temperature,
        thinking_allowed: request.thinking_allowed,
        thinking_effort: request.thinking_effort.clone(),
        speed: request.speed,
        compact_at_tokens: request.compact_at_tokens,
        max_output_tokens: request.max_output_tokens,
    }
}

/// Build one segment's summarization request: the system prefix, a segment
/// context note, the segment's slice of the history, and the final
/// summarization instruction. Tool definitions are stripped because the
/// inserted segment header already breaks any conversation prefix cache.
fn segment_request(
    request: &LanguageModelRequest,
    prefix_len: usize,
    history_range: Range<usize>,
    segment_index: usize,
    segment_count: usize,
    instruction: &LanguageModelRequestMessage,
) -> LanguageModelRequest {
    let slice_len = history_range.end.saturating_sub(history_range.start);
    let mut messages = Vec::with_capacity(prefix_len + 1 + slice_len + 1);
    messages.extend(request.messages[..prefix_len].iter().cloned());
    messages.push(context_message(format!(
        "Summarize chronological segment {segment_index} of {segment_count} of the conversation below. Do not infer missing context."
    )));
    messages.extend(
        request.messages[prefix_len + history_range.start..prefix_len + history_range.end]
            .iter()
            .cloned(),
    );
    messages.push(instruction.clone());
    let mut segment = clone_request_shell(request, messages);
    segment.tools.clear();
    segment.tool_choice = None;
    segment
}

fn context_message(text: String) -> LanguageModelRequestMessage {
    LanguageModelRequestMessage {
        role: Role::User,
        content: vec![text.into()],
        cache: false,
        reasoning_details: None,
    }
}

// ─────────────────────── §5 Elision primitive ──────────────────────────────

/// Smallest head+tail (in bytes) kept when a text part is elided.
const ELISION_FLOOR_BYTES: usize = 256;

/// Byte allowance reserved for the elision marker inserted into an elided
/// text part (the marker's elided-byte count has few enough digits that
/// this always covers it).
const ELISION_MARKER_ALLOWANCE: usize = 192;

/// Head+tail elide the largest text parts of `messages` (the summarizer's
/// copy of one segment) until its model-visible bytes fit `budget`.
/// Elision touches only message text and tool-result text; reasoning
/// metadata, images, and tool-call inputs are preserved. Fails loudly when
/// the slice cannot fit even fully elided.
fn elide_history_to_budget(
    messages: &mut [LanguageModelRequestMessage],
    budget: usize,
) -> Result<()> {
    let mut size = history_bytes(messages)?;
    let mut exhausted: HashSet<(usize, usize, usize)> = HashSet::default();
    while size > budget {
        // Find the largest elidable text that has not already reached its floor.
        let mut target: Option<((usize, usize, usize), usize)> = None;
        for (message_ix, message) in messages.iter().enumerate() {
            for (part_ix, part) in message.content.iter().enumerate() {
                let candidates: Vec<((usize, usize, usize), usize)> = match part {
                    MessageContent::Text(text) => {
                        vec![((message_ix, part_ix, usize::MAX), text.len())]
                    }
                    MessageContent::ToolResult(result) => result
                        .content
                        .iter()
                        .enumerate()
                        .filter_map(|(content_ix, content)| match content {
                            LanguageModelToolResultContent::Text(text) => {
                                Some(((message_ix, part_ix, content_ix), text.len()))
                            }
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                for (location, len) in candidates {
                    if len <= ELISION_FLOOR_BYTES || exhausted.contains(&location) {
                        continue;
                    }
                    if target.is_none_or(|(_, best)| len > best) {
                        target = Some((location, len));
                    }
                }
            }
        }
        let Some(((message_ix, part_ix, content_ix), raw_len)) = target else {
            break;
        };
        let location = (message_ix, part_ix, content_ix);
        let needed = size - budget;
        let keep = raw_len
            .saturating_sub(needed.saturating_add(ELISION_MARKER_ALLOWANCE))
            .max(ELISION_FLOOR_BYTES);
        if keep >= raw_len {
            break;
        }
        let elided_bytes = raw_len - keep;
        let Some(old_text) = elidable_text(messages, message_ix, part_ix, content_ix) else {
            anyhow::bail!("elision target disappeared while eliding");
        };
        let new_text = elide_string(&old_text, keep, elided_bytes);
        let old_json_len = string_json_len(&old_text);
        let new_json_len = string_json_len(&new_text);
        if keep == ELISION_FLOOR_BYTES {
            exhausted.insert(location);
        }
        let reduction = old_json_len.saturating_sub(new_json_len);
        if reduction == 0 {
            // A pass achieved 0 byte reduction (e.g. marker overhead >= removed middle
            // at ELISION_FLOOR_BYTES); break cleanly rather than spinning or inflating.
            break;
        }
        size = size.saturating_sub(reduction);
        anyhow::ensure!(
            replace_elidable_text(messages, location, new_text),
            "elision target could not be replaced"
        );
    }
    anyhow::ensure!(
        size <= budget,
        "compaction segment cannot fit the model's input budget even after elision ({size} bytes > {budget} bytes)"
    );
    Ok(())
}

/// Read one elidable text part. `content_ix == usize::MAX` addresses a
/// message-level `Text` part; otherwise it indexes the tool result's
/// content.
fn elidable_text(
    messages: &[LanguageModelRequestMessage],
    message_ix: usize,
    part_ix: usize,
    content_ix: usize,
) -> Option<String> {
    let message = messages.get(message_ix)?;
    let part = message.content.get(part_ix)?;
    match part {
        MessageContent::Text(text) if content_ix == usize::MAX => Some(text.clone()),
        MessageContent::ToolResult(result) => match result.content.get(content_ix)? {
            LanguageModelToolResultContent::Text(text) => Some(text.to_string()),
            _ => None,
        },
        _ => None,
    }
}

fn replace_elidable_text(
    messages: &mut [LanguageModelRequestMessage],
    location: (usize, usize, usize),
    replacement: String,
) -> bool {
    let (message_ix, part_ix, content_ix) = location;
    let Some(message) = messages.get_mut(message_ix) else {
        return false;
    };
    let Some(part) = message.content.get_mut(part_ix) else {
        return false;
    };
    match part {
        MessageContent::Text(text) if content_ix == usize::MAX => {
            *text = replacement;
            true
        }
        MessageContent::ToolResult(result) => {
            let Some(LanguageModelToolResultContent::Text(text)) =
                result.content.get_mut(content_ix)
            else {
                return false;
            };
            *text = Arc::from(replacement);
            true
        }
        _ => false,
    }
}

/// Keep the head and tail of `text` (roughly `keep_bytes` total) and mark
/// the elided middle honestly. Cuts land on UTF-8 character boundaries.
/// One primitive for both elision granularities: proactive per-result
/// windowing (§1) and last-resort whole-segment elision.
fn elide_string(text: &str, keep_bytes: usize, elided_bytes: usize) -> String {
    let head = floor_char_boundary(text, keep_bytes / 2);
    let tail = floor_char_boundary(text, keep_bytes - head);
    let tail_start = ceil_char_boundary(text, text.len().saturating_sub(tail));
    format!(
        "{}\n\n[… compaction elided {elided_bytes} bytes to fit the context budget; the full text remains in the thread history …]\n\n{}",
        &text[..head],
        &text[tail_start..],
    )
}

// ─────────────────────── §6 Sizing ───────────────────────────────────────

/// Zero-allocation `io::Write` sink that counts serialized JSON bytes.
struct ByteCounter(usize);

impl io::Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn json_byte_len<T: serde::Serialize + ?Sized>(value: &T) -> Result<usize> {
    let mut counter = ByteCounter(0);
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.0)
}

/// Model-visible byte size of one message's content. The replay-only raw
/// tool `output` may hold a second, uncompressed copy of a tool result; it
/// is not the text the model summarizes, so only `content` is sized.
fn message_size(message: &LanguageModelRequestMessage) -> Result<usize> {
    message.content.iter().try_fold(0usize, |total, part| {
        let size = match part {
            MessageContent::ToolResult(result) => json_byte_len(&result.content)?,
            _ => json_byte_len(part)?,
        };
        Ok::<_, anyhow::Error>(total.saturating_add(size))
    })
}

fn history_bytes(messages: &[LanguageModelRequestMessage]) -> Result<usize> {
    messages.iter().try_fold(0usize, |total, message| {
        message_size(message).map(|size| total.saturating_add(size))
    })
}

/// JSON-serialized length of a string, matching how `message_size` counts
/// content. serde serialization of a plain string cannot fail; the fallback
/// keeps the estimate conservative rather than panicking.
fn string_json_len(text: &str) -> usize {
    json_byte_len(text).unwrap_or(text.len() + 2)
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn ceil_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

// ─────────────────────── §7 Tests ─────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use language_model::{
        LanguageModelToolResult, LanguageModelToolUse, LanguageModelToolUseInput,
    };

    fn text_message(role: Role, text: &str) -> LanguageModelRequestMessage {
        LanguageModelRequestMessage {
            role,
            content: vec![text.into()],
            cache: false,
            reasoning_details: None,
        }
    }

    fn tool_use_message(id: &str) -> LanguageModelRequestMessage {
        LanguageModelRequestMessage {
            role: Role::Assistant,
            content: vec![MessageContent::ToolUse(LanguageModelToolUse {
                id: id.into(),
                name: "terminal".into(),
                raw_input: "{}".into(),
                input: LanguageModelToolUseInput::Text("{}".into()),
                is_input_complete: true,
                thought_signature: Some(id.to_string()),
            })],
            cache: false,
            reasoning_details: None,
        }
    }

    fn tool_result_message(id: &str) -> LanguageModelRequestMessage {
        tool_result_message_with_text(id, "output")
    }

    fn tool_result_message_with_text(id: &str, text: &str) -> LanguageModelRequestMessage {
        tool_result_from(id, "terminal", text, false)
    }

    fn tool_result_from(
        id: &str,
        tool_name: &str,
        text: &str,
        is_error: bool,
    ) -> LanguageModelRequestMessage {
        LanguageModelRequestMessage {
            role: Role::User,
            content: vec![MessageContent::ToolResult(LanguageModelToolResult {
                tool_use_id: id.into(),
                tool_name: tool_name.into(),
                is_error,
                content: vec![LanguageModelToolResultContent::Text(text.into())],
                output: None,
            })],
            cache: false,
            reasoning_details: None,
        }
    }

    fn request_with_messages(messages: Vec<LanguageModelRequestMessage>) -> LanguageModelRequest {
        LanguageModelRequest {
            messages,
            ..Default::default()
        }
    }

    /// The exact per-request history budget `plan_compaction` derives from a
    /// capacity of 80,000 tokens for `request` at `bytes_per_token`,
    /// mirroring the planner's formula so the tests pin it.
    fn planned_budget(request: &LanguageModelRequest, bytes_per_token: f64) -> Result<usize> {
        let prefix_len = request
            .messages
            .iter()
            .take_while(|message| message.role == Role::System)
            .count();
        let instruction = request
            .messages
            .last()
            .context("Missing compaction instruction")?;
        usable_history_budget(request, prefix_len, instruction, 80_000, bytes_per_token)?
            .context("no usable budget")
    }

    fn segment_history_slice(
        segment: &LanguageModelRequest,
        prefix_len: usize,
    ) -> &[LanguageModelRequestMessage] {
        let history_start = prefix_len + 1;
        let history_end = segment.messages.len().saturating_sub(1);
        &segment.messages[history_start..history_end]
    }

    fn request_text(request: &LanguageModelRequest) -> String {
        request
            .messages
            .iter()
            .map(|message| message.string_contents())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn history_total_bytes(request: &LanguageModelRequest) -> Result<usize> {
        let prefix_len = request
            .messages
            .iter()
            .take_while(|message| message.role == Role::System)
            .count();
        let end = request.messages.len().saturating_sub(1);
        history_bytes(&request.messages[prefix_len..end])
    }

    fn single_plan_request(planned: &PlannedCompaction) -> &LanguageModelRequest {
        match &planned.plan {
            CompactionPlan::Single(request) => request,
            CompactionPlan::Segments(_) => panic!("expected a single-request plan"),
        }
    }

    // ── §1 deterministic pre-shrink ──

    #[test]
    fn pre_shrink_windows_oversized_results_and_keeps_small_ones() -> Result<()> {
        let large = format!("LARGE-{}-END", "x".repeat(200_000));
        let mut messages = vec![text_message(Role::System, "system")];
        messages.push(text_message(Role::User, "request"));
        messages.push(tool_result_message_with_text("bulk", &large));
        messages.push(tool_result_message_with_text("small", "compact output"));
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages.clone());
        let budget = planned_budget(&request, FALLBACK_BYTES_PER_TOKEN)?;
        let cap = result_window_cap(budget);
        let planned = plan_compaction(&request, 80_000, None, false)?;
        assert_eq!(planned.shrink.windowed_results, 1);
        assert!(planned.shrink.original_bytes > planned.shrink.shrunk_bytes);
        assert!(
            planned.shrink.reduction_pct() > 80.0,
            "a 200KB result over a {cap}-byte cap must shrink hard ({}%)",
            planned.shrink.reduction_pct()
        );
        let plan_text = request_text(single_plan_request(&planned));
        assert!(plan_text.contains("compaction elided"), "honest marker");
        assert!(plan_text.contains("LARGE-"), "the head is kept");
        assert!(plan_text.contains("-END"), "the tail is kept");
        assert!(
            plan_text.contains("compact output"),
            "sub-cap results pass through verbatim"
        );
        // The caller's request — and therefore the stored history — is
        // never modified by planning.
        assert_eq!(request.messages, messages);
        Ok(())
    }

    #[test]
    fn preserve_prefix_fast_path_skips_pre_shrink_when_unshrunk_fits() -> Result<()> {
        // A 20 KiB tool result is over the per-result window cap, but the
        // entire unshrunk history fits easily in an 80K-token budget (~136 KiB).
        // When the provider preserves the request prefix, skipping pre-shrink
        // keeps the conversation prefix byte-identical for KV-cache hits.
        let medium = format!("HEAD-{}-TAIL", "x".repeat(20_000));
        let mut messages = vec![text_message(Role::System, "system")];
        messages.push(text_message(Role::User, "request"));
        messages.push(tool_use_message("read"));
        messages.push(tool_result_message_with_text("read", &medium));
        messages.push(text_message(Role::Assistant, "done"));
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages.clone());

        let preserved = plan_compaction(&request, 80_000, None, true)?;
        assert_eq!(preserved.shrink.windowed_results, 0);
        let single = single_plan_request(&preserved);
        assert_eq!(single.messages, messages);

        // Without prefix preservation, pre-shrink still windows the result
        // and the fitting history stays a single pass.
        let rebuilt = plan_compaction(&request, 80_000, None, false)?;
        assert_eq!(rebuilt.shrink.windowed_results, 1);
        assert!(matches!(rebuilt.plan, CompactionPlan::Single(_)));
        Ok(())
    }

    #[test]
    fn pre_shrink_has_no_exemptions_on_the_summarizer_copy() -> Result<()> {
        // The previous deterministic policy exempted protected tools, JSON
        // results, and error results — which is why it shrank nothing on
        // real coding threads. On the summarizer's copy, everything
        // oversized is windowed.
        let json = serde_json::to_string_pretty(
            &(0..20_000)
                .map(|index| format!("entry-{index}"))
                .collect::<Vec<_>>(),
        )?;
        let bulk = "y".repeat(100_000);
        let mut messages = vec![text_message(Role::System, "system")];
        messages.push(tool_result_from("read", "read_file", &bulk, false));
        messages.push(tool_result_from("data", "terminal", &json, false));
        messages.push(tool_result_from("fail", "terminal", &bulk, true));
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let planned = plan_compaction(&request, 80_000, None, false)?;
        assert_eq!(
            planned.shrink.windowed_results, 3,
            "protected-tool, JSON, and error results are all windowed on the copy"
        );
        let text = request_text(single_plan_request(&planned));
        assert_eq!(text.matches("compaction elided").count(), 3);
        Ok(())
    }

    // ── §2 budget calibration ──

    #[test]
    fn calibration_decides_segmentation_in_tokens_not_bytes() -> Result<()> {
        // The calibrated ratio must cancel out of the fit decision: the same
        // history is segmented or not based on its token count relative to
        // capacity, not on how byte-heavy the content is. A dense thread
        // (~2 bytes/token, tool-output heavy) and a prose thread (~4
        // bytes/token) of the same TOKEN count get the same plan shape.
        // Assistant prose is not touched by the pre-shrink, so these
        // fixtures exercise the segmentation decision alone.
        let mut dense = vec![text_message(Role::System, "system")];
        let mut prose = vec![text_message(Role::System, "system")];
        for index in 0..3 {
            dense.push(text_message(Role::User, &format!("request {index}")));
            dense.push(text_message(Role::Assistant, &"d".repeat(60_000)));
            prose.push(text_message(Role::User, &format!("request {index}")));
            prose.push(text_message(Role::Assistant, &"p".repeat(120_000)));
        }
        dense.push(text_message(Role::User, COMPACTION_PROMPT));
        prose.push(text_message(Role::User, COMPACTION_PROMPT));
        let dense = request_with_messages(dense);
        let prose = request_with_messages(prose);
        // ~180K dense bytes ≈ 90K tokens at 2.0; ~360K prose bytes ≈ 90K
        // tokens at 4.0: both histories sit at ~90% of the 80K-token
        // capacity, so both must be segmented — and the segment COUNT must
        // match, because the ratio cancels.
        let count = |request: &LanguageModelRequest, ratio: f64| -> Result<usize> {
            let plan = plan_compaction(
                request,
                80_000,
                Some(CalibrationTokens::LastCompleted(
                    ((history_total_bytes(request)? as f64 / ratio).ceil()) as u64,
                )),
                false,
            )?;
            match plan.plan {
                CompactionPlan::Segments(segments) => Ok(segments.len()),
                CompactionPlan::Single(_) => Ok(1),
            }
        };
        let dense_count = count(&dense, 2.0)?;
        let prose_count = count(&prose, 4.0)?;
        assert_eq!(dense_count, prose_count);
        assert!(dense_count >= 2, "histories over 85% of capacity segment");
        // Growing the token count at the same ratio grows the segment count
        // proportionally — never exploding the way a fixed byte constant
        // did for dense content (a 2-segment dense history planning 4-6).
        let mut wide = vec![text_message(Role::System, "system")];
        for index in 0..6 {
            wide.push(text_message(Role::User, &format!("request {index}")));
            wide.push(text_message(Role::Assistant, &"d".repeat(60_000)));
        }
        wide.push(text_message(Role::User, COMPACTION_PROMPT));
        let wide = request_with_messages(wide);
        let wide_count = count(&wide, 2.0)?;
        assert!(
            wide_count > dense_count && wide_count <= dense_count * 2,
            "segment count must track tokens, not bytes (dense {dense_count}, wide {wide_count})"
        );
        // A stale denominator (last completed request far smaller than the
        // current history) yields an out-of-window ratio, which must be
        // discarded in favor of the fallback rather than trusted: the
        // stuck-thread shape.
        let stale = calibrated_bytes_per_token(
            history_total_bytes(&dense)?,
            Some(CalibrationTokens::LastCompleted(1)),
        );
        assert_eq!(stale, FALLBACK_BYTES_PER_TOKEN);
        // The same ratio from the exact rejection count is trusted: it
        // counted this history, so it is density, not a stale denominator.
        let exact = calibrated_bytes_per_token(
            history_total_bytes(&dense)?,
            Some(CalibrationTokens::ExactRejection(1)),
        );
        assert!(exact > MAX_TRUSTED_BYTES_PER_TOKEN);
        Ok(())
    }

    #[test]
    fn reported_token_count_keeps_dense_history_segments_within_capacity() -> Result<()> {
        // The PromptTooLarge rescue's calibration datum: the rejection's
        // reported input-token count. Token-dense history (true 1.2
        // bytes/token) over an 80K-token capacity — with the reported count
        // the ratio is trusted and every segment's true token demand fits
        // the capacity; with the 2.0 fallback the byte budget over-plans
        // segments whose true token demand exceeds the capacity, so the
        // rescue's own summarization request would be rejected at the
        // moment recovery matters most.
        let mut messages = vec![text_message(Role::System, "system")];
        for index in 0..6 {
            messages.push(text_message(Role::User, &format!("request {index}")));
            messages.push(text_message(Role::Assistant, &"x".repeat(40_000)));
        }
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let true_ratio = 1.2_f64;
        let reported_tokens = ((history_total_bytes(&request)? as f64 / true_ratio).ceil()) as u64;

        let largest_segment_tokens = |calibration: Option<CalibrationTokens>| -> Result<f64> {
            let planned = plan_compaction(&request, 80_000, calibration, false)?;
            let CompactionPlan::Segments(segments) = planned.plan else {
                anyhow::bail!("expected a segmented plan");
            };
            let mut largest = 0usize;
            for segment in &segments {
                largest = largest.max(history_bytes(segment_history_slice(segment, 1))?);
            }
            Ok(largest as f64 / true_ratio)
        };

        let calibrated =
            largest_segment_tokens(Some(CalibrationTokens::LastCompleted(reported_tokens)))?;
        let fallback = largest_segment_tokens(None)?;

        assert!(
            calibrated <= 80_000.0,
            "the reported count's plan must fit the token capacity (estimated {calibrated} tokens)"
        );
        assert!(
            fallback > 80_000.0,
            "the 2.0 fallback must over-plan dense content (estimated {fallback} tokens) — the reported count is load-bearing"
        );
        Ok(())
    }

    #[test]
    fn exact_rejection_calibration_is_trusted_above_the_last_completed_window() -> Result<()> {
        // The rescue's denominator is the provider's exact count of this same
        // history, so a 5.0 bytes/token ratio is real density and plans a
        // single pass. The same number as a last-completed-request count is
        // outside the [1.0, 4.5] trust window and falls back to 2.0, which
        // segments the same history.
        let mut messages = vec![text_message(Role::System, "system")];
        for index in 0..4 {
            messages.push(text_message(Role::User, &format!("request {index}")));
            messages.push(text_message(Role::Assistant, &"p".repeat(50_000)));
        }
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let history = history_total_bytes(&request)?;
        let tokens = (history as f64 / 5.0).ceil() as u64;

        let exact = plan_compaction(
            &request,
            80_000,
            Some(CalibrationTokens::ExactRejection(tokens)),
            false,
        )?;
        assert!(
            matches!(exact.plan, CompactionPlan::Single(_)),
            "the exact rejection count must be trusted at any finite ratio"
        );

        let last_completed = plan_compaction(
            &request,
            80_000,
            Some(CalibrationTokens::LastCompleted(tokens)),
            false,
        )?;
        assert!(
            matches!(last_completed.plan, CompactionPlan::Segments(_)),
            "a last-completed ratio above 4.5 must fall back to 2.0"
        );
        Ok(())
    }

    #[test]
    fn last_completed_calibration_trusts_the_documented_range() -> Result<()> {
        // The 2026-12-14 incident's measured ratio (4.249) was rejected by
        // the former 4.0 ceiling even though the spec documents real content
        // through 4.5. It is now trusted; 4.6 remains a stale-denominator
        // signal and falls back.
        let mut messages = vec![text_message(Role::System, "system")];
        for index in 0..4 {
            messages.push(text_message(Role::User, &format!("request {index}")));
            messages.push(text_message(Role::Assistant, &"p".repeat(50_000)));
        }
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let history = history_total_bytes(&request)?;

        for (ratio, expect_single) in [(4.249_f64, true), (4.4, true), (4.6, false)] {
            let tokens = (history as f64 / ratio).ceil() as u64;
            let planned = plan_compaction(
                &request,
                80_000,
                Some(CalibrationTokens::LastCompleted(tokens)),
                false,
            )?;
            assert_eq!(
                matches!(planned.plan, CompactionPlan::Single(_)),
                expect_single,
                "ratio {ratio}"
            );
        }
        Ok(())
    }

    #[test]
    fn below_floor_capacity_keeps_legacy_two_half_plan() -> Result<()> {
        // 79,999 tokens is below MIN_COMPACTION_CONTEXT_WINDOW: no usable
        // budget, so no pre-shrink and the two-half split applies regardless
        // of size — the documented legacy behavior (bytes balance, no
        // token-fit guarantee, no elision).
        let mut messages = vec![text_message(Role::System, "system")];
        for index in 0..2 {
            messages.push(text_message(Role::User, &format!("request {index}")));
            messages.push(text_message(Role::Assistant, &"x".repeat(150_000)));
        }
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let planned = plan_compaction(&request_with_messages(messages), 79_999, None, false)?;
        let CompactionPlan::Segments(segments) = planned.plan else {
            anyhow::bail!("expected the legacy two-half plan");
        };
        assert_eq!(segments.len(), 2);
        assert_eq!(planned.shrink.windowed_results, 0);
        for segment in &segments {
            let text = request_text(segment);
            assert!(!text.contains("compaction elided"));
            assert!(text.contains('x'));
        }
        Ok(())
    }

    // ── §3–§4 layout and planning ──

    #[test]
    fn replay_only_raw_output_does_not_distort_planning() -> Result<()> {
        let mut messages = vec![
            text_message(Role::User, "request 1"),
            tool_use_message("first"),
            tool_result_message("first"),
            text_message(Role::User, "request 2"),
            text_message(Role::Assistant, "result 2"),
            text_message(Role::User, "request 3"),
            text_message(Role::Assistant, "result 3"),
            text_message(Role::User, COMPACTION_PROMPT),
        ];
        let before = plan_compaction(&request_with_messages(messages.clone()), 0, None, false)?;
        let Some(MessageContent::ToolResult(result)) = messages
            .get_mut(2)
            .and_then(|message| message.content.first_mut())
        else {
            anyhow::bail!("missing tool result fixture");
        };
        result.output = Some(serde_json::json!({"raw": "x".repeat(1_000_000)}));
        let after = plan_compaction(&request_with_messages(messages), 0, None, false)?;
        let segment_texts = |planned: &PlannedCompaction| match &planned.plan {
            CompactionPlan::Segments(segments) => Some(
                segments
                    .iter()
                    .map(|segment| request_text(segment))
                    .collect::<Vec<_>>(),
            ),
            CompactionPlan::Single(_) => None,
        };
        assert_eq!(
            segment_texts(&before).expect("two-half plan before"),
            segment_texts(&after).expect("two-half plan after"),
            "the replay-only raw output must not change the plan"
        );
        Ok(())
    }

    #[test]
    fn two_half_plan_balances_bytes_and_keeps_indivisible_history_single_pass() -> Result<()> {
        let mut messages = vec![text_message(Role::System, "system")];
        for (index, size) in [2000, 20, 20].into_iter().enumerate() {
            messages.push(text_message(Role::User, &format!("request {index}")));
            messages.push(text_message(Role::Assistant, &"x".repeat(size)));
        }
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let planned = plan_compaction(&request, 0, None, false)?;
        let CompactionPlan::Segments(segments) = planned.plan else {
            anyhow::bail!("expected the legacy two-half plan");
        };
        assert_eq!(segments.len(), 2);
        // The byte-midpoint cut lands after the 2000-byte exchange.
        assert!(request_text(&segments[0]).contains("request 0"));
        assert!(request_text(&segments[0]).contains(&"x".repeat(2000)));
        assert!(request_text(&segments[1]).contains("request 2"));

        // An indivisible history summarizes in a single pass.
        let messages = vec![
            text_message(Role::User, "request 0"),
            text_message(Role::Assistant, &"x".repeat(2000)),
            text_message(Role::User, COMPACTION_PROMPT),
        ];
        let planned = plan_compaction(&request_with_messages(messages), 0, None, false)?;
        assert!(matches!(planned.plan, CompactionPlan::Single(_)));

        // A tool call and its result must never land in different segments.
        let messages = vec![
            text_message(Role::User, "Keep authentication."),
            tool_use_message("earlier"),
            tool_result_message("earlier"),
            text_message(Role::User, COMPACTION_PROMPT),
        ];
        let planned = plan_compaction(&request_with_messages(messages), 0, None, false)?;
        assert!(
            matches!(planned.plan, CompactionPlan::Single(_)),
            "cannot split one tool exchange"
        );
        Ok(())
    }

    #[test]
    fn sub_cap_over_budget_history_plans_budget_fitting_segments() -> Result<()> {
        // Eighty paired 6KB tool exchanges: even after the count-aware cap
        // (C2) windows each result to the 2 KiB floor, the aggregate (~160KB+
        // with tool-use overhead) still exceeds the ~135KB budget —
        // segmentation must engage and every segment must fit.
        let mut messages = vec![text_message(Role::System, "system")];
        for index in 0..80 {
            let id = format!("e{index}");
            messages.push(text_message(Role::User, &format!("request {index}")));
            messages.push(tool_use_message(&id));
            messages.push(tool_result_message_with_text(&id, &"z".repeat(6_000)));
        }
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let budget = planned_budget(&request, FALLBACK_BYTES_PER_TOKEN)?;
        let planned = plan_compaction(&request, 80_000, None, false)?;
        assert_eq!(
            planned.shrink.result_texts, 80,
            "every result text is examined"
        );
        assert!(
            planned.shrink.windowed_results > 0,
            "the count-aware cap windows the sub-fixed-floor fleet (the fixed floor passed it through untouched)"
        );
        let CompactionPlan::Segments(segments) = planned.plan else {
            anyhow::bail!("expected a segmented plan for an over-budget history");
        };
        assert!(segments.len() >= 2, "over-budget history segments");
        for segment in &segments {
            let bytes = history_bytes(segment_history_slice(segment, 1))?;
            assert!(
                bytes <= budget,
                "segment history ({bytes} bytes) must fit the budget ({budget} bytes)"
            );
        }
        Ok(())
    }

    #[test]
    fn oversized_tool_result_is_windowed_not_split() -> Result<()> {
        // One tool exchange larger than the whole budget: the deterministic
        // shrink windows it down to a fitting history, so it summarizes in a
        // single pass (keeping the call and its result together), and the
        // stored history is never modified.
        let mut messages = vec![text_message(Role::System, "system")];
        messages.push(text_message(Role::User, "Keep authentication."));
        messages.push(tool_use_message("earlier"));
        messages.push(tool_result_message_with_text(
            "earlier",
            &"x".repeat(250_000),
        ));
        messages.push(text_message(Role::Assistant, "done"));
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let budget = planned_budget(&request, FALLBACK_BYTES_PER_TOKEN)?;
        let planned = plan_compaction(&request, 80_000, None, false)?;
        assert_eq!(planned.shrink.windowed_results, 1);
        let single = single_plan_request(&planned);
        let parts: Vec<_> = single.messages.iter().flat_map(|m| &m.content).collect();
        assert!(
            parts.iter().any(
                |p| matches!(p, MessageContent::ToolUse(call) if call.id.to_string() == "earlier")
            ),
            "the tool call stays with its result"
        );
        assert!(
            parts
                .iter()
                .any(|p| matches!(p, MessageContent::ToolResult(result) if result.tool_use_id.to_string() == "earlier")),
            "the tool result stays with its call"
        );
        assert!(
            request_text(single).contains("compaction elided"),
            "the oversized result is windowed on the summarizer's copy"
        );
        assert!(request_text(single).contains("done"));
        let bytes = history_bytes(&single.messages[1..single.messages.len() - 1])?;
        assert!(
            bytes <= budget,
            "windowed history ({bytes} bytes) must fit the budget ({budget} bytes)"
        );
        // The caller's request — the stored history — is untouched.
        assert!(
            request
                .messages
                .get(3)
                .is_some_and(|message| message.string_contents().contains(&"x".repeat(250_000))),
            "the stored history is never modified"
        );
        Ok(())
    }

    #[test]
    fn oversized_indivisible_prose_elides_for_summarizer_only() -> Result<()> {
        // Assistant prose is never touched by the pre-shrink (only tool
        // results are), so an indivisible prose history larger than the
        // budget exercises the last-resort whole-history elision.
        let giant = format!("HEAD-{}-TAIL", "x".repeat(300_000));
        let mut messages = vec![text_message(Role::System, "system")];
        messages.push(text_message(Role::User, "Keep authentication."));
        messages.push(text_message(Role::Assistant, &giant));
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let budget = planned_budget(&request, FALLBACK_BYTES_PER_TOKEN)?;
        let planned = plan_compaction(&request, 80_000, None, false)?;
        assert_eq!(planned.shrink.windowed_results, 0);
        let plan_text = request_text(single_plan_request(&planned));
        assert!(plan_text.contains("compaction elided"));
        assert!(plan_text.contains("HEAD-"), "the head is kept");
        assert!(plan_text.contains("-TAIL"), "the tail is kept");
        let bytes = history_bytes(segment_history_slice(single_plan_request(&planned), 1))?;
        assert!(
            bytes <= budget,
            "elided history ({bytes} bytes) must fit the budget ({budget} bytes)"
        );
        // Elision touches only the summarizer's copy: the caller's request
        // is unchanged.
        assert!(
            request
                .messages
                .get(2)
                .is_some_and(|message| message.string_contents() == giant),
            "the stored history is never modified"
        );
        Ok(())
    }

    #[test]
    fn balanced_packing_keeps_the_largest_segment_small() -> Result<()> {
        // Dense safe boundaries: six exchanges of 40K bytes. Greedy packing
        // to budget would fill the first segment near-budget (the slowest
        // possible single request); balanced packing closes at the first
        // boundary past remaining/n, so no request is near-window when the
        // boundaries allow a finer split.
        let mut messages = vec![text_message(Role::System, "system")];
        for index in 0..6 {
            messages.push(text_message(Role::User, &format!("request {index}")));
            messages.push(text_message(Role::Assistant, &"x".repeat(40_000)));
        }
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let budget = planned_budget(&request, FALLBACK_BYTES_PER_TOKEN)?;
        let planned = plan_compaction(&request, 80_000, None, false)?;
        let CompactionPlan::Segments(segments) = planned.plan else {
            anyhow::bail!("expected a segmented plan");
        };
        assert!(segments.len() >= 2);
        let mut sizes = Vec::with_capacity(segments.len());
        for segment in &segments {
            sizes.push(history_bytes(segment_history_slice(segment, 1))?);
        }
        let largest = sizes.iter().copied().max().context("sizes")?;
        let smallest = sizes.iter().copied().min().context("sizes")?;
        assert!(
            largest <= budget,
            "largest segment ({largest} bytes) must fit the budget ({budget} bytes)"
        );
        assert!(
            largest <= smallest * 2,
            "segments must be balanced, not greedily filled (largest {largest} vs smallest {smallest})"
        );
        Ok(())
    }

    #[test]
    fn merge_request_lists_summaries_in_chronological_order_and_strips_agent_prompt() {
        let mut messages = vec![text_message(Role::System, "huge agent system prompt")];
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let mut base = request_with_messages(messages);
        base.tool_choice = Some(language_model::LanguageModelToolChoice::None);
        let merged = merge_request(
            merge_request_shell(&base),
            &[
                "First.".to_string(),
                "Second.".to_string(),
                "Third.".to_string(),
            ],
        );
        assert!(merged.tools.is_empty());
        assert_eq!(merged.tool_choice, None);
        assert_eq!(merged.messages[0].role, Role::System);
        assert_eq!(merged.messages[0].string_contents(), MERGE_SYSTEM_PROMPT);
        let text = request_text(&merged);
        assert!(!text.contains("huge agent system prompt"));
        let first = text.find("Segment 1:\nFirst.").expect("first summary");
        let second = text.find("Segment 2:\nSecond.").expect("second summary");
        let third = text.find("Segment 3:\nThird.").expect("third summary");
        assert!(first < second && second < third);
        assert!(text.contains("later corrections"));
        assert!(
            merged
                .messages
                .last()
                .is_some_and(|message| message.string_contents() == COMPACTION_PROMPT)
        );
    }

    #[test]
    fn merge_batches_fit_the_merge_budget_in_chronological_order() {
        // 20 summaries of 1000 bytes: a 5000-byte budget fits 4 per batch
        // (4 x 1016 = 4064 <= 5000; adding a 5th would exceed it), so the flat
        // reduce becomes 5 ordered batches whose concat is the input order.
        let summaries: Vec<String> = (0..20)
            .map(|index| {
                let mut summary = format!("s{index}:");
                summary.push_str(&"x".repeat(1000 - summary.len()));
                summary
            })
            .collect();
        assert!(summaries.iter().all(|summary| summary.len() == 1000));
        let batches = merge_batches(&summaries, 5_000);
        assert_eq!(batches.len(), 5);
        let flattened: Vec<&String> = batches
            .iter()
            .flat_map(|batch| summaries[batch.clone()].iter())
            .collect();
        assert_eq!(flattened.len(), summaries.len());
        assert!(
            flattened
                .iter()
                .enumerate()
                .all(|(index, summary)| std::ptr::eq(*summary, &summaries[index]))
        );
    }

    #[test]
    fn merge_batches_keep_a_small_count_as_one_flat_batch() {
        let summaries = vec!["a".to_string(), "b".to_string()];
        assert_eq!(
            merge_batches(&summaries, 1_000_000),
            vec![0..2],
            "a small total keeps the single flat merge unchanged"
        );
        assert_eq!(
            merge_batches(&summaries, 0),
            vec![0..2],
            "a zero budget is the legacy flat batch"
        );
    }

    #[test]
    fn merge_batches_isolate_an_over_budget_summary() {
        // The middle summary alone exceeds the 500-byte budget: it becomes
        // its own one-summary batch (the only progress a batched reduce can
        // make on it), and the neighbors keep their own batches.
        let summaries = vec!["tiny".to_string(), "x".repeat(900), "tiny".to_string()];
        let batches = merge_batches(&summaries, 500);
        assert_eq!(batches, vec![0..1, 1..2, 2..3]);
    }

    #[test]
    fn elide_summaries_to_budget_bounds_the_final_merge() {
        let summaries = vec!["x".repeat(600), "y".repeat(600), "z".repeat(600)];
        let elided = elide_summaries_to_budget(&summaries, 1_000);
        let total = MERGE_FIXED_OVERHEAD
            + elided
                .iter()
                .map(|summary| MERGE_LABEL_OVERHEAD + summary.len())
                .sum::<usize>();
        assert!(
            total <= 1_000,
            "the elided summaries must fit the merge budget (got {total})"
        );
        assert!(elided.iter().all(|summary| !summary.is_empty()));

        let small = vec!["a".to_string(), "b".to_string()];
        assert_eq!(
            elide_summaries_to_budget(&small, 1_000),
            small,
            "an already-fitting input is unchanged"
        );

        // Collapse branch: 100 summaries at a 10_000-byte budget leave
        // 98 bytes per summary, below the label + marker allowance, so the
        // result is one elided text. The marker must be inside the budget.
        let many: Vec<String> = (0..100).map(|_| "x".repeat(1_000)).collect();
        let collapsed = elide_summaries_to_budget(&many, 10_000);
        assert_eq!(collapsed.len(), 1, "the collapse branch returns one text");
        let collapsed_total = MERGE_FIXED_OVERHEAD + MERGE_LABEL_OVERHEAD + collapsed[0].len();
        assert!(
            collapsed_total <= 10_000,
            "the collapsed merge must fit the budget (got {collapsed_total})"
        );

        // Branch boundary: per_summary == 208 collapses; 209 keeps one
        // elided text per summary.
        let pair = vec!["x".repeat(1_000), "y".repeat(1_000)];
        assert_eq!(elide_summaries_to_budget(&pair, 544).len(), 1);
        assert_eq!(elide_summaries_to_budget(&pair, 546).len(), 2);
    }

    // ── C2 count-aware cap ──

    #[test]
    fn count_aware_cap_windows_a_fleet_of_subcap_results() -> Result<()> {
        // The fixed 8 KiB floor's blind spot: a fleet of results each under
        // the old floor passed through untouched, so k x sub-cap was
        // unbounded in k. The count-aware cap must window them so the
        // aggregate of windowed results is bounded by budget/2.
        let budget = 160 * 1024;
        // 40 results at ~6 KiB each: 240 KiB total, each under the old
        // 8 KiB floor, all above the count-aware cap.
        let result_text = "x".repeat(6 * 1024);
        let mut messages = vec![text_message(Role::System, "system")];
        for index in 0..40 {
            messages.push(tool_result_message_with_text(
                &format!("result-{index}"),
                &result_text,
            ));
        }
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages.clone());
        let cap = result_window_cap_for(budget, 40);
        assert!(
            cap < 6 * 1024,
            "the count-aware cap for 40 results must be under 6 KiB (budget/2/40 = {})",
            cap
        );
        let original_bytes = history_bytes(&request.messages[1..41])?;
        let (shrunk, stats) = pre_shrink(&request, 1, 41, budget, original_bytes);
        assert_eq!(stats.result_texts, 40);
        assert_eq!(
            stats.windowed_results, 40,
            "every sub-old-floor result is windowed"
        );
        assert!(stats.windowed_bytes > 0);
        assert_ne!(
            shrunk.messages, request.messages,
            "the shrunk copy differs from the original"
        );
        assert_eq!(
            request.messages, messages,
            "the caller's request — the stored history — is never modified"
        );
        Ok(())
    }

    #[test]
    fn count_aware_cap_bounds_the_windowed_fleet_by_budget_half() {
        // The count-aware cap's invariant: k results x cap <= budget/2 while
        // the count governs — the fixed floor's aggregate was unbounded in k.
        for (budget, k) in [
            (160 * 1024, 1),
            (160 * 1024, 10),
            (160 * 1024, 40),
            (32 * 1024 * 1024, 200),
        ] {
            let cap = result_window_cap_for(budget, k);
            assert!(
                cap.saturating_mul(k) <= budget / 2 || cap == MIN_RESULT_WINDOW_BYTES_C2,
                "{k} results x cap {cap} must be bounded by budget/2 (or clamped to the 2 KiB floor)",
                k = k
            );
        }
        // A single result keeps the divisor-based cap: no count pressure.
        assert_eq!(
            result_window_cap_for(160 * 1024, 1),
            result_window_cap(160 * 1024)
        );
        // Zero results: the divisor cap as the harmless default.
        assert_eq!(
            result_window_cap_for(160 * 1024, 0),
            result_window_cap(160 * 1024)
        );
    }

    #[test]
    fn per_pass_byte_attribution_is_reported() -> Result<()> {
        // The instrumentation claim: removed bytes are attributed to the
        // windowing pass and the active per-result cap is surfaced.
        let large = format!("LARGE-{}-END", "x".repeat(200_000));
        let mut messages = vec![text_message(Role::System, "system")];
        messages.push(tool_result_message_with_text("bulk", &large));
        messages.push(tool_result_message_with_text("small", "compact"));
        messages.push(text_message(Role::User, COMPACTION_PROMPT));
        let request = request_with_messages(messages);
        let budget = planned_budget(&request, FALLBACK_BYTES_PER_TOKEN)?;
        let original_bytes = history_bytes(&request.messages[1..3])?;
        let (_, stats) = pre_shrink(&request, 1, 3, budget, original_bytes);
        assert!(
            stats.windowed_bytes > 0,
            "the windowing pass's bytes are attributed"
        );
        assert_eq!(stats.result_texts, 2);
        assert_eq!(stats.windowed_results, 1);
        assert_eq!(stats.result_cap_bytes, result_window_cap_for(budget, 2));
        Ok(())
    }

    /// Stage-4 measurement for the D8 compaction-retirement project. The
    /// protocol was fixed BEFORE this instrument ran (corpus, capacities,
    /// metrics, stop conditions — recorded in
    /// the D8 stage-4 measurement protocol).
    /// Geometry leg: builds a production-shaped compaction request from each
    /// thread's real message sequence (`Message::to_request`) and reports what
    /// `plan_compaction` does at the pre-declared capacities. Fidelity leg:
    /// probes verbatim identifiers from pre-compaction tool-result texts
    /// against stored real compaction summaries. `#[ignore]`d: reads the
    /// machine-local threads DB; a measurement, not an invariant. Run with
    /// `cargo test -p agent --lib live_thread_stage4 -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the machine-local threads DB; a Stage-4 measurement, not an invariant"]
    fn live_thread_stage4_measurement() {
        let home = std::env::var("HOME").unwrap_or_default();
        let db =
            std::path::PathBuf::from(format!("{home}/.local/share/zed-kask/threads/threads.db"));
        assert!(
            db.exists(),
            "threads DB not found at {db:?} — run on the operator machine"
        );
        let uri = format!("file:{}?mode=ro&immutable=1", db.display());
        let run_sqlite = |sql: String| {
            let output = smol::block_on(async {
                smol::process::Command::new("sqlite3")
                    .arg(&uri)
                    .arg(&sql)
                    .output()
                    .await
            })
            .expect("sqlite3 available");
            assert!(output.status.success(), "sqlite query failed: {sql}");
            String::from_utf8_lossy(&output.stdout).to_string()
        };
        let median = |mut xs: Vec<f64>| {
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let n = xs.len();
            if n == 0 {
                f64::NAN
            } else if n % 2 == 1 {
                xs[n / 2]
            } else {
                (xs[n / 2 - 1] + xs[n / 2]) / 2.0
            }
        };

        // ── Geometry leg: top-12 threads by stored bytes (protocol corpus) ──
        let ids = run_sqlite(
            "SELECT thread_id FROM thread_messages GROUP BY thread_id ORDER BY sum(length(data)) DESC LIMIT 12"
                .to_string(),
        );
        let ids: Vec<&str> = ids.lines().filter(|line| !line.is_empty()).collect();
        println!("stage4-geometry corpus n={}", ids.len());
        const PER_THREAD_CAP: usize = 24 * 1024 * 1024;
        let capacities: [(u64, &str); 5] = [
            (1_310_720, "openrouter-endpoint"),
            (1_048_576, "glm-window"),
            (917_504, "rescue-ceiling"),
            (200_000, "mid-window"),
            (80_000, "floor"),
        ];
        let mut reduction_by_cap: [Vec<f64>; 5] =
            [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let mut calls_by_cap: [Vec<f64>; 5] =
            [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for id in &ids {
            let rows = run_sqlite(format!(
                "SELECT data FROM thread_messages WHERE thread_id = '{id}' ORDER BY ix"
            ));
            let mut messages: Vec<crate::thread::Message> = Vec::new();
            let mut consumed = 0usize;
            let mut capped = false;
            for line in rows.split('\n') {
                if consumed > PER_THREAD_CAP {
                    capped = true;
                    break;
                }
                consumed += line.len();
                if let Ok(message) = serde_json::from_str::<crate::thread::Message>(line) {
                    messages.push(message);
                }
            }
            let mut request_messages = vec![text_message(Role::System, "system")];
            for message in &messages {
                request_messages.extend(message.to_request());
            }
            request_messages.push(text_message(Role::User, COMPACTION_PROMPT));
            let request = request_with_messages(request_messages);
            for (cap_ix, (capacity, label)) in capacities.iter().enumerate() {
                let planned =
                    plan_compaction(&request, *capacity, None, false).expect("plan compaction");
                let (plan_kind, segments, calls) = match &planned.plan {
                    CompactionPlan::Single(_) => ("single", 1, 1),
                    CompactionPlan::Segments(segment_requests) => {
                        let count = segment_requests.len();
                        ("segments", count, count + 1)
                    }
                };
                println!(
                    "stage4-geometry id={id} cap={label}({capacity}) capped={capped} original_bytes={} shrunk_bytes={} reduction_pct={:.1} plan={plan_kind} segments={segments} calls={calls} windowed_results={} windowed_bytes={}",
                    planned.shrink.original_bytes,
                    planned.shrink.shrunk_bytes,
                    planned.shrink.reduction_pct(),
                    planned.shrink.windowed_results,
                    planned.shrink.windowed_bytes,
                );
                reduction_by_cap[cap_ix].push(planned.shrink.reduction_pct());
                calls_by_cap[cap_ix].push(calls as f64);
                if *capacity == 1_048_576 && planned.shrink.original_bytes > 0 {
                    // Sensitivity re-plan forcing the 4.0 bytes/token ratio
                    // in-window (the prose-density upper trust edge).
                    let dense = (planned.shrink.original_bytes / 4) as u64;
                    if let Ok(dense_planned) = plan_compaction(
                        &request,
                        *capacity,
                        Some(CalibrationTokens::LastCompleted(dense)),
                        false,
                    ) {
                        let dense_calls = match &dense_planned.plan {
                            CompactionPlan::Single(_) => 1,
                            CompactionPlan::Segments(s) => s.len() + 1,
                        };
                        println!(
                            "stage4-geometry id={id} cap={label}-r4.0 plan-segments={} calls={dense_calls}",
                            match &dense_planned.plan {
                                CompactionPlan::Single(_) => 1,
                                CompactionPlan::Segments(s) => s.len(),
                            }
                        );
                    }
                }
            }
        }
        for (cap_ix, (capacity, label)) in capacities.iter().enumerate() {
            println!(
                "stage4-geometry MEDIAN cap={label}({capacity}) n={} reduction_pct={:.1} calls={}",
                reduction_by_cap[cap_ix].len(),
                median(reduction_by_cap[cap_ix].clone()),
                median(calls_by_cap[cap_ix].clone())
            );
        }

        // ── Fidelity leg: threads with a stored Summary compaction ──
        let compaction_threads = run_sqlite(
            "SELECT thread_id FROM thread_messages WHERE data LIKE '%\"Compaction\"%' GROUP BY thread_id ORDER BY sum(length(data)) DESC LIMIT 12"
                .to_string(),
        );
        let compaction_threads: Vec<&str> = compaction_threads
            .lines()
            .filter(|line| !line.is_empty())
            .collect();
        println!("stage4-fidelity corpus n={}", compaction_threads.len());
        let extensions = [
            "rs", "toml", "md", "json", "sh", "py", "ts", "js", "lock", "yml", "yaml", "txt",
        ];
        let mut pass_rates: Vec<f64> = Vec::new();
        for id in &compaction_threads {
            let rows = run_sqlite(format!(
                "SELECT data FROM thread_messages WHERE thread_id = '{id}' ORDER BY ix"
            ));
            let mut summary: Option<String> = None;
            let mut probe_texts: Vec<String> = Vec::new();
            for line in rows.split('\n') {
                if summary.is_some() {
                    break;
                }
                let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                    continue;
                };
                if let Some(compaction) = value.get("Compaction") {
                    if let Some(text) = compaction
                        .get("Summary")
                        .and_then(|s| s.as_str())
                        .map(str::to_string)
                    {
                        summary = Some(text);
                        break;
                    }
                }
                collect_tool_result_texts(&value, &mut probe_texts);
            }
            let Some(summary) = summary else {
                println!("stage4-fidelity id={id} skipped=no-stored-summary");
                continue;
            };
            // Pre-declared probe extraction: extension-bearing path tokens and
            // backtick-quoted spans (4..=80 chars), distinct, capped at 30.
            let mut probes: Vec<String> = Vec::new();
            let add_probe = |token: &str, probes: &mut Vec<String>| {
                let token = token.trim_matches(|c: char| {
                    matches!(
                        c,
                        '.' | ',' | ':' | ';' | ')' | ']' | '(' | '"' | '\'' | '`' | '*'
                    )
                });
                if token.len() >= 4 && token.len() <= 80 && !probes.iter().any(|p| p == token) {
                    probes.push(token.to_string());
                }
            };
            for text in &probe_texts {
                for token in text.split(|c: char| {
                    c.is_whitespace()
                        || matches!(
                            c,
                            '"' | '\''
                                | '`'
                                | '('
                                | ')'
                                | '['
                                | ']'
                                | '{'
                                | '}'
                                | ','
                                | ':'
                                | ';'
                                | '|'
                                | '*'
                        )
                }) {
                    if extensions
                        .iter()
                        .any(|ext| token.ends_with(&format!(".{ext}")))
                    {
                        add_probe(token, &mut probes);
                    }
                }
                let mut rest = text.as_str();
                while let Some(start) = rest.find('`') {
                    let after = &rest[start + 1..];
                    if let Some(end) = after.find('`') {
                        add_probe(&after[..end], &mut probes);
                        rest = &after[end + 1..];
                    } else {
                        break;
                    }
                }
            }
            probes.truncate(30);
            if probes.len() < 10 {
                println!(
                    "stage4-fidelity id={id} skipped=too-few-probes({})",
                    probes.len()
                );
                continue;
            }
            let present = probes
                .iter()
                .filter(|probe| summary.contains(probe.as_str()))
                .count();
            let pass_pct = present as f64 * 100.0 / probes.len() as f64;
            println!(
                "stage4-fidelity id={id} probes_total={} probes_present={} pass_pct={:.1}",
                probes.len(),
                present,
                pass_pct
            );
            pass_rates.push(pass_pct);
        }
        println!(
            "stage4-fidelity MEDIAN n={} pass_pct={:.1}",
            pass_rates.len(),
            median(pass_rates)
        );
    }

    /// Walk a stored message JSON value for every tool-result text string.
    /// The stored `Agent` rows carry tool results in a `tool_results` map
    /// (`AgentMessage`'s serialization: `tool_results: {id: ToolResult}`),
    /// and a `UserMessage` may also carry inline results — walk both shapes.
    fn collect_tool_result_texts(value: &serde_json::Value, texts: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(results) = map.get("tool_results").and_then(|r| r.as_object()) {
                    for result in results.values() {
                        collect_result_content_texts(result, texts);
                    }
                }
                if let Some(content) = map.get("content").and_then(|c| c.as_array()) {
                    for item in content {
                        if let Some(result) = item.get("ToolResult") {
                            collect_result_content_texts(result, texts);
                        }
                    }
                }
                for (_, child) in map {
                    collect_tool_result_texts(child, texts);
                }
            }
            serde_json::Value::Array(items) => {
                for child in items {
                    collect_tool_result_texts(child, texts);
                }
            }
            _ => {}
        }
    }

    fn collect_result_content_texts(result: &serde_json::Value, texts: &mut Vec<String>) {
        let Some(content) = result.get("content").and_then(|c| c.as_array()) else {
            return;
        };
        for part in content {
            if let Some(text) = part.get("Text").and_then(|t| t.as_str()) {
                texts.push(text.to_string());
            }
        }
    }

    #[test]
    fn elision_terminates_cleanly_when_floor_makes_zero_byte_reduction() {
        // S108-F01 falsifier 1: an indivisible segment whose non-elidable ToolUse
        // payload alone exceeds the budget, paired with a Text part > ELISION_FLOOR_BYTES.
        // Previously, eliding to `keep = ELISION_FLOOR_BYTES` (256) produced a ~369-byte
        // string (> 256) that was re-selected on every iteration with 0 byte reduction.
        let huge_input = format!("{{\"blob\":\"{}\"}}", "x".repeat(250_000));
        let mut messages = vec![
            text_message(Role::System, "system"),
            LanguageModelRequestMessage {
                role: Role::Assistant,
                content: vec![
                    MessageContent::Text("a".repeat(1_000)),
                    MessageContent::ToolUse(LanguageModelToolUse {
                        id: "oversized-call".into(),
                        name: "terminal".into(),
                        raw_input: huge_input.clone(),
                        input: LanguageModelToolUseInput::Text(huge_input),
                        is_input_complete: true,
                        thought_signature: None,
                    }),
                ],
                cache: false,
                reasoning_details: None,
            },
            tool_result_message_with_text("oversized-call", &"b".repeat(370)),
            text_message(Role::User, COMPACTION_PROMPT),
        ];
        let request = request_with_messages(messages.clone());
        let err = plan_compaction(&request, 80_000, None, false)
            .err()
            .expect("un-fittable non-elidable segment must fail cleanly without spinning");
        assert!(
            err.to_string()
                .contains("compaction segment cannot fit the model's input budget"),
            "unexpected error: {err}"
        );

        // S108-F01 falsifier 2: a 368-byte text part (> ELISION_FLOOR_BYTES = 256)
        // whose elided replacement with marker is >= 368 bytes (0 byte reduction)
        // breaks cleanly without mutating or inflating the message.
        let original_text = "c".repeat(368);
        messages = vec![text_message(Role::Assistant, &original_text)];
        let direct_err = elide_history_to_budget(&mut messages, 300)
            .expect_err("368-byte text cannot shrink to 300 bytes at 256-byte floor + marker");
        assert!(
            direct_err
                .to_string()
                .contains("compaction segment cannot fit the model's input budget"),
            "unexpected error: {direct_err}"
        );
        assert_eq!(messages[0].string_contents(), original_text);
    }
}
