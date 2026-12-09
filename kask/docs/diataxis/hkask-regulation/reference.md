---
title: "hkask-regulation — Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-07
version: "2.5.1"
status: "Active"
domain: "Regulation"
mds_categories: [domain, trust]
---

# hkask-regulation — Reference

`hkask-regulation` provides the central homeostatic loop, process-global ledger,
per-agent call caps, algedonic escalation, metacognition, sensors, policy, and the
typed inference-resilience observation seam. Its design is constrained by Ashby's
Law of Requisite Variety.[^ashby]

## Module inventory

The crate root declares the current inventory at
`kask/crates/hkask-regulation/src/hkask_regulation.rs:9-22`.

| Module | Responsibility | Evidence |
|---|---|---|
| `algedonic` | runtime alerts and escalation sink traits | `kask/crates/hkask-regulation/src/algedonic.rs:22-119` |
| `cybernetics_loop` | sense→compare→compute→act orchestration | `kask/crates/hkask-regulation/src/cybernetics_loop.rs:120-320,520-750` |
| `alert_ledger` | per-condition pending-alert ledger (emission once per transition, bounded board retry, archive retention) | `kask/crates/hkask-regulation/src/cybernetics_loop/alert_ledger.rs:1-398` |
| `dampener` | directive deduplication and dampening | `kask/crates/hkask-regulation/src/dampener.rs:100-110,181-225` |
| `energy` | per-agent governed-call caps | `kask/crates/hkask-regulation/src/energy.rs:26-134` |
| `inference_resilience` | typed snapshots, receipts, and observation source | `kask/crates/hkask-regulation/src/inference_resilience.rs:8-80` |
| `metacognition` | health observation of the regulator itself and S4 label-validity divergence sensing | `kask/crates/hkask-regulation/src/metacognition.rs:78-171,339-510` |
| `regulation_policy` | metric-to-disposition rules | `kask/crates/hkask-regulation/src/regulation_policy.rs:18-63,117-350` |
| `set_points` | defaults, configuration, loading, and validation | `kask/crates/hkask-regulation/src/set_points.rs:10-119,124-394` |
| `loops` | shared loop, signal, deviation, and action types | `kask/crates/hkask-regulation/src/loops.rs:9-18` |
| `sensor_provider` | sensor trait, registry, and built-in sensors | `kask/crates/hkask-regulation/src/sensor_provider.rs:27-71` |
| `runtime` | ledger, variety/outcome trackers, and event sink | `kask/crates/hkask-regulation/src/runtime.rs:51-153,509-617` |

## Public surface

The crate root re-exports its supported cross-crate surface at
`kask/crates/hkask-regulation/src/hkask_regulation.rs:23-50`.

| Cluster | Public items |
|---|---|
| Alerts | `AlertDeliveryOutcome`, `AlertEscalationSink`, `AlertPersistError`, `RuntimeAlert` |
| Loop | `CyberneticsLoop` |
| Loop views | `LivenessTrust`, `LoopModel`, `LoopView`, `OutcomeTrust`, `Reading`, `SenseReading`, `StageActions`, `TriggerOrigin` |
| Call caps | `CallMeterOutcome`, `DEFAULT_RUNAWAY_CALL_CEILING` |
| Inference resilience | `InferenceCircuitState`, `InferenceInterventionKind`, `InferenceInterventionReceipt`, `InferenceObservation`, `InferenceObservationError`, `InferenceObservationGap`, `InferencePermanentFailureKind`, `InferencePermanentFailureReceipt`, `InferenceResilienceSource`, `InferenceSnapshot` |
| Metacognition | `AlertEvent`, `AlertSink`, `HealthSnapshot`, `MetacognitionLoop` |
| Runtime | `NoopEventSink`, `OBSERVATION_WINDOW_SECS`, `OperatorFeedbackObservation`, `RegulationLedger` |
| Sensor seams | `ContextServerHealthSource`, `MemoryHealthSource`, `OcrHealthError`, `OcrHealthSource` |
| Set-points and alert identity | `SetPoints`, `load_set_points`, `DEFAULT_VARIETY_MAX_DEFICIT`, `alert_condition` |
| Signals | `Signal`, `CurationInput` (re-exports at `kask/crates/hkask-regulation/src/hkask_regulation.rs:40-41`) |

