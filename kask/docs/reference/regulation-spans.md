---
title: "Regulation Span Registry — Reference"
audience: [developers, operators, agents]
last_updated: 2026-12-23
version: "0.42.4"
status: "Active"
domain: "Core"
mds_categories: [domain, curation]
---

# Regulation Span Registry

## 1. Purpose

Regulation uses two related observability forms:

1. tracing events, emitted with a `reg.*` target for process-local diagnostics; and
2. persisted `RegulationRecord` values, carrying a validated `Span`, actor, cybernetic phase, observation, and optional outcome metadata (`kask/crates/hkask-types/src/event.rs:16-28`, `kask/crates/hkask-types/src/event.rs:364-410`).

A tracing target is not automatically a persisted Regulation record. The tool paths below are intentionally separated so documentation does not turn a log label into a fictional persisted operation.[^otel-spans][^beer-cybernetics]

**In-host tracing delivery (operator-approved record, 2026-09-30).** In
the zed host there is no global `tracing` subscriber in a standard build
(the only ones in the repo are the cfg-gated Tracy layer,
`crates/ztracing/src/lib.rs:87`, and the wasm layer). In-host `tracing`
events still reach the operator's log file through tracing's `log`
feature — enabled graph-wide by zed's `crates/rpc/Cargo.toml:35`
(`tracing = { features = ["log"] }`) — which emits `log` records when
no subscriber is active; `zlog` writes them to `Zed-Kask.log`, printing
the record's module path (`crates/zlog/src/zlog.rs:73-78`). Two
consequences: (a) the pathway depends on an upstream crate's feature
flag — dropping it would silently remove these lines (empirically
confirmed working: 2,173 forwarded child-stderr lines in the 2026-09-30
live log); (b) under a Tracy build the fallback stops firing and the
same lines move to Tracy. MCP *child* processes always have their own
stderr subscriber (`server/transport.rs:42-46`); the host forwards their
stderr lines into this pathway (`kask/crates/hkask-mcp/src/runtime.rs`).

## 2. Canonical namespace and typed-span surface

`CANONICAL_NAMESPACES` is the source of truth for accepted `reg.*` roots and sub-namespaces (`kask/crates/hkask-types/src/event.rs:75-154`). `SpanNamespace::new` validates a full namespace; `SpanNamespace::parse` accepts short or full forms, and hierarchical validation allows descendants of a registered root (`kask/crates/hkask-types/src/event.rs:156-271`).

`SpanKind` currently has 7 variants. `Span::from_kind` converts each variant to the canonical namespace/path pair in `namespace_and_path` (`kask/crates/hkask-types/src/event.rs:405-442`):

| Group | Typed variants |
| --- | --- |
| Tool dispatch | `ToolCompleted` |
| Curation and variety | `CurationDirectiveAcknowledged`, `VarietyAlgedonicAlert` |
| Outcome assessment | `LoopMetricsTelemetry`, `ToolOutcomeBreakdown` |
| Inference resilience | `InferenceCircuitTransition`, `InferenceObservedRecovery` |

The former `ImpactVerified`, `ActionBlocked`, and `RegulatoryPlateauDetected` variants were removed 2026-12-09 with the retired impact/plateau pathways; they were not serde-decoded, so no historical row depends on them.

`CyclePhase` is `Sense | Compute | Compare | Act`; there is no `Verify` phase (`kask/crates/hkask-types/src/event.rs:488-494`).

`SpanCategory` is the typed dispatch key for span-category-dependent logic — a closed
classification of a namespace's `short_name()` prefix: `Cybernetics` (`variety`,
`outcome`, `alert`), `Curation` (`curation`, `spec`), `Inference`, `Skill`, `Memory`
(historical — `reg.pod*`/`reg.connector*`, pods removed 2026-09-09; the variant
remains so archived events still classify), and `Unknown` for anything else, so
the caller decides the fallback policy explicitly (`kask/crates/hkask-types/src/event.rs:260-281`).

