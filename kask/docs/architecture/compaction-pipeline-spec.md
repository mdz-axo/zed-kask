---
title: "Compaction Pipeline Specification"
audience: [developers, architects, agents]
last_updated: 2026-12-16
version: "1.3.0"
status: "Active"
domain: "Core"
mds_categories: [domain, trust, lifecycle]
---

# Compaction Pipeline Specification

Status: ratified 2026-09-29 (operator direction: the deterministic
pre-screening stage must do real work — "use basic logic to create
deterministic steps to clean up… the deterministic linguistic capabilities
are underutilized"). Supersedes the `ThreadCondenser` manual-precompression
hook (D8, `46f9c476a2`), which measurably shrank nothing on real coding
threads: the incident thread's manual compaction request carried 3,187,749
of the turn's 3,247,298 text-input tokens (a 1.8% reduction), because every
deterministic policy exempted exactly the content a coding thread is made
of (protected code-reading tools, JSON, error results, the latest
exchange), and automatic compaction skipped the deterministic stage
entirely.

## Purpose

Compaction replaces a thread's history with an LLM-written summary so the
thread can continue inside the model's context window. The pipeline's job
is to make that rescue **succeed for any history size** and **cheap** (the
deterministic stage, not the LLM, removes the bulk), provided the classifier
model is configured and can disable thinking. After a successful compaction,
subsequent requests carry the summary instead of the history — this is what
accelerates everything downstream.

## Pipeline

Three entry points trigger the same pipeline. All three resolve the same
compaction model: the classifier model from Settings > Kask > Models
(`kask.models.classifier_model`, or the kask default when absent), never the
thread model. Privacy-marked threads are the D100 exception and compact on
their own local model.

1. **Manual** — the operator invokes `/compact` (`Thread::compact`, the
   unconditional target).
2. **Automatic** — the threshold check before each request in a turn
   (`perform_compaction_if_needed`, keyed off the last completed request's
   usage vs the effective input ceiling).
3. **PromptTooLarge rescue** (`perform_prompt_too_large_rescue`, 2026-09-29)
   — the provider rejected a turn request because input + output reserve
   exceeded the context window. The threshold check is discrete (it sees the
   *previous* request's usage), so one round whose growth exceeds the
   remaining headroom sails past it; the rescue runs one forced compaction
   and the turn retries against the compacted history. Bounded to one rescue
   episode per turn; gated on auto-compaction being enabled; the turn's
   not-yet-answered prompt stays verbatim after the summary. The rejection's
   reported input-token count is the rescue compaction's calibration
   denominator — at rescue time the last completed request's usage predates
   the growth that caused the rejection, and the 2.0 fallback can
   over-budget token-dense content. Transient failures of the rescue
   compaction retry inside the rescue (the shared `RetryStrategy`
   machinery — the threshold path retries through the turn loop, which the
   rescue cannot use without re-sending the known-oversized request);
   the whole episode is the turn's one rescue. The rescue does
   NOT mark token-limit-exceeded — the synthesized usage would re-fire the
   threshold check on the next loop iteration, and a successful rescue
   refreshes the usage indicator with the retry's real report. Every
   fall-through path (disabled, nothing to summarize, rescue compaction
   failed) keeps the old fatal behavior, including the marking.

```mermaid
flowchart TD
    A[Compaction requested] --> B[Resolve classifier model]
    B --> B2{Can disable thinking?}
    B2 -->|no| X[Refuse: CompactionRequiresNonThinkingModel]
    B2 -->|yes| C[Build request copy with thinking off]
    C --> D[Calibrate byte budget]
    D --> D2{Preserve prefix & unshrunk fits?}
    D2 -->|yes| J[Single summary call]
    D2 -->|no| E[Pre-shrink request copy]
    E --> E2[Head+tail windowing]
    E2 --> F{Fits budget?}
    F -->|yes| J
    F -->|no, splittable| G[Balanced N segments]
    F -->|no, indivisible| H[Last-resort elision]
    G --> I[Concurrent segment summaries]
    H --> J
    I --> K[Concurrent chronological merge batches]
    K --> L[Summary inserted into thread]
    J --> L
    L --> M[Stored history untouched]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-ARCH-COMPACTION-001
verified_date: 2026-12-16
verified_against: crates/agent/src/thread.rs:3930@Thread::compact; crates/agent/src/thread.rs:4778@Thread::perform_compaction_if_needed; crates/agent/src/thread.rs:4849@Thread::perform_prompt_too_large_rescue; crates/agent/src/thread.rs:4965@Thread::stream_compaction; crates/agent/src/kask_compaction.rs:143@plan_compaction; crates/agent/src/kask_compaction.rs:238@plan_two_half_compaction; crates/agent/src/kask_compaction.rs:341@merge_batches
status: VERIFIED
-->

## Stage specification

### Stage 0 — Request construction (native, `thread.rs`)

`build_compaction_request` renders the system prefix, the history, and
`COMPACTION_PROMPT` (`crates/agent_settings/src/prompts/compaction_prompt.txt`).
The compaction model is the classifier model from Settings > Kask > Models
(`kask.models.classifier_model`, or the kask default when absent), never the
thread model: the thread model may not allow thinking to be turned off, and
the operator should not have to reason about thinking settings to compact.
Privacy-marked threads are the D100 exception — they compact on their own
local model, never the cloud classifier. When
`PromptCompactionStrategy::PreserveRequestPrefix` is active on the thread's
own model, tools (`tool_choice: None`) and speed are preserved so the
provider's prompt cache can hit. Thinking is **always disabled**: compaction
requires a non-thinking request because reasoning consumes the output budget
before the summary is written. A classifier model that cannot disable thinking
(`supports_thinking && !supports_disabling_thinking`) is refused in
`stream_compaction` before dispatch with `CompactionRequiresNonThinkingModel`,
which names `kask.models.classifier_model` as the remedy. This supersedes the
former D37 lowest-effort branch for reasoning-only compaction models; that
branch is retired, not a fallback. D37's surviving title-generation and
commit-message retry handling is unrelated to compaction.

**Post-compaction request order.** `extend_request_history_until`
(`crates/agent/src/thread.rs`) emits the summary first, then retained
user-authored messages, then post-summary history. The summary is context; it
never appears after the user instruction it summarizes. The newest non-empty
user message is preserved verbatim even when it exceeds the 80,000-byte
older-history budget; the budget then applies only to older user messages.
A latest instruction that makes the request too large surfaces through the
existing prompt-too-large path rather than being silently truncated. This is
a context-fidelity invariant, not an instruction-hierarchy enforcement
boundary. Pins: `test_mid_turn_user_instruction_follows_conflicting_summary`,
`test_latest_user_message_is_not_truncated_by_retained_budget`,
`test_compaction_inserts_before_new_user_and_requests_compacted_window`,
`test_thread_summary_request_uses_compacted_history`,
`test_thread_title_request_uses_compacted_history`, and
`test_retained_users_truncate_oldest`.

### Stage 1 — Budget calibration (`kask_compaction` §2)

- Input capacity: `compaction_input_capacity(max_input_tokens,
  max_total_tokens, max_output_tokens)` of the compaction model.
- Bytes-per-token: the current history's model-visible bytes over a
  provider-reported token count — the provider's own count of roughly the
  same content. Provenance decides the trust rule:
  - The rescue's **exact** PromptTooLarge rejection count is trusted at any
    finite positive ratio: it counted this same history, so a high ratio is
    real density, not a stale denominator.
  - The last completed request's reported input tokens (cache reads
    included) are trusted only within **[1.0, 4.5] bytes/token**; outside
    that window the denominator is stale (e.g. a thread rescued after
    growing past its window) and the measured fallback **2.0** applies
    (live zed-kask tool output measured 2.0; prose runs ~4).
- Budget: `capacity x ratio x 0.85` (safety factor), minus the measured
  per-request overhead (system prefix + instruction + segment-context
  allowance).
- Property: the ratio cancels out of the fit decision — a history is
  segmented exactly when its token count exceeds ~85% of capacity,
  independent of content density. The asymmetry that picks the dense end
  for the fallback: an over-large budget produces a request the provider
  rejects (the failure this pipeline exists to prevent); an over-small
  budget adds concurrent segments. Segments are only "cheap wall time"
  when they can succeed — a mandatory-reasoning model can spend the whole
  output budget on one segment, which is why the non-thinking guard exists.
- A capacity below `MIN_COMPACTION_CONTEXT_WINDOW` (80,000 tokens) is not
  a usable budget: no shrink, legacy two-half split, no fit guarantee.

### Stage 2 — Deterministic pre-shrink (`kask_compaction` §1)

Runs on the **request copy only** — the stored thread history is never
modified. One pass over every tool-result text between the system prefix
and the instruction:

| Transform | Policy | Marker |
|-----------|--------|--------|
| Head+tail windowing | text over the per-result cap → head half + marker + tail half | cap = **count-aware**: `clamp(budget/2/k, 2 KiB, 64 KiB)` capped by `clamp(budget/32, 8 KiB, 64 KiB)`, where `k` is the history's tool-result count — so the pass's aggregate is bounded by the budget; **no exemptions** — tool name, JSON shape, error state, and position do not change the policy | `[… compaction elided N bytes to fit the context budget; the full text remains in the thread history …]` |

**Anchoring (2026-10-18 grounding pass, verified sources).** The windowing
pass — the pipeline's measured most-effective pass (86% of bytes removed in
the 2026-10-18 log sample) — is anchored to Liu et al., *Lost in the Middle*
(arXiv:2307.03172, TACL 2023; abstract retrieved and verified 2026-10-18):
model performance on long inputs "is often highest when relevant information
occurs at the beginning or end of the input context, and significantly
degrades when models must access relevant information in the middle" — so
keeping head+tail is attention-justified, and cutting the middle costs the
least. The same finding justifies the aggressive 2 KiB floor: the windowed
middle is the weak-attention region. The pipeline's tiering — stored history
as the slow tier, summary as the fast tier — follows virtual context
management (Packer et al., *MemGPT*, arXiv:2310.08560: hierarchical memory
tiers with data movement between fast and slow memory).

**Run-length collapse deleted (2026-10-31).** The 2026-10-18 census
measured the pass at 0.0% median bytes on real threads (re-measured
2026-10-31 with the same result), and its only citation was the RLE
compression precedent — a value citation, not a requirement. The pass,
its pins, and the census instrument were removed under the same falsifier
rule that dropped C4: a pass must be anchored to a reference model *or*
measured effective.

**C2 count-aware cap (operator ruling 2026-10-18).** The fixed 8 KiB
per-result floor left the pass's aggregate unbounded in the result count
(`k × 8 KiB`): a thread with 40 results at 6–8 KiB each carried 240–320 KiB
through untouched, forcing multi-segment plans. The cap is now also bounded
by the count — each result gets at most `budget/(2k)` bytes, floored at
2 KiB — so the fleet's aggregate is bounded by the budget. The floor dropped
from 8 KiB to 2 KiB because the summarization prompt extracts
Goal/Constraints/Progress/Decisions/Next Steps/Critical Context/Relevant
Files, which live at a result's head and tail; ~50 lines of boundary
survive.

**C1/C3 and C4 not built — the census gate (operator ruling 2026-10-18).**
Cross-result block dedup and tool-use↔result dedup (C1/C3) were proposed and
gated on a dry-run census: build only if duplicate-block bytes ≥ 5% of
history bytes on the median real thread. The 2026-10-18 census over 12
real threads read **2.5% median** (range 0.4–26.6%) — below the gate, so
both arms are dropped, not built. The parameterized-run collapse (C4)
measured **0.0% median** (max 652 bytes in the richest thread) on the same
census — measurably inert on this workload — and no context-management or
compression source governs it, so it is dropped as well: a proposed pass
must be anchored to a reference model *or* measured effective, and C4 is
neither. The census instrument was deleted with the run-length pass
(2026-10-31): all three of its adjudication questions were answered, so
a re-open rebuilds the instrument rather than re-runs it.

Why windowing and not the condenser's line-selection algorithms: the
flashrank-style mid-content `...` elision corrupts structured output (the
reason `NO_COMPRESS_TOOLS` exists for ingestion), while head+tail
windowing cannot corrupt structure — it is the bounded-display idiom, and
the marker states exactly what was removed and where the full text
remains. The summarizer needs the gist of a 500-line `read_file`, not
every line.

Why no exemptions: the previous policy exempted protected tools, JSON,
errors, and the latest exchange — and thereby exempted ~everything a
coding thread contains, which is why it shrank 1.8% on the incident
thread. On a copy with honest markers, uniform windowing is safe; the
stored original is the ground truth.

### Stage 3 — Planning (`kask_compaction` §3–§5)

- **Prefix-cache fast path:** when `PreserveRequestPrefix` is active and the
  unshrunk history already fits `budget`, skip pre-shrink and return a single
  untouched request so the provider's KV cache hits on the conversation prefix.
- Otherwise, against the **shrunken** layout, at safe boundaries only (a tool
  call is never separated from its result; no outstanding tool use at a cut):
  - Fits budget → **single pass** (one LLM round-trip, no double-summarization
    loss, immediate UI streaming).
  - Over budget, splittable → **balanced N segments**: with
    `n = ceil(remaining/budget)` segments left, a segment closes at the
    first safe boundary past `remaining/n` bytes, never past budget — no
    single request is near-window when boundaries allow a finer split. Tool
    definitions are stripped on segment requests because the inserted segment
    header breaks conversation prefix caching.
  - Over budget, indivisible → **last-resort elision** of the whole history
    copy to budget (the same head+tail primitive).
- **Output-limit retry (2026-12-06):** when a budget-planned single-pass
  summary reaches the model's output limit, the Single request is re-planned
  through the named two-half helper (`plan_two_half_compaction`) and retried
  once. The Single request already fit the input budget, so each half keeps
  that fit while halving the summary's output demand. A history with no safe
  cut returns Single again and surfaces the original error; an
  already-segmented plan never retries. The retry is bounded to one attempt
  and commits nothing on failure. Segment and merge output-limit failures
  are surfaced without retry — with a non-thinking classifier model, a
  summary that exhausts the output cap is pathological, and a retry would
  multiply provider calls without evidence it helps.
- **Proposed extension — verification-anchored preferred cuts
  (2026-12-10):** [§Verification-anchored compaction](#verification-anchored-compaction-design-note-folded-2026-12-11)
  proposes marking safe cuts that follow verification-class tool results as
  preferred and letting the existing balanced segmenter prefer them within
  budget. Source: Sage-A1.5 (arXiv:2610.28578) §2.1.2, which uses
  intermediate verification points as compression boundaries. The proposal
  keeps the harness's deterministic planning; it does not adopt the paper's
  model-initiated compression. Design only — no implementation.

### Stage 4 — Dispatch and merge (native lifecycle, `thread.rs`)

Segments summarize concurrently in batches of ≤ 8
(`MAX_CONCURRENT_SEGMENT_SUMMARIES`); summaries merge chronologically
through concurrent ordered merge batches (also ≤ 8) via `merge_batches`
regardless of completion order. Merge calls use a lightweight shell
(`merge_request_shell`) with a minimal 1-line merge system prompt and no tool
definitions, allowing the full unshrunk request to be dropped before the Map
phase begins. Per-call high-water usage accounting prevents concurrent streams
from being conflated. Truncation (`StopReason::MaxTokens`) drains final usage
but rejects the summary; empty/failed/cancelled phases never commit a marker.
The output-limit failure is a typed `CompactionOutputLimit`, distinct from the
typed `EmptyCompactionSummary`, so the single-pass retry discriminates it
without matching error strings.

## Invariants

1. The stored thread history is never modified by planning, shrinking, or
   elision — every transform applies to a request copy.
2. Every elision carries an in-band marker naming the elided byte count
   and where the full text remains.
3. A tool call is never separated from its result.
4. Summaries merge chronologically, preserving later corrections and
   unresolved conflicts (the merge instruction).
5. Failure, cancellation, or truncation at any phase commits nothing.
6. Below the 80K-token compaction floor, behavior is the documented
   legacy two-half split (bytes balance, no token-fit guarantee). The
   output-limit retry reuses the same two-half construction through
   `plan_two_half_compaction`; it supplies the fit premise the legacy path
   lacks by passing the already-fitting Single request.

## Observability

`stream_compaction` logs the shrink outcome when it reduced anything, with
byte attribution so a no-op stage is visible as a zero:

```
Compaction deterministic pre-shrink: 6_412_331 -> 1_204_882 bytes (81% reduction; 23 results, cap 10485 bytes, 41 result texts; windowed: 23 results / 5_207_449 bytes)
```

The segmented path logs the merge call's cost:

```
Compaction merge call: 3 summaries merged; merge-call input tokens: 4_812
```

The merge-call token count comes from the same per-call usage accounting
the summary calls already run (`collect_compaction_summary_with_usage`),
so the bytes-vs-tokens trade of a segment plan is measurable from the log
without new machinery (operator ruling 2026-10-18).

A near-zero reduction on a large history is a policy smell an operator
can see directly — the failure mode that hid the previous no-op stage.

The `Agent Compaction Completed` telemetry event carries the model limits and
plan/output facts needed to diagnose output-limit failures:

- `max_tokens` is the compaction model's context window
  (`max_token_count()`); `max_output_tokens` is the completion reserve
  (`max_output_tokens()`), absent when the model publishes no separate output
  cap. The two limits are distinct: the reserve is part of the window, not an
  additional allowance.
- `plan_kind` (`single`, `segments`, `segments_retry`, `single_no_cut`) and
  `budget_bytes` describe the plan.
- `summary_bytes`, `output_tokens`, and `reasoning_bytes` preserve the **first**
  top-level Single/final-merge call. On an output-limit retry they therefore
  keep the failed Single attempt's facts, including a possible
  `summary_bytes=Some(0)`, for failure diagnosis.
- `final_summary_bytes`, `final_output_tokens`, and `final_reasoning_bytes`
  track the **last** top-level call. After a succeeded `segments_retry`, these
  describe the successful final merge; on a direct success they equal the
  first-call fields, and on failure they describe the last top-level attempt.

History bytes remain in `ShrinkStats`; the fields are populated on the existing
success/failure/cancel emission path, with `progress.is_some()` marking the
top-level Single/final-merge calls so concurrent segment calls do not race the
telemetry. Because D122 makes the telemetry queue inert,
`CompactionTelemetry::emit` also writes the diagnostic fields to the local log
at info level (the `Compaction telemetry:` line in `Zed-Kask.log`); that line,
not the telemetry event, is the durable diagnostic surface.

## Failure modes

| Mode | Behavior |
|------|----------|
| No usable budget (capacity < 80K tokens) | Legacy two-half split; may exceed the provider limit (documented) |
| Stale calibration denominator | Ratio outside trust window → discarded → 2.0 fallback |
| Content-mix drift after calibration | 0.85 safety factor absorbs it; a segment 400 would surface as a compaction error |
| Segment cannot fit even fully elided | Typed error, surfaced; compaction fails without committing |
| Compaction model cannot disable thinking | Refused before dispatch with `CompactionRequiresNonThinkingModel`, naming `kask.models.classifier_model`; no provider call |
| Single-pass summary reaches the model output limit | One bounded retry through the two-half helper; a no-cut history or a failed retry surfaces the error and commits nothing |
| Segment summary reaches the model output limit | Surfaced without retry; compaction commits nothing |
| Merge summary reaches the model output limit | Surfaced without retry; compaction commits nothing |
| Indivisible history | Single elided call (last resort) |
| Single message larger than the whole window | Unrescuable by design: stored history is never modified and the trailing prompt is preserved verbatim, so the rescue fires, the retry is rejected again, the once-per-turn bound stops a second rescue, and the turn dies with the usage marking |
| Transient failure of the rescue compaction | Retries inside the rescue, bounded by the shared `RetryStrategy` machinery (the threshold path retries through the turn loop; the rescue cannot — the loop-top check will not re-fire, and routing through the loop would re-send the known-oversized request). Permanent errors fail the rescue immediately |

### Interaction inventory

The triggers, the usage marking, and the threshold check interact; these
edges are designed, not accidental:

- **Marking → threshold (fall-through path):** a dead PromptTooLarge turn
  marks synthesized usage; the NEXT turn's threshold check sees it and
  auto-compacts before its first request — the thread self-heals one turn
  later (pinned by `test_prompt_too_large_marking_self_heals_next_turn`).
- **Marking → threshold (rescue path):** the rescue deliberately does NOT
  mark — the synthesized usage would re-fire the threshold check at the top
  of the next loop iteration, compacting a second time over the
  just-compacted window.
- **Reported tokens → calibration (rescue path):** the rejection's parsed
  input-token count is the calibration denominator for the rescue
  compaction; without it the 2.0 fallback can over-budget token-dense
  content and the rescue's own summarization request would be rejected
  (pinned by `reported_token_count_keeps_dense_history_segments_within_capacity`).
- **Rescue → threshold (post-compaction):** the inserted Compaction message
  guards the loop-top check (`compaction_ix > usage_ix` → no-op), so a
  successful rescue cannot trigger an immediate second compaction.

## Reference models

The pipeline is a composition of published techniques; each stage names
its analytical basis:

- **Run-length collapse: deleted (2026-10-31).** The 2026-10-18 census
  measured this pass at 0.0% median bytes on real coding threads
  (re-measured 2026-10-31 with the same result); its only citation was the
  RLE compression precedent — a value citation, not a requirement — so the
  pass, its pins, and the census instrument were removed under the same
  falsifier rule that dropped C4: a pass must be anchored to a reference
  model *or* measured effective.
- **Parameterized-run collapse: dropped (2026-10-18).** Proposed as
  value-abstracted RLE (lines identical except a trailing numeric field →
  first/last + range marker); measured 0.0% median on the real-thread census
  and governed by no source — dropped under the same falsifier rule that
  dropped C1/C3.
- **Head/tail windowing (bounded-display truncation)** — the per-result
  cap is the standard `head`/`tail` composition used for bounded display
  of bulk text (logs, streams). Chosen over mid-content extractive
  selection because it cannot corrupt structure; the marker carries the
  provenance. The count-aware cap (C2) bounds the pass's aggregate, not
  just each result: `k` results × per-result cap ≤ budget/2. **Anchored to
  Liu et al., *Lost in the Middle* (arXiv:2307.03172, TACL 2023; abstract
  retrieved and verified 2026-10-18):** model performance on long inputs
  is highest when relevant information occurs at the beginning or end of
  the context and degrades in the middle — so retaining head+tail is
  attention-justified and the elided middle is the weak-attention region.
- **Virtual context management / memory tiering (Packer et al., *MemGPT*,
  arXiv:2310.08560; abstract retrieved and verified 2026-10-18)** — the
  pipeline's architecture is a two-tier memory system: the stored thread
  history is the slow tier (never modified, the ground truth the markers
  point back to), the inserted summary is the fast tier, and compaction is
  the data movement between them. This anchors the map-reduce staging and
  the marker's "the full text remains in the thread history" provenance
  contract.
- **Verification-point compression (Sage-A1.5 Team, Shanghai Artificial
  Intelligence Laboratory, *Sage-A1.5: From Long-Horizon Execution to
  Scientific Exploration with Capability Composition*, arXiv:2610.28578,
  2026)** — §2.1.2 proposes intermediate verification points as natural
  boundaries for consolidating exploration history. The design note adapts
  the boundary idea to the harness's preferred-cut policy; the paper's
  in-weights verification and model-initiated stage records are explicitly
  not adopted.
- **Extractive-before-abstractive staging** — the deterministic passes are
  lossy-extractive (they select what the summarizer will see); the LLM
  pass is abstractive (it writes the summary). The staging principle —
  cheap deterministic selection before expensive semantic compression —
  follows the classic extractive-summarization line (Luhn, 1958, "The
  Automatic Creation of Literature Abstracts"), with windowing replacing
  word-frequency saliency because the content is structured, not prose.
- **Map-reduce hierarchical summarization** — segments summarize
  independently (map) and merge chronologically (reduce): the
  divide-and-conquer summarization pattern for documents exceeding a
  model's window (the map-reduce computation pattern: Dean & Ghemawat,
  2004; hierarchical/recursive summarization as used by LLM chaining
  frameworks for long documents). The reduce round is bounded: when the
  combined summaries exceed the merge call's byte budget, summaries merge
  in ordered batches, each of which fits the budget (added 2026-10-31 —
  the flat single merge over-windowed exactly at the extreme segment counts
  the map stage exists for).
- **Balanced chain-partition** — balanced segment packing minimizes the
  largest request (wall time is bounded by the largest concurrent call).
  The objective is contiguous chronological balance — a balanced
  chain-partition, not Graham LPT scheduling: the list-scheduling analogy
  is directional only and no approximation bound transfers (corrected
  2026-10-31; no behavioral change — the balanced-packing objective is
  what is pinned).
- **Empirical ratio calibration** — the bytes-per-token ratio is fitted
  from the provider's own usage reports rather than assumed, with a
  trust window to reject stale measurements: constant-fitting against
  the authoritative oracle (the provider's tokenizer) instead of a
  guessed constant.

Internal references: `DIVERGENCE.md` D8 (the seam record and its
supersession history), `MIN_COMPACTION_CONTEXT_WINDOW` (the native
auto-compaction floor), the upstream Zed compaction lifecycle
(`stream_compaction` keeps streaming, usage accounting, cancellation,
and summary insertion native), and `hkask-condenser` (the ingestion-time
compressor — a separate consumer with its own protected-tools policy,
`NO_COMPRESS_TOOLS`; it no longer participates in compaction).

## Pins

- `kask_compaction.rs` planner suite: `pre_shrink_windows_oversized_results_and_keeps_small_ones`,
  `pre_shrink_has_no_exemptions_on_the_summarizer_copy`,
  `calibration_decides_segmentation_in_tokens_not_bytes`,
  `below_floor_capacity_keeps_legacy_two_half_plan`,
  `replay_only_raw_output_does_not_distort_planning`,
  `two_half_plan_balances_bytes_and_keeps_indivisible_history_single_pass`,
  `sub_cap_over_budget_history_plans_budget_fitting_segments`,
  `oversized_tool_result_is_windowed_not_split`,
  `oversized_indivisible_prose_elides_for_summarizer_only`,
  `balanced_packing_keeps_the_largest_segment_small`,
  `merge_request_lists_summaries_in_chronological_order_and_strips_agent_prompt`,
  `preserve_prefix_fast_path_skips_pre_shrink_when_unshrunk_fits`.
- `kask_compaction.rs` C2 count-aware cap (2026-10-18):
  `count_aware_cap_windows_a_fleet_of_subcap_results`,
  `count_aware_cap_bounds_the_windowed_fleet_by_budget_half`.
- `kask_compaction.rs` instrumentation (2026-10-18):
  `per_pass_byte_attribution_is_reported`. The live-thread measurement
  harness `live_thread_compaction_measurement` (test-only, `#[ignore]`d;
  protocol pre-declared in the D8 compaction review) measured the
  real corpus: 22.7% median pre-shrink reduction at the governing
  capacity, 26.7% median verbatim-identifier survival in stored summaries.
- `kask_compaction.rs` bounded merge (2026-10-31): `merge_batches` splits
  the reduce into ordered batches that each fit the merge budget; pinned
  by `merge_batches_fit_the_merge_budget_in_chronological_order`,
  `merge_batches_keep_a_small_count_as_one_flat_batch`,
  `merge_batches_isolate_an_over_budget_summary`.
- `thread.rs` integration (real `Thread::compact` path):
  `test_compaction_pre_shrinks_oversized_tool_results`,
  `test_segmented_compaction_over_budget_history`,
  `test_oversized_indivisible_history_compacts_via_elision`,
  `test_two_half_compaction_runs_concurrently_then_merges_in_order`,
  `test_two_half_compaction_failure_or_cancellation_saves_nothing`,
  `test_manual_compact_forces_summary` (now also proves compaction no
  longer consults the condenser), `test_mid_turn_user_instruction_follows_conflicting_summary`,
  `test_latest_user_message_is_not_truncated_by_retained_budget`,
  `test_compaction_inserts_before_new_user_and_requests_compacted_window`,
  `test_thread_summary_request_uses_compacted_history`,
  `test_thread_title_request_uses_compacted_history`, and
  `test_retained_users_truncate_oldest` (post-compaction request order and
  latest-user retention).
- `turn_loop.rs` PromptTooLarge rescue (real `turn_loop::handle_request_error` path — moved from `run_turn_internal` in the 2026-12-15 turn-loop recomposition):
  `test_prompt_too_large_rescue_compacts_and_retries` (the rescue fires, the
  turn retries against the compacted history, the turn's prompt stays
  verbatim), `test_prompt_too_large_rescue_is_bound_to_once_per_turn`,
  `test_prompt_too_large_rescue_respects_disabled_auto_compact`,
  `test_prompt_too_large_rescue_retries_transient_compaction_failure`
  (a transient summarization failure retries inside the rescue and the
  turn still completes), `test_prompt_too_large_marking_self_heals_next_turn`
  (the dead-turn marking makes the next turn's threshold check compact
  first).
- `kask_compaction.rs` rescue calibration:
  `reported_token_count_keeps_dense_history_segments_within_capacity`
  (the reported count's plan fits the token capacity on dense content;
  the 2.0 fallback over-plans — the datum is load-bearing).
- `tests/mod.rs` dead-turn marking (fall-through path, auto-compact
  disabled): `test_prompt_too_large_marks_token_usage_exceeded`,
  `test_prompt_too_large_uses_reported_token_count`.

  ## Verification-anchored compaction (design note, folded 2026-12-11)

  **Status:** PROPOSAL — design only, no implementation. Source: Sage-A1.5
  (arXiv:2610.28578) §2.1.2, which proposes intermediate verification points as
  natural boundaries for compressing exploration history. This note adapts the
  idea to the D8 compaction pipeline; it does not adopt the paper's
  model-initiated compression. "Verification point" is the paper's descriptive
  term; `onto_anchor("verification point")` resolves only to the coarse
  `core:5w1h_core` rung, so the operational definition below is a
  harness-specific policy over tool names, not a claimed ontology.

  **Problem.** D8 compaction segments an over-budget history at structural safe
  cuts and balances bytes. It has no notion of where a claim was checked, so a
  segment can end between a verification result and the assistant message that
  interprets it. The paper's observation is that verification episodes are
  natural semantic boundaries: after a check, the exploration segment is
  complete enough to compress.

  **Current condition (measured 2026-12-10).**
  `history_layout` (`crates/agent/src/kask_compaction.rs:606-642`) computes
  `cuts` from tool-use/result pairing and message role only; it never reads
  `LanguageModelToolResult.tool_name`. `segment_requests`
  (`crates/agent/src/kask_compaction.rs:682-742`) chooses cuts by byte balance
  with no semantic preference. The result type already carries `tool_name`, so
  the signal is present in the request. Baseline:
  `cargo test -p agent --lib kask_compaction` → 21 passed, 1 ignored; no
  verification-aware cut exists.

  **Design decisions.**

  1. **The signal is a subset of safe cuts.** `HistoryLayout` gains
     `preferred_cuts: Vec<usize>`, computed inside the same `history_layout`
     walk. A preferred cut is always also a safe cut, so the
     tool-use/result pairing invariant is inherited. Seam:
     `history_layout` (`crates/agent/src/kask_compaction.rs:606`). Invariant:
     `preferred_cuts ⊆ cuts`. Oracle: a unit test asserting every preferred
     cut is present in `cuts` for a mixed history.
  2. **A verification point is a verification-class tool result.** A
     conservative, pure allowlist classifies tool names:
     `is_verification_tool(name: &str) -> bool`. v1 members:
     `diagnostics`, `lean_check`, `lisp_eval`, `kanban_goal_judge`,
     `kanban_task_verify`, `corpus_ground_generated_qa`, `corpus_ingest_qa`,
     `experiment_seal`, `selection_record`. Evidence-gathering tools
     (`read_file`, `grep`, `web_search`, `web_extract`, `fetch`) and
     `spawn_agent` are excluded: gathering is not checking, and subagent
     output is untrusted (D128). `terminal` is excluded in v1 because
     `tool_name` alone cannot distinguish `cargo test` from `ls`;
     classifying terminal commands is a named follow-up. Oracle: table tests
     over the allowlist and over excluded tools.
  3. **Keep the check with its interpretation.** A verification result is
     followed by an assistant message that interprets it. The walk sets a
     `verification_pending` flag on a verification-class result and marks
     the **next** safe cut at or after the following assistant message as
     preferred, then clears the flag. Invariant: the preferred cut is at or
     after that assistant message, never on the tool-result message itself.
  4. **Preference never breaks the budget.** `segment_requests` keeps its
     byte-balanced target. Among safe cuts within budget, it prefers the
     earliest preferred cut at or after the balance target; otherwise it
     falls back to the current `chosen` / `last_cut_within` logic. A
     preferred cut is never chosen if it exceeds the budget. Invariants:
     every segment stays within budget; a history with no verification
     results produces a byte-identical plan; a preferred cut is chosen only
     within budget.
  5. **Measure deterministically first, judge quality later.** Phase 1 is a
     deterministic metric: the fraction of segment boundaries that are
     verification points, plus the existing budget/fit invariants. Target:
     100% when a preferred cut is available within budget, with zero budget
     regressions. The claim that verification-anchored segments produce
     *better summaries* is a separate hypothesis requiring an LLM-judged
     before/after eval through the experiment MCP; it must not be claimed
     from the deterministic metric.

  **Non-goals.** Model-initiated compression or stage records; any change to
  Stages 0–2 or stored thread history; terminal-command classification (v1
  limitation); wiring the D94 claim gate or goal verdicts into the message
  stream.

  **Risks and open questions.** Allowlist drift (keep it in one named
  function with table tests); over-preference unbalancing segments
  (mitigated by the budget invariant and fallback); terminal verification is
  the common coding case (if the deterministic metric shows few preferred
  cuts on real coding histories, the terminal classifier becomes the next
  obstacle); summary fidelity is unmeasured until the sealed experiment
  runs.

  **Implementation sketch (when accepted).**
  `crates/agent/src/kask_compaction.rs`: add `preferred_cuts` to
  `HistoryLayout`, add `is_verification_tool`, extend the `history_layout`
  walk and `segment_requests` cut selection; tests in the same file
  (`preferred_cuts_are_safe_cuts`,
  `verification_tool_allowlist_is_explicit`,
  `preferred_cut_follows_the_interpretation`,
  `no_verification_history_plan_is_unchanged`,
  `verification_rich_history_prefers_verification_boundaries`,
  `over_budget_verification_exchange_still_elides`); update this
  specification's Stage 3 and diagram-alignment block in the same change;
  verify with `cargo test -p agent --lib kask_compaction`,
  `./script/clippy -p agent`, and the D8 compaction pins in
  `crates/agent/src/thread.rs`.

  **Relation to existing seams.** D8: a Stage-3 planning-policy extension;
  Stages 0–2 and the stored-history invariant are untouched. D94 (claim
  gate): turn-level records, not request messages; v1 does not consume them.
  D128 (IFC provenance): `spawn_agent` output is untrusted and excluded from
  the allowlist.

  **Reference.** Sage-A1.5 Team, Shanghai Artificial Intelligence
  Laboratory. (2026). *Sage-A1.5: From Long-Horizon Execution to Scientific
  Exploration with Capability Composition*. arXiv:2610.28578.
  <https://arxiv.org/abs/2610.28578>. D10 license class for `zk-ref-open`
  ingestion: `arxiv_nonexclusive` (proposed; operator approval required
  before any corpus mutation).
