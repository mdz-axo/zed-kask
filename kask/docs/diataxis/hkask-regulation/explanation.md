---
title: "hkask-regulation — Explanation"
audience: [developers, architects, agents]
last_updated: 2026-12-09
version: "2.3.0"
status: "Active"
domain: "Regulation"
mds_categories: [trust, curation]
---

# hkask-regulation — Explanation

`hkask-regulation` is hKask's process-global cybernetic nervous system. It senses
runtime conditions, compares observations with set-points, selects a disposition,
routes evidence, and records outcomes. The `RegulationLedger` retains the model
that the regulator uses to evaluate system health, which follows the Conant–Ashby
requirement that an effective regulator embody a model of the system it
regulates.[^conant-ashby] The ledger and its current health surfaces are defined at
`kask/crates/hkask-regulation/src/runtime.rs:509-617`.

## Why the central loop advises rather than impersonates an actuator

The central action vocabulary is deliberately smaller than the system's complete
response vocabulary. `ActionType` contains only `Escalate` and `Notify` at
`kask/crates/hkask-regulation/src/loops/actions.rs:167-172`. `Notify` records an
informational observation; `Escalate` is accepted only when its target is Curation
and then follows the evidence-bearing review path
(`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:702-717`).

Automatic control belongs beside the resource it can actually govern. The central
loop therefore does not claim generic throttle, circuit-break, calibration,
energy-adjustment, pruning, or substitution dispositions. Keeping detection,
advice, and enforcement distinct prevents an action label from being mistaken for
implemented control.

```mermaid
stateDiagram-v2
    [*] --> Sense
    Sense --> Compare: collect observations
    Compare --> Compute: find set-point deviations
    Compute --> Act: select Notify or Escalate
    Act --> Observe: Notify records information
    Act --> Review: Escalate targets Curation
    Review --> Queue: retain evidence for human review
    Queue --> Sense: later observations may show recovery
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REG-005
verified_date: 2026-12-09
verified_against: kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:387-516 (sense),519-552 (compute),554-677 (act),695-897 (route_action_as_alert); kask/crates/hkask-regulation/src/loops/actions.rs:121-172
status: VERIFIED
-->

The separation also preserves the distinction between observation and causation.
Inference recovery records explicitly carry `"causal_attribution": "unverified"`
at `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:278`; seeing a
condition improve does not prove that advice caused the improvement.

## Why inference resilience is local

Inference admission and circuit state live at the Zed-facing inference boundary,
where work can actually be admitted or rejected. The bridge controller owns the
closed/open/half-open state machine, concurrency admission, completion receipts,
and cancellation cleanup
(`kask/crates/kask_bridge/src/inference_resilience.rs:11-58,60-205,207-275`).
The bridge retains at most 256 unobserved events and reports any overflow as an
explicit lost-id interval. `hkask-regulation` exposes a Zed-free observation
contract—snapshot, ordered intervention receipts, permanent-failure receipts,
the optional lost-id interval, and a cursor—through `InferenceResilienceSource`
(`kask/crates/hkask-regulation/src/inference_resilience.rs:8-80`). This is the
circuit-breaker pattern placed at the boundary that can stop work.[^nygard]

```mermaid
flowchart TD
    R[Inference request] --> C{Local circuit admission}
    C -->|closed| A[Concurrency admission]
    C -->|open| X[CircuitOpen error]
    C -->|cooldown elapsed| P[One half-open probe]
    A --> I[Inference execution]
    P --> I
    I -->|success| S[Reset failures or close probe]
    I -->|transient failure| F[Count failure or reopen]
    I -->|permanent failure| E[Typed permanent-failure receipt]
    S --> O[Ordered observation receipt]
    F --> O
    E --> O
    O --> G[Central CyberneticsLoop]
    O -->|overflow| L[Lost-id interval]
    L --> G
    G -->|open or half-open| T[Persist transition]
    G -->|closed| V[Persist observed recovery]
    G -->|gap, reopened, or permanent failure| H[Escalate to Curation]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REG-007
verified_date: 2026-12-09
verified_against: kask/crates/kask_bridge/src/inference_resilience.rs; kask/crates/kask_bridge/src/inference_chat.rs; kask/crates/hkask-regulation/src/inference_resilience.rs; kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs (sense_inference_resilience)
status: VERIFIED
-->

The central consumer merges both receipt streams, sorts by the shared event ID,
and advances its cursor only after the event is retained or escalated. An
explicit overflow interval is escalated before the cursor advances past it; an
unmarked sequence hole still stops the cursor rather than skipping evidence
(`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs`). Initial open and
half-open transitions remain observations. A close records observed recovery. A
reopen, a typed permanent failure, or an observation gap escalates to Curation.
This folds inference resilience into Regulation without inventing an unhandled
central action.

