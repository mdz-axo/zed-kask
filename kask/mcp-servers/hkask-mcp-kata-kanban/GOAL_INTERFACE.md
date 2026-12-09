# Goal ownership boundary

Goals separate immutable requirements, worker progress, independent assessment,
and authenticated human decisions. Forecasts are optional and resolve only
against the human outcome. No probability is synthesized for ordinary goals.

## Reference model

Four published layers anchor this contract; the canonical anchor-model record
with full citations is `kask/docs/research/goal-reference-models.md` (research
run 6eb1d124a8cb38c4; candidate adjudication: research run 97cbe8789bda3545).
Declaration — goal-setting theory (Locke & Latham 2002): criteria are specific,
observable functional conditions. Expectation protection — the goal is a
contract (Hadfield-Menell & Hadfield 2018), baselined per
ISO/IEC/IEEE 29148: the specification is frozen under a digest, verified by
independent methods, changed only through a successor record. Operating
routine — PDCA (Shewhart/Deming) and the Toyota Improvement Kata + Coaching
Kata (Rother 2010): the Check measures against the frozen target condition and
is never the executor's own verdict on itself; one obstacle, one experiment.
Separation and authority — Shah et al. 2022 and Amodei et al. 2016 with
structural corrigibility (Hadfield-Menell et al. 2016/2017): worker verdicts,
machine evidence and human closure are distinct records at every step.
Considered, not adopted: OKR (revisable objectives conflict with the frozen
contract); SMART (subsumed).

## Supported data

**Forward-only policy:** obsolete goal-schema data is discarded, not migrated.
There is no backward compatibility contract. Obsolete stored goal rows and their
recall projections are removed by an explicit one-time reset, not a runtime
migration, archive, or compatibility subsystem.

**Executed reset — 2026-11-02 (operator ruling, disposition B):** ten stored
schema-3 goal rows (written under the pre-removal schema-3 shape; census 10
obsolete / 0 current) and all
ten `curator:goal:` recall projections were removed by the env-gated one-time
reset (later retired from the test suite once the migration was closed). The activation goal
3e024639-c477-4d65-8006-25c845f7801f (human closure accomplished_achieved
2026-10-21, one completed independent assessment) was among them; its frozen
specification is preserved in the reset commit message, and re-declaration is
the operator's option (a fresh lineage — `supersedes` cannot resolve a removed
row).

**Schema evolution:** a change to the stored row shape bumps schema version 3
to a successor — the version bump, not an in-place field swap, is what retires
a shape. Rows of a superseded version, and schema-3 rows still carrying fields
retired by a removal ruling, are obsolete data under the Forward-only policy.
The current field set is pinned key-for-key by test
(`goal_row_shape_is_pinned_to_the_current_schema`), and retired names are
pinned as visible decode failures that leave stored bytes unchanged
(`retired_verdict_fields_fail_decode_and_leave_stored_bytes_unchanged`).

The version tracks whether stored rows still decode, nothing else. `Goal`'s
own keys are closed (`deny_unknown_fields`), so removing or renaming one makes
every stored row undecodable and needs the bump. A change every stored row
still decodes under needs none: a criterion is `{ description }` and ignores
unknown keys, so the always-null `llm_prompt` it once carried was removed in
place, with rows written either way reading under both builds
(`criteria_store_only_their_description_and_older_rows_still_read`).

The canonical `kanban:goal` row is keyed by the goal ID. Only schema version **3**
is accepted. `goal_list(owner)` returns `Vec<Goal>`. The MCP route exposes two
projections of it (2026-11-30 tightening): **`compact` (the default)** —
one small record per goal (id, text truncated to 240 chars, criteria count,
derived `state`/`closure`/`outcome`, assessment and correction counts,
`forecast_status`, timestamps) under a `counts` envelope with `open`/`closed`/
`total`/`not_shown` — and **`full`** — the complete records, *with assessor
artifact bytes elided* (`content` replaced by an `[elided: N bytes ...]`
marker that keeps `sha256` and `byte_count`). `kanban_goal_get` returns the
full record with artifact bytes elided by default; `include_evidence: true`
returns them (still bounded by the 16-file / 64 KiB / 256 KiB consent
capture). Artifact bytes never cross the MCP boundary in a list response, in
either view. Optional `status: open|closed` filters; `limit` (default 100)
caps the page with overflow disclosed as `counts.not_shown`. Closed goals
remain visible. Caller ownership is checked before decoding.
Unsupported versions, malformed current records, key/owner mismatches and duplicate
canonical identities fail visibly rather than being silently omitted. Query failures
remain errors. There is no rejected-row map, rejection cache, historical-key
discovery, or machine resolver.

`Goal` retains the declaration/source, criterion IDs and specification digest,
original native closure, human corrections, assessment attempts with exact
observed input and result/failure, optional frozen forecast, and score history. `revision` advances when that meaningful state changes.
`indexed_revision` records the last current-state recall publication; there is
no separate dirty flag, snapshot backlog, or per-event delivery receipt.

## Service operations

Ordinary MCP routes are create, judge, get, and list. Judge is a read: it
checks a worker verdict against the frozen criteria and stores nothing, so it
moves neither `revision` nor the recall record. The service also accepts
trusted native closure/correction. `goal_scan_for_host()` is a native scheduling
read, not an MCP route: it returns `HashMap<WebID, Vec<Goal>>` from one full-store
query with per-owner schema, ownership, key and duplicate-identity checks. Ordinary
`goal_list(owner)` filters the caller's rows before the common canonical decoder;
invalid current records fail the read visibly. Scheduling still
uses the same bounded, fair work loop; per-goal transitions re-read and claim
canonical state normally rather than relying on the scan snapshot.