## Responsibility map

```mermaid
classDiagram
    class CyberneticsLoop {
        +tick()
        +record_outcome()
        +charge_call_metered()
    }
    class RegulationLedger {
        +record_cycle()
        +health()
        +regulation_health()
    }
    class SensorBus {
        +register(metric, sensor)
        +sense_all() SensorReport
    }
    class CallCapManager {
        +charge_metered()
        +take_exhausted()
    }
    class InferenceResilienceSource {
        <<trait>>
        +observe_since(cursor) InferenceObservation
    }
    class MetacognitionLoop {
        +run()
        +tick()
    }
    class AlertEscalationSink {
        <<trait>>
        +persist_alert()
        +has_pending_alert()
    }
    CyberneticsLoop --> RegulationLedger
    CyberneticsLoop --> SensorBus
    CyberneticsLoop --> CallCapManager
    CyberneticsLoop --> InferenceResilienceSource
    CyberneticsLoop --> AlertEscalationSink
    MetacognitionLoop --> RegulationLedger
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REG-003
verified_date: 2026-12-07
verified_against: kask/crates/hkask-regulation/src/cybernetics_loop.rs:120-320,524-749; kask/crates/hkask-regulation/src/runtime.rs:509-617; kask/crates/hkask-regulation/src/sensor_provider.rs:45-80; kask/crates/hkask-regulation/src/energy.rs:131-230; kask/crates/hkask-regulation/src/inference_resilience.rs:68-80; kask/crates/hkask-regulation/src/metacognition.rs:171-510; kask/crates/hkask-regulation/src/algedonic.rs:97-119
status: VERIFIED
-->

## Central dispositions

`ActionType` is exactly:

```mermaid
classDiagram
    class ActionType {
        <<enumeration>>
        Escalate
        Notify
    }
    class RegulatoryAction {
        +target: LoopId
        +action_type: ActionType
        +parameters: RegulatoryActionParams
        +metric_name: Option~String~
    }
    class RegulationData {
        <<enumeration>>
        VarietyDeficitExceeded
        ToolReliabilityDegraded
        ContextServerFleetHealth
        OcrSilentFailuresExceeded
        NoData
    }
    RegulatoryAction --> ActionType
    RegulatoryAction --> RegulationData
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REG-004
verified_date: 2026-12-04
verified_against: kask/crates/hkask-regulation/src/loops/actions.rs:12-43,77-148
status: VERIFIED
-->

| Disposition | Implemented behavior | Evidence |
|---|---|---|
| `Notify` | Logs an informational observation and returns without incident routing | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:628-635` |
| `Escalate` | Requires target `LoopId::Curation`; otherwise rejects the disposition | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:636-643` |
| `Escalate` to Curation | Live channel emits once per condition transition; recurrences carry `occurrence_count`, retry the board at a bounded cadence while unconfirmed, and retain to the archive once per condition. A `Confirmed(None)` repeat comment suppresses live/archive replay; any board confirmation clears pending; `CRITICAL: Algedonic alert LOST` stays per-occurrence | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:614-824` |

No other central disposition or generic automatic-control extension point is
implemented.

## Inference-resilience contract

The bridge owns enforcement; Regulation consumes observations.

| Surface | Contract | Evidence |
|---|---|---|
| Circuit states | `Closed`, `Open`, `HalfOpen` | `kask/crates/hkask-regulation/src/inference_resilience.rs:10-16` |
| Intervention receipts | opened, half-opened, closed, reopened with shared monotonic IDs | `kask/crates/hkask-regulation/src/inference_resilience.rs:18-32` |
| Permanent failures | authorization, configuration, model, provider | `kask/crates/hkask-regulation/src/inference_resilience.rs:34-48` |
| Snapshot | observation time, in-flight count, maximum concurrency, timeout count, circuit state | `kask/crates/hkask-regulation/src/inference_resilience.rs` |
| Observation | snapshot, both receipt streams, optional lost-id `gap`, and `next_cursor` | `kask/crates/hkask-regulation/src/inference_resilience.rs` |
| Pending-event bound | 256 events in one queue; overflow records the inclusive lost-id interval | `kask/crates/kask_bridge/src/inference_resilience.rs` |
| Source | `observe_since(cursor)` returns coherent later receipts and any unacknowledged overflow | `kask/crates/hkask-regulation/src/inference_resilience.rs` |
| Reconciliation | merge, sort, escalate marked overflow before advancing, reject unmarked sequence gaps, acknowledge only handled events | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs` |