**The `reg.*` prefix is reserved.** `SpanNamespace::parse` prepends `reg.` to a short
form and `short_name()` strips it (`kask/crates/hkask-types/src/event.rs:210-219,232-235`);
a namespace is valid only if it or a prefix segment is registered in
`CANONICAL_NAMESPACES` (`is_canonical`, `kask/crates/hkask-types/src/event.rs:176-188`).
Plain observability tracing targets outside the registry live on `hkask.*`
instead — e.g. `hkask.mcp`, `hkask.regulation`, `hkask.sensor.ocr`, `hkask.paths`.
Kask tracing targets using the `reg.*` prefix must be registered in
`CANONICAL_NAMESPACES` or retargeted to `hkask.*`; performative log targets belong
on `hkask.*`, not `reg.*` (`DIVERGENCE.md:210-214`, enforced by the reg-canonical
gate scanning `kask/crates/` and `kask/mcp-servers/`).

`LoopMetricsTelemetry` carries `delay_ms`, `delivery_coverage`, `outcome_coverage`, `outcome_pending`, `outcome_not_applicable`, `outcome_unknown`, `fidelity_score`, the trigger, and the deviation/advisory counts. `delivery_coverage` is retained dispositions over deviations; `outcome_coverage` is `null` until a verified/failed outcome is observed (never a fabricated 0 or 1), then cumulative `verified / (verified + failed + pending)` so it stays computed across quiet cycles. Notify is `outcome_not_applicable`; a retained Escalate opens one `outcome_pending` intervention keyed by its condition. The loop-owned `OutcomeLedger` resolves that intervention exactly once from `AlertEscalationSink` observations: the correlated `Gemba walk` board card reaching verification-gated Done is `verified` (a `kanban_task_verify` receipt exists by construction; its evidence is caller-supplied, not native human acceptance), a bound card absent from a successfully-read board is terminal `unknown` (excluded from the denominator), and `failed` is reserved at 0 until a structured negative-verdict surface exists. Each resolution also emits `reg.outcome.intervention` with its cited evidence, because the coalesced loop-quality row can suppress a resolution cycle. After a restart, the first successful board reconcile also returns the currently open condition cards it already reads, and the loop adopts them as pending interventions through the same condition-keyed `ensure_pending`: pre-restart open review work counts toward `outcome_pending` and verifies normally, repeated reconciles do not double-count, adoption binds `card_task_id` directly so the stale-open guard cannot block it, Done cards stay history with no outcome or span, and a failed board read adopts nothing. No rollout-progress score is computed (the impact pathway was removed 2026-10-31) and no advice-review progress score exists. An unchanged persistent condition is summarized with `steady_state_heartbeat` and `suppressed_steady_state_cycles`; clearing is marked with `condition_cleared`. The per-condition pending-alert ledger emits live once per condition transition, retries board delivery while unconfirmed at a bounded cadence, and persists archive fallback once per condition (failed persistence retries); clearing the disposition clears the ledger entry, so a recurrence emits again as a new transition. Idle heartbeat, archive retention, and the diagnostic alert-log cap remain separate mechanisms.

## 3. Actual MCP tool outcome paths

### 3.1 Child-server response measurements