The service owns two complete background work operations:

- `goal_assess(id, owner, capture, assess)` owns claim acquisition, expiry,
  input persistence, result validation, conditional finalization, and scoring,
  and returns `Completed` or `Failed` only when this call claimed and finalized
  an attempt. `NotAttempted` means the work was already complete or another
  process holds the live claim, so the caller must not charge it as its own
  success or failure.
  The callbacks only capture evidence and request independent inference.
  A private token and expiry coordinate separate processes. An active claim
  skips capture/inference; an expired attempt becomes a retained failure.
  Late results cannot complete another attempt. Callers do not send claim,
  completion, failure, digest, or replay envelopes.
- `goal_index_current(id, owner, prepare)` refreshes forecast eligibility and
  owns the canonical revision check and index acknowledgment. Preparation
  embeds outside the database lock and returns a synchronous publisher.
  Under the canonical immediate transaction, the service rejects a changed
  revision, runs publication only if still dirty, and records that revision.
  The publisher must not call back into the canonical store. This lock order
  is canonical store then destination memory store.

Closure/correction replay uses exact input equality, not a redundant payload
hash. Human corrections append without changing original closure time or
artifact-access consent. Changed requirements declare a successor goal.

## Native authority and evidence

`NativeGoalHost` is a native-only dependency boundary, not an MCP route.
The host receives the trusted kanban execution owner at composition and uses it
for both preparation and submission ownership checks. Managed kata-kanban's
child configuration excludes `HKASK_WEBID`, so bootstrap and native composition
share `WebID::anonymous()`; a regression pins that allowlist assumption. This
preserves process-scoped ownership, not per-session or authenticated-human ownership.
Neither requested goal contents nor worker-supplied source fields grant ownership.
`goal_tools.rs` separately captures the initiating actor/session for native
interaction provenance and requires a concrete human `ActionChoice`; workers
supply only goal identity and evidence references.
The six closure choices preserve accomplished/stop independently of
achieved/not-achieved/unknown. Corrections are separate human interactions.

Before reads, the prompt discloses exact paths/digests, assessor and semantic
indexer sharing, retained contents, and retries. Native approval permits only
bounded local UTF-8 regular files: 16 entries, 64 KiB contents each, 256 KiB
aggregate reads including growth probes. Descriptor-relative nofollow reads
reject unsafe paths/symlinks. There is no execution, network fetching, or
producer-authenticity claim.

Exact fetched contents or explicit unavailable/mismatch receipts are persisted
before inference. The assessor sees only the frozen specification, manifest,
and observed artifacts—not human labels, forecast or scores.
No fetched contents produces deterministic Unknown without a model request.
Completion must cover each criterion once, and support/contradiction must cite
actually fetched digest-matched IDs. Strict `AssessmentResult` and
`CriterionFinding` decoding rejects extra fields. Model findings never replace
the human outcome, in either direction of disagreement.

## Optional human-outcome forecasts

A declaration may freeze proposition, probability, horizon, resolution deadline,
execution policy, resources, matched baseline probability and cohort, with
`resolver: {"kind":"human_acceptance"}` and fixed-at-declaration update policy.
Declaration must precede the horizon, and the deadline cannot precede it.
Scoring waits for an assessment attempt result, including visible failure.
Only an explicit known human outcome whose **original closure time** falls
inside the frozen window is eligible. Corrections relabel that original event;
they do not move it into the window. Unknown is unscored; old scores remain
history rather than becoming a current resolution. Baseline loss zero has
undefined skill. Scores never change recall-memory confidence.

## One current recall record

The bridge writes one `curator:goal:<id>` / `current` memory, containing the
current meaningful canonical state and histories, not coordination/delivery
fields. It uses existing `MemoryStore` semantic write/revision publication to
commit the row and vector atomically. Revision replaces the previous memory
and embedding rather than appending snapshots.

Every dirty publication requests a fresh vector from the current provider,
checks requested/actual model identity and vector count, and verifies exact
passage/vector/index visibility. Unconfirmed producer identity is not treated
as permission to reuse a cached alias vector. Publication and acknowledgment
run under the canonical revision lock, preventing an older preparation from
overwriting newer indexed state across processes. A destination commit followed
by failed canonical acknowledgment leaves dirty work: restart either reuses
the exact current row/vector or atomically repairs that single record for the
active producer. Canonical goals are never deleted by successful indexing.

The scheduled host remains gated by `curator.always_on`; disabling it warns and
retains work. Missing inference/indexing capabilities are visible and retryable
under a host-local bounded backoff: assessment and projection fail independently
at 30s, 60s, 120s, then a 300s cap, and eight consecutive failures pause that
stage. Success resets its stage; a native closure or correction resets both; a
restart clears the host-local state and permits a fresh bounded episode. The
pause and retry counters are scheduling state, not canonical goal state, so the
canonical row shape and schema version are unchanged. The native goal prompt
reports a scheduled or paused retry when one exists; the retry map stays private
to the host that owns the scheduling decision. Tests cross public MCP create,
distinct native-session attribution, actual native tools and the drainer with
file-backed stores. Foreign ownership is denied before prompting and again
at submission, even with forged native-looking declaration source. Native inputs
reject identity/source fields; only an offered explicit selection records a
decision. These are not deployed-editor end-to-end claims; changed native assembly
still requires rebuild, restart and actual human interaction.