Initial open and half-open receipts persist as circuit transitions. A close persists
`reg.inference.observed_recovery` with unverified causal attribution. A reopen,
permanent failure, or observation gap escalates to Curation
(`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs`).

## Call-cap contract

`CallCapManager` provides a per-agent hard ceiling. `charge_metered` registers an
unknown agent at `DEFAULT_RUNAWAY_CALL_CEILING`, charges one unit, and returns a
`CallMeterOutcome` (`kask/crates/hkask-regulation/src/energy.rs:26-41,131-194`).
Each cap owns its refill window. Curation overrides survive cap-window refills until
cleared (`kask/crates/hkask-regulation/src/energy.rs`). The central loop drains each
recorded exhaustion event once (`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs`);
the observation does not depend on the tick having run before the refill.

## Procedures

### Add a Regulation sensor

Use this procedure to add one observable metric to the Cybernetics Loop. A sensor
produces a current `Signal`; policy compares that signal with a set-point and
chooses one truthful central disposition: `Notify` or `Escalate`. The sensor
interface separates domain observation from the fitting loop, following the
extractor separation associated here with Fermi's measurement practice.[^fermi]

#### Current extension points

| Extension point | Current location |
|---|---|
| `Sensor` trait | `kask/crates/hkask-regulation/src/sensor_provider.rs:27-35` |
| `SensorBus` registry | `kask/crates/hkask-regulation/src/sensor_provider.rs:45-80` |
| `SignalMetric` | `kask/crates/hkask-regulation/src/loops/signals.rs:14-112` |
| `Signal` and `Deviation` | `kask/crates/hkask-regulation/src/loops/signals.rs:159-282` |
| `RegulationPolicy` | `kask/crates/hkask-regulation/src/regulation_policy.rs:115-350@RegulationPolicy::default` |
| `SetPoints` | `kask/crates/hkask-regulation/src/set_points.rs:135-401@SetPoints` |
| Sensor wiring | `kask/crates/hkask-regulation/src/cybernetics_loop.rs:206-259@CyberneticsLoop::with_set_points` |
| Central dispositions | `kask/crates/hkask-regulation/src/loops/actions.rs:143-160` |

`Sensor::observe` returns a typed `SensorOutcome`: `Signal` is a real
measurement (including a healthy zero), `NoData` is a legitimate idle state,
and `Unavailable` means a configured source could not be read. `SensorBus` folds
these into one `SenseReading`: any unavailable source gives `Fault`, otherwise
any no-data source gives `Idle`, otherwise a fully measured set gives `Empty`.
`Fault` makes `LoopView` read `Broken`; `Idle` and `Unknown` read `Unobserved`.
A measured zero is therefore never the default for a missing or broken source.

The procedure:

```mermaid
flowchart TD
    A[Add SignalMetric variant and string mapping] --> B[Add RegulationReason and policy rule]
    B --> C[Add set-point configuration and validation]
    C --> D[Implement Sensor observe]
    D --> E[Register sensor by metric]
    E --> F[Choose Notify or Escalate]
    F --> G[Add behavior tests]
    G --> H[Run crate tests and project clippy]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REG-002
verified_date: 2026-12-05
verified_against: kask/crates/hkask-regulation/src/sensor_provider.rs:27-80; kask/crates/hkask-regulation/src/cybernetics_loop.rs:196-250; kask/crates/hkask-regulation/src/loops/signals.rs:14-112,189-288; kask/crates/hkask-regulation/src/regulation_policy.rs:117-350; kask/crates/hkask-regulation/src/loops/actions.rs:143-160; kask/crates/hkask-regulation/src/set_points.rs:130-401
status: VERIFIED
-->

#### 1. Add the metric identity

Add a variant to `SignalMetric` and its stable snake-case mapping in `as_str()`
(`kask/crates/hkask-regulation/src/loops/signals.rs:14-112`). If the metric can
arrive by name, update `from_str_name()` in the same file. The stable identity is
used by observations and policy matching (report-only metrics such as `NativeFirstRate` carry a `SetPoints` display threshold without a central `RegulationPolicy` rule, per operator commit `d5b02f4691`).

#### 2. Add the reason and policy rule

Add a `RegulationReason` variant and its wire string
(`kask/crates/hkask-regulation/src/regulation_policy.rs:18-63@RegulationReason`). Add one
`RegulationRule` to `RegulationPolicy::default()` with the metric, deviation
direction, target, reason, and an `ActionType`
(`kask/crates/hkask-regulation/src/regulation_policy.rs:115-350@RegulationPolicy::default`).

Choose only:

- `Notify` for an informational observation that requires no intervention.
- `Escalate` for an evidence-bearing condition requiring Curation or human review.

Do not add an action label without an implemented handler. Automatic control
belongs in a target-local controller with a typed observation or receipt seam back
to Regulation. The implemented central action enum is exactly
`Escalate | Notify` (`kask/crates/hkask-regulation/src/loops/actions.rs:143-148`).

#### 3. Add the set-point

Add the field to `SetPoints` and `SetPointsConfig`, declare its default once as a
`DEFAULT_*` constant, map it in `from_config`, and add range or ordering checks in
`validate()` when applicable
(`kask/crates/hkask-regulation/src/set_points.rs:10-119,124-394`).

#### 4. Implement `Sensor::observe`

Implement `Sensor` in `kask/crates/hkask-regulation/src/sensor_provider.rs`.
Return healthy and degraded current observations; return `None` only when no
current observation is available. Healthy readings are required so durable
conditions can later be reconciled as recovered. `Signal::new` stamps the
observation time (`kask/crates/hkask-regulation/src/loops/signals.rs:235-246`).

For a source exposing several independent conditions, use one sensor identity per
metric so one deficit cannot hide another metric's recovery.

#### 5. Wire the sensor

For a startup-stable source, register the sensor in `CyberneticsLoop::build`
(`kask/crates/hkask-regulation/src/cybernetics_loop.rs:200-250`). Register every
sensor by `SignalMetric` through `SensorBus::register`; re-registering the same
metric replaces the prior source, so late wiring cannot duplicate a sensor
(`kask/crates/hkask-regulation/src/sensor_provider.rs`).

#### 6. Pin the behavior

Add tests that prove:

1. healthy and deviating values produce the expected signal/deviation behavior;
2. the policy emits exactly one intended `Notify` or `Escalate` disposition; and
3. the disposition reaches its implemented observation or review path.

Run from the repository root:

```sh
cargo test -p hkask-regulation
./script/clippy
```

#### Wiring checklist

- [ ] Metric variant and stable string mappings
- [ ] Reason variant and policy rule
- [ ] Set-point default, config mapping, and validation
- [ ] Healthy and degraded `observe()` results
- [ ] Static registration or metric-keyed replacement
- [ ] `Notify` or Curation-targeted `Escalate`
- [ ] Behavior tests and validation commands

## See also

- [Why Regulation separates observation, advice, and local control](./explanation.md)

---

[^ashby]: Ashby, W. R. (1956). *An Introduction to Cybernetics.* Chapman & Hall. <https://archive.org/details/introductiontocy00ashb>.
[^fermi]: Fermi, E. (1946). *Lectures on neutrons.* In J. Orear, A. H. Rosenfeld, & R. A. Schluter (Eds.), *Nuclear Physics* (1950 ed.). University of Chicago Press.
[^conant-ashby]: Conant, R. C., & Ashby, W. R. (1970). *Every good regulator of a control system must be a model of that system.* International Journal of Systems Science, 1(2), 89–97. <https://www.tandfonline.com/doi/abs/10.1080/00207727008902020>.
