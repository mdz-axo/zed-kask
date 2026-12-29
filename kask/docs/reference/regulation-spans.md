---
title: "Regulation Span Registry — Reference"
audience: [developers, operators, agents]
last_updated: 2026-12-29
version: "0.42.5"
status: "Active"
domain: "Core"
mds_categories: [domain, curation]
---

# Regulation Span Registry

| Need | Section |
| --- | --- |
| Tracing events vs persisted `RegulationRecord` delivery | [§1 Purpose](#1-purpose) |
| Canonical `reg.*` namespaces, `SpanKind` (9 variants), `SpanCategory` | [§2 Canonical namespace and typed-span surface](#2-canonical-namespace-and-typed-span-surface) |
| `LoopMetricsTelemetry`, `OutcomeLedger`, restart adoption | [§2.1 `LoopMetricsTelemetry` and `OutcomeLedger`](#21-loopmetricstelemetry-and-outcomeledger) |
| Governed runtime (`reg.mcp`) vs agent (`reg.tool.agent`) paths | [§3 Actual MCP tool outcome paths](#3-actual-mcp-tool-outcome-paths) |
| Live span families & programmatic query surface | [§4 Other live span families](#4-other-live-span-families) · [§5 Query and feedback loop](#5-query-and-feedback-loop) |
| Checklist for adding a new span | [§6 Adding a span](#6-adding-a-span) |

## 1. Purpose

Regulation uses two related observability forms:

1. tracing events, emitted with a `reg.*` target for process-local diagnostics; and
2. persisted `RegulationRecord` values, carrying a validated `Span`, actor, cybernetic phase, observation, and optional outcome metadata (`kask/crates/hkask-types/src/event.rs:16-28`, `kask/crates/hkask-types/src/event.rs:364-410`).

A tracing target is not automatically a persisted Regulation record. The tool paths below are intentionally separated so documentation does not turn a log label into a fictional persisted operation.[^otel-spans][^beer-cybernetics]

**In-host tracing delivery (operator-approved record, 2026-09-30).** Standard Zed host builds install no global `tracing` subscriber; only the cfg-gated Tracy layer (`crates/ztracing/src/lib.rs:87`) and wasm layer exist. In-host `tracing` events still reach `Zed-Kask.log` through tracing's `log` feature, enabled graph-wide by `crates/rpc/Cargo.toml:35`. When no subscriber is active, `tracing` emits `log` records and `zlog` writes them with their module path (`crates/zlog/src/zlog.rs:73-78`).

This fallback carries two consequences. First, dropping that upstream feature flag would silently stop log delivery (2,173 forwarded child-stderr lines were observed in the 2026-09-30 live log). Second, a Tracy build disables the fallback and routes those lines to Tracy instead. MCP child processes install their own stderr subscriber (`kask/crates/hkask-mcp-server/src/server/transport.rs:42-46`), and the host forwards child stderr into this pathway (`kask/crates/hkask-mcp/src/runtime.rs`).

## 2. Canonical namespace and typed-span surface

`CANONICAL_NAMESPACES` is the source of truth for accepted `reg.*` roots and sub-namespaces (`kask/crates/hkask-types/src/event.rs:75-154`). `SpanNamespace::new` validates a full namespace; `SpanNamespace::parse` accepts short or full forms, and hierarchical validation allows descendants of a registered root (`kask/crates/hkask-types/src/event.rs:156-271`).

`SpanKind` currently has **9 variants**. `Span::from_kind` converts each variant to its canonical namespace/path pair in `namespace_and_path` (`kask/crates/hkask-types/src/event.rs:405-451`):

| Group | Typed variants |
| --- | --- |
| Tool dispatch | `ToolCompleted` |
| Curation and variety | `CurationDirectiveAcknowledged`, `VarietyAlgedonicAlert` |
| Outcome assessment | `LoopMetricsTelemetry`, `ToolOutcomeBreakdown`, `InterventionOutcome` |
| Inference resilience | `InferenceCircuitTransition`, `InferenceObservedRecovery` |
| Agent turn execution | `TurnExecutionCost` (`reg.agent.turn_cost`) |

The former `ImpactVerified`, `ActionBlocked`, and `RegulatoryPlateauDetected` variants were removed 2026-12-09 with the retired impact/plateau pathways; they were not serde-decoded, so no historical row depends on them.

`CyclePhase` is `Sense | Compute | Compare | Act`; there is no `Verify` phase (`kask/crates/hkask-types/src/event.rs:488-494`).

`SpanCategory` is the typed dispatch key for category-dependent logic (`kask/crates/hkask-types/src/event.rs:260-281`). It classifies each namespace's `short_name()` prefix into six variants: `Cybernetics` (`variety`, `outcome`, `alert`), `Curation` (`curation`, `spec`), `Inference`, `Skill`, `Memory` (retained for archived `reg.pod*`/`reg.connector*` events after the 2026-09-09 pod removal), and `Unknown`. Returning `Unknown` forces callers to choose a fallback policy explicitly.

**The `reg.*` prefix is reserved.** `SpanNamespace::parse` prepends `reg.` to a short
form and `short_name()` strips it (`kask/crates/hkask-types/src/event.rs:210-219,232-235`);
a namespace is valid only if it or a prefix segment is registered in
`CANONICAL_NAMESPACES` (`is_canonical`, `kask/crates/hkask-types/src/event.rs:176-188`).
Plain observability tracing targets outside the registry live on `hkask.*`
instead — e.g. `hkask.mcp`, `hkask.regulation`, `hkask.sensor.ocr`, `hkask.paths`.
Kask tracing targets using the `reg.*` prefix must be registered in
`CANONICAL_NAMESPACES` or retargeted to `hkask.*`; performative log targets belong
on `hkask.*`, not `reg.*` (enforced by `kask/scripts/check-reg-canonical.sh` scanning `kask/crates/` and `kask/mcp-servers/`).

### 2.1 `LoopMetricsTelemetry` and `OutcomeLedger`

`LoopMetricsTelemetry` (`kask/crates/hkask-types/src/event.rs:420`) records loop health per cycle: `delay_ms`, `delivery_coverage`, `outcome_coverage`, `outcome_pending`, `outcome_not_applicable`, `outcome_unknown`, `fidelity_score`, the trigger, and deviation/advisory counts.

| Metric or event | Semantics |
| --- | --- |
| `delivery_coverage` | Retained dispositions divided by total deviations. |
| `outcome_coverage` | `null` until a verified or failed outcome is observed (never a fabricated `0` or `1`); then cumulative `verified / (verified + failed + pending)` across quiet cycles. |
| `outcome_not_applicable` | `Notify` dispositions. |
| `outcome_pending` | Opened once per condition by a retained `Escalate` disposition. |
| `steady_state_heartbeat` / `suppressed_steady_state_cycles` | Summarizes an unchanged persistent condition; clearing emits `condition_cleared`. |

**Intervention resolution (`OutcomeLedger`):** The loop-owned `OutcomeLedger` (`kask/crates/hkask-regulation/src/cybernetics_loop/outcome.rs:34-53`) resolves each pending intervention exactly once from `AlertEscalationSink` observations. A correlated `Gemba walk` card reaching verification-gated Done resolves as `verified` (a `kanban_task_verify` receipt exists by construction; its evidence is caller-supplied, not native human acceptance). A bound card absent from a successfully read board resolves as terminal `unknown` and is excluded from the denominator. `failed` stays reserved at `0` until a structured negative-verdict surface exists. Each resolution also emits `SpanKind::InterventionOutcome` (`reg.outcome.intervention`, `kask/crates/hkask-types/src/event.rs:427,444`) with its cited evidence, because coalesced loop-quality rows can suppress a resolution cycle.

**Restart adoption:** On the first successful board reconcile after restart, the loop adopts open condition cards through condition-keyed `OutcomeLedger::ensure_pending` (`kask/crates/hkask-regulation/src/cybernetics_loop/outcome.rs:47-60`). Pre-restart open cards count toward `outcome_pending` and verify normally without double-counting. Adoption binds `card_task_id` directly so the stale-open guard cannot block it. Done cards remain history with no outcome or span, and a failed board read adopts nothing. No rollout-progress score (impact pathway removed 2026-10-31) or advice-review progress score is computed.

**Pending-alert ledger:** The per-condition pending-alert ledger (`kask/crates/hkask-regulation/src/runtime.rs`) emits live once per condition transition, retries unconfirmed board delivery on a bounded cadence, and persists archive fallback once per condition (retrying failed persistence). Clearing the disposition removes the ledger entry so a recurrence emits as a new transition. Idle heartbeat, archive retention, and the diagnostic alert-log cap remain separate mechanisms.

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

For tools invoked through `McpRuntime`, governance performs the per-window call-meter check, dispatches the tool, then constructs a `RegulationRecord` using `SpanKind::ToolCompleted` and persists it through the configured event sink (`kask/crates/hkask-mcp/src/runtime.rs`). The observation records `server`, `tool`, `calls`, `status`, wall-clock `duration_ms`, optional forwarded in-band `usage`, and `error_kind` on failure. Persistence failure is surfaced with a warning at target `reg.mcp`.

The same dispatch then records the result in `CyberneticsLoop::record_outcome` and the tool name in the variety feed (`kask/crates/hkask-mcp/src/runtime.rs`). Reliability is aggregated by MCP server name; tool names provide the observed variety states.

### 3.3 Agent context-server dispatch: outcome forwarding

Agent-initiated context-server tools do not pass through `McpRuntime::invoke`. `ContextServerTool::run` therefore wraps `run_inner`, classifies the result, and calls `agent::record_mcp_tool_outcome(server, tool, success, error_kind)` (`crates/agent/src/tools/context_server_registry.rs:997-1026@ContextServerTool::run`; `run_inner` at `:1042`).

The composition root installs the recorder. Its closure logs a trace at `reg.tool.agent`, then asynchronously forwards the outcome and tool-name variety state into the shared Regulation ledger (`crates/zed/src/main.rs:1034-1062`). This makes agent-path and governed-runtime calls converge on the same per-server reliability domain without relying on a child-process trace.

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
2. Add a `SpanKind` only when a typed constructor is shared and useful; map it in `namespace_and_path` (`kask/crates/hkask-types/src/event.rs:436-448`).
3. Add a validation test proving the constructed namespace is canonical.
4. Choose the real path: tracing for diagnostics, `RegulationRecord` persistence for durable cybernetic evidence, or both.
5. If the observation feeds reliability or variety, wire it to `record_outcome` or `increment_variety`; a trace line alone does not close the loop.
6. Mirror canonical-registry changes in `kask/scripts/check-reg-canonical.sh`.

## Footnotes

[^otel-spans]: OpenTelemetry. (2024). *OpenTelemetry Specification*. Cloud Native Computing Foundation. https://opentelemetry.io/docs/specs/otel/

[^beer-cybernetics]: Beer, S. (1979). *The Heart of Enterprise*. John Wiley & Sons.