Every server using the framework-level `execute_tool` wrapper gets one shared success boundary (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:77-149`). It:

- records elapsed `duration_ms`;
- aggregates inference `usage` inside a per-call task-local scope;
- applies the server's optional response annotation;
- returns the canonical `content` envelope;
- propagates `McpToolError` unchanged on failure.

The wrapper emits no child-side outcome event, avoiding unconsumed `reg.tool` stderr trace duplication on the child process. Durable reliability and variety evidence remains on the two host dispatch paths below.

### 3.2 Governed runtime dispatch: `reg.mcp` path with `ToolCompleted`

For tools invoked through `McpRuntime`, governance performs the per-window call-meter check, dispatches the tool, then constructs a `RegulationRecord` using `SpanKind::ToolCompleted` and persists it through the configured event sink (`kask/crates/hkask-mcp/src/runtime.rs`). The observation records `server`, `tool`, `calls`, and success/failure status. Persistence failure is surfaced with a warning at target `reg.mcp`.

The same dispatch then records the result in `CyberneticsLoop::record_outcome` and the tool name in the variety feed (`kask/crates/hkask-mcp/src/runtime.rs`). Reliability is aggregated by MCP server name; tool names provide the observed variety states.

### 3.3 Agent context-server dispatch: outcome forwarding

Agent-initiated context-server tools do not pass through `McpRuntime::invoke`. `ContextServerTool::run` therefore wraps `run_inner`, classifies the result, and calls `agent::record_mcp_tool_outcome(server, tool, success, error_kind)` (`crates/agent/src/tools/context_server_registry.rs:987-1017`; `run_inner` at `:1031-1041`).

The composition root installs the recorder. Its closure logs a trace at `reg.tool.agent`, then asynchronously forwards the outcome and tool-name variety state into the shared Regulation ledger (`crates/zed/src/main.rs:930-953`). This makes agent-path and governed-runtime calls converge on the same per-server reliability domain without relying on a child-process trace.

## 4. Other live span families

The canonical registry currently includes these live roots and selected descendants (`kask/crates/hkask-types/src/event.rs:75-154`):

| Family | Selected current namespaces |
| --- | --- |
| MCP | `reg.mcp`, `reg.mcp.cap`, `reg.mcp.media.face` |
| Tool tracing | `reg.tool`; hierarchical descendants such as `reg.tool.agent` are valid |
| Inference | `reg.inference` and the typed circuit-transition/recovery paths |
| Outcome | `reg.outcome` |
| Memory | `reg.memory`, `reg.memory.decay`, `reg.memory.encode` |
| Skills | `reg.skill` plus hierarchical per-skill outcome and operator-feedback descendants |
| Pipelines | `reg.pipeline` and registered triage, PDF, chunk, and OCR descendants |

`RegulationSpan` remains the small cross-cutting enum for `Curation` and `MemoryEncode`; its `emit` method writes target `reg` with `reg_domain` and `operation` fields (`kask/crates/hkask-types/src/regulation.rs:108-144`). Domain-specific emitters use their own registered namespace strings.

## 5. Query and feedback loop

The live query surface is programmatic. `RegulationLedger` exposes health, alerts, variety, per-domain calibration, outcomes, and skill feedback through `kask/crates/hkask-regulation/src/runtime.rs`. The cycle consumes per-domain outcome rates and emits a tool-domain breakdown via `SpanKind::ToolOutcomeBreakdown`. `curator_algedonic_log` uses the archive's newest-first operational query and declares `ordering: "newest_first"`; chronological replay keeps the separate oldest-first query.

The default variety window and expected-variety controls are defined in the Regulation runtime and algedonic manager (`kask/crates/hkask-regulation/src/runtime.rs`, `kask/crates/hkask-regulation/src/algedonic.rs`). Settings-dependent thresholds are wired at the composition root rather than inferred from tracing output.

## 6. Adding a span

1. Add or confirm the namespace root in `CANONICAL_NAMESPACES` (`kask/crates/hkask-types/src/event.rs:75-154`).
2. Add a `SpanKind` only when a typed constructor is shared and useful; map it in `namespace_and_path` (`kask/crates/hkask-types/src/event.rs:433-443`).
3. Add a validation test proving the constructed namespace is canonical.
4. Choose the real path: tracing for diagnostics, `RegulationRecord` persistence for durable cybernetic evidence, or both.
5. If the observation feeds reliability or variety, wire it to `record_outcome` or `increment_variety`; a trace line alone does not close the loop.
6. Mirror canonical-registry changes in `kask/scripts/check-reg-canonical.sh`.

## Footnotes

[^otel-spans]: OpenTelemetry. (2024). *OpenTelemetry Specification*. Cloud Native Computing Foundation. https://opentelemetry.io/docs/specs/otel/

[^beer-cybernetics]: Beer, S. (1979). *The Heart of Enterprise*. John Wiley & Sons.