## Why the loop's per-cycle recording is count-only

The impact pathway (submitted rollout checks → bounded admission queue →
evidence reads → verdict write-back) was removed 2026-10-31 by operator
ruling, completing the D33 swarm retirement: its only production submitter
was the swarm-era harness regression monitor over `mcp/swarm/events.db`,
wired via `kask_bridge/src/rollout_event_bridge.rs`, and the swarm server
that wrote that store was already gone. Removed with it:
`RolloutEventSource`/`RolloutEventError`/`RolloutMetricObservation`,
`submit_rollout_impact_check`, the admission queue and its `verify_impact` /
`prepare_impact_checks` / `escalate_exhausted_checks` phases, the
`StagnationDetector` plateau machinery, `classify_decision` /
`insufficient_block_sample` / `block_severity`, `ImpactReport` and the
`rollout_progress_score` telemetry field. `RegulationLedger::record_cycle`
still bumps `total_cycles` once per tick. `RegulationHealth` now carries
only the latest cycle's deviation/disposition/delivery demand; impact
efficacy is unverified by construction, and the dead
`regulation_acceptance_rate` status field is removed rather than reported
as an unavailable number.

## Why escalation is board-backed

Escalation is an algedonic channel: it carries a condition that operational
regulation cannot close to policy-level human review, matching Beer's distinction
between operational control and policy oversight.[^beer] The review board is the
primary durable review path: `route_action_as_alert` records the condition in the
pending-alert ledger and delivers to the board; any board confirmation clears the
pending retry, and a repeat comment on an open card (`Confirmed(None)`) suppresses
duplicate live/archive events so the card's review record stays canonical
(`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:628-824`). The live
Curation channel fires once per condition transition; recurrences carry
`RuntimeAlert::occurrence_count` and do not re-emit
(`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:744-768`). The
Regulation archive is the fallback, persisted once per condition with failed
persistence retried
(`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:773-808`). When the
board is unavailable, archive retention remains the process-local authority while
the bounded-cadence board retry continues; when no board, no archive, and no live
channel ever accepted a condition, the `CRITICAL: Algedonic alert LOST` signal is
emitted per occurrence — emission is deduped, loss never is
(`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:819-822`).

```mermaid
sequenceDiagram
    participant CL as CyberneticsLoop
    participant Ledger as PendingAlertLedger
    participant Board as Review board
    participant CI as Curation live channel
    participant RA as Regulation archive
    CL->>Ledger: begin cycle - occurrence, count, board_due
    CL->>Board: deliver when due (retry 5 cycles pending / repeat 5 confirmed)
    alt new condition card
        Board-->>CL: Confirmed(Some card id)
    else repeat on open card
        Board-->>CL: Confirmed(None) - suppress duplicate live/archive
    else unconfirmed
        Board-->>CL: Attempted or error - stay pending for cadence retry
    end
    CL->>CI: send live alert once per condition transition
    alt live unavailable or board not confirmed
        CL->>RA: persist fallback once per condition
    end
    CL->>CL: record DeliveryTally; log LOST per occurrence if no channel accepted
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REG-006
verified_date: 2026-12-09
verified_against: kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:693-900 (route_action_as_alert: board delivery 752-773, live channel 825-853, archive fallback 856-891, honest LOST 893-898); kask/crates/hkask-regulation/src/cybernetics_loop/alert_ledger.rs:22-33,97-105 (bounded retry/repeat cadence and board_due); kask/crates/hkask-regulation/src/algedonic.rs:63-121 (AlertDeliveryOutcome, AlertEscalationSink)
status: VERIFIED
-->

## Why call caps are separate from inference resilience

`CallCapManager` bounds governed tool invocations per agent, while inference
resilience bounds inference admission. Each cap owns its refill window, and an
exhaustion event remains pending until the central loop observes it once, even if
the cap refills first (`kask/crates/hkask-regulation/src/energy.rs`,
`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs`). Exhaustion produces a
targeted warning for that agent and never becomes a global inference throttle. This
separation keeps a local agent's depleted budget from reducing capacity for
unrelated agents.

## See also

- [hkask-regulation reference — API surface and sensor procedure](./reference.md)

---

[^conant-ashby]: Conant, R. C., & Ashby, W. R. (1970). *Every good regulator of a control system must be a model of that system.* International Journal of Systems Science, 1(2), 89–97. <https://www.tandfonline.com/doi/abs/10.1080/00207727008902020>.
[^beer]: Beer, S. (1979). *The Heart of Enterprise.* John Wiley & Sons.
[^nygard]: Nygard, M. T. (2018). *Release It!* (2nd ed.). Pragmatic Bookshelf.