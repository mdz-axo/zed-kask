---
title: "hkask-regulation — Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-28
version: "2.7.0"
status: "Active"
domain: "Regulation"
mds_categories: [domain, trust]
---

# hkask-regulation — Reference

`hkask-regulation` provides the central homeostatic loop, process-global ledger,
per-agent call caps, algedonic escalation, metacognition, sensors, policy, and the
typed inference-resilience observation seam. Its design is constrained by Ashby's
Law of Requisite Variety.[^ashby]

| Section | Jump to |
| --- | --- |
| Modules & exports | [Module inventory](#module-inventory), [Public surface](#public-surface) |
| Component & disposition maps | [Responsibility map](#responsibility-map), [Central dispositions](#central-dispositions) |
| Contracts & traceability | [Inference-resilience contract](#inference-resilience-contract), [Reference-model traceability](#reference-model-traceability), [Call-cap contract](#call-cap-contract) |
| Sensor extension procedure | [Procedures](#procedures) |

## Module inventory

The crate root declares the current inventory at
`kask/crates/hkask-regulation/src/hkask_regulation.rs:12-27`.

| Module | Responsibility | Evidence |
|---|---|---|
| `algedonic` | runtime alerts, escalation sink traits, and outcome reconciliation | `kask/crates/hkask-regulation/src/algedonic.rs:22-186` |
| `calibration` | baseline climatology, Brier/reliability reports, and shadow forecast records | `kask/crates/hkask-regulation/src/calibration.rs` |
| `cybernetics_loop` | sense→compare→compute→act orchestration | `kask/crates/hkask-regulation/src/cybernetics_loop.rs:220-320,590-810` |
| `alert_ledger` | per-condition pending-alert ledger (emission once per transition, bounded board retry, archive retention) | `kask/crates/hkask-regulation/src/cybernetics_loop/alert_ledger.rs:23-125` |
| `dampener` | directive deduplication and dampening | `kask/crates/hkask-regulation/src/dampener.rs:100-110,181-225` |
| `energy` | per-agent governed-call caps | `kask/crates/hkask-regulation/src/energy.rs:26-134,212-293` |
| `forecast` | EWMA inference-health forecasting and timeout/saturation event extraction | `kask/crates/hkask-regulation/src/forecast.rs` |
| `inference_circuit` | pure-Rust inference circuit-breaker state machine consumed by `kask_bridge` | `kask/crates/hkask-regulation/src/inference_circuit.rs` |
| `inference_resilience` | typed snapshots, receipts, and observation source | `kask/crates/hkask-regulation/src/inference_resilience.rs:8-93` |
| `metacognition` | health observation of the regulator itself and S4 label-validity divergence sensing | `kask/crates/hkask-regulation/src/metacognition.rs:242-480` |
| `regulation_policy` | metric-to-disposition rules | `kask/crates/hkask-regulation/src/regulation_policy.rs:18-63,117-350` |
| `set_points` | defaults, configuration, loading, and validation | `kask/crates/hkask-regulation/src/set_points.rs:10-119,124-394` |
| `loops` | shared loop, signal, deviation, and action types | `kask/crates/hkask-regulation/src/loops.rs:9-18` |
| `sensor_provider` | sensor trait, registry, and built-in sensors | `kask/crates/hkask-regulation/src/sensor_provider.rs:22-110` |
| `runtime` | ledger, variety/outcome trackers, and event sink | `kask/crates/hkask-regulation/src/runtime.rs:840-960` |

## Public surface

The crate root re-exports its supported cross-crate surface at
`kask/crates/hkask-regulation/src/hkask_regulation.rs:28-69`.

| Cluster | Public items |
|---|---|
| Alerts | `AlertDeliveryOutcome`, `AlertEscalationSink`, `AlertPersistError`, `ObservedOutcome`, `OpenConditionCard`, `OutcomeEvidence`, `OutcomeObservation`, `OutcomeProbe`, `Reconciliation`, `RuntimeAlert` |
| Calibration and forecast | `BaselineClimatology`, `BaselineSnapshotError`, `BaselineSnapshotSink`, `BaselineWindowSummary`, `CalibrationCriterion`, `CalibrationReport`, `EventClimatology`, `ForecastKind`, `ReliabilityBin`, `ShadowForecast`, `ShadowOutcome`, `ShadowRecordError`, `ShadowRecorder`, `baseline_climatology`, `brier_score`, `calibration_report`, `reliability_bins`, `DEFAULT_HORIZON_SECS`, `EwmaForecaster`, `ForecastBasis`, `InferenceHealthForecast`, `InferenceSnapshotSource`, `saturation_event`, `timeout_event` |
| Loop | `CyberneticsLoop` |
| Loop views | `LivenessTrust`, `LoopModel`, `LoopView`, `NoDataReason`, `OutcomeTrust`, `Reading`, `SenseReading`, `SensorCoverage`, `SignalMetric`, `StageActions`, `TriggerOrigin`, `UnobservedMetric` |
| Call caps | `CallMeterOutcome`, `DEFAULT_RUNAWAY_CALL_CEILING` |
| Inference resilience | `InferenceCircuitState`, `InferenceInterventionKind`, `InferenceInterventionReceipt`, `InferenceObservation`, `InferenceObservationError`, `InferenceObservationGap`, `InferencePermanentFailureKind`, `InferencePermanentFailureReceipt`, `InferenceResilienceSource`, `InferenceSnapshot` |
| Metacognition | `AlertEvent`, `AlertSink`, `HealthSnapshot`, `MetacognitionLoop` |
| Runtime | `FeedbackProvenance`, `NeurosymbolicOracle`, `NeurosymbolicReceipt`, `NeurosymbolicSummary`, `NoopEventSink`, `OBSERVATION_WINDOW_SECS`, `OperatorFeedbackObservation`, `RegulationLedger`, `RoutingRegion`, `SkillPhase` |
| Sensor seams | `ContextServerHealthSource`, `ExperimentationHealthError`, `ExperimentationHealthSource` (including `blocked_running_experiments` queue depth for Option B declared `block_reason`s), `MemoryHealthSource`, `OcrHealthError`, `OcrHealthSource` |
| Set-points and alert identity | `SetPoints`, `load_set_points`, `DEFAULT_VARIETY_MAX_DEFICIT`, `alert_condition` |
| Signals | `Signal` (re-export at `kask/crates/hkask-regulation/src/hkask_regulation.rs:53`) |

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
        +register(metric, provider)
        +sense_all(source) SensorReport
    }
    class SensorReport {
        +signals: Vec~Signal~
        +coverage: SensorCoverage
    }
    class CallCapManager {
        +charge_metered(agent) CallMeterOutcome
        +take_exhausted() Vec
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
        +reconcile(observations, pending) Reconciliation
        +try_persist_alert(output, confidence, error_context) AlertDeliveryOutcome
    }
    CyberneticsLoop --> RegulationLedger
    CyberneticsLoop --> SensorBus
    SensorBus --> SensorReport
    CyberneticsLoop --> CallCapManager
    CyberneticsLoop --> InferenceResilienceSource
    CyberneticsLoop --> AlertEscalationSink
    MetacognitionLoop --> RegulationLedger
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REG-003
verified_date: 2026-12-28
verified_against: kask/crates/hkask-regulation/src/cybernetics_loop.rs:590,646,792; kask/crates/hkask-regulation/src/runtime.rs:840-960; kask/crates/hkask-regulation/src/sensor_provider.rs:33-110,620-632; kask/crates/hkask-regulation/src/energy.rs:212-293; kask/crates/hkask-regulation/src/inference_resilience.rs:82-93; kask/crates/hkask-regulation/src/metacognition.rs:242-480; kask/crates/hkask-regulation/src/algedonic.rs:155-186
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
        +metric: Option~SignalMetric~
        +severity: EscalationSeverity
    }
    class RegulationData {
        <<enumeration>>
        VarietyDeficitExceeded
        ToolReliabilityDegraded
        ContextServerFleetHealth
        OcrSilentFailuresExceeded
        ExperimentationStuckExperimentsExceeded
        NativeFirstRateExceeded (decode-only)
        NoData
    }
    RegulatoryAction --> ActionType
    RegulatoryAction --> RegulationData
```

`RegulatoryAction::with_metric` carries the typed sensor metric that produced
the action. Event-only escalations use `RegulatoryAction::new` and carry
`metric: None`; recovery never parses a metric identity out of the
human-readable reason string. Fidelity compares the typed metric directly.
Under the no-backward-compatibility ruling, the serialized field is `metric`;
the retired string field `metric_name` has no compatibility alias or decode
path. Persisted action payloads from the retired shape are therefore forward-
incompatible by design, not silently reinterpreted.

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REG-004
verified_date: 2026-12-26
verified_against: kask/crates/hkask-regulation/src/loops/actions.rs:14-186
status: VERIFIED
-->

| Disposition | Implemented behavior | Evidence |
|---|---|---|
| `Notify` | Logs an informational observation and returns without incident routing | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:769-782@CyberneticsLoop::route_action_as_alert_inner` |
| `Escalate` | Requires target `LoopId::Curation`; otherwise rejects the disposition | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:783-790@CyberneticsLoop::route_action_as_alert_inner` |
| `Escalate` to Curation | Live channel emits once per condition transition; recurrences carry `occurrence_count`, retry the board at a bounded cadence while unconfirmed, and retain to the archive once per condition. A `Confirmed(None)` repeat comment suppresses live/archive replay; any board confirmation clears pending; `CRITICAL: Algedonic alert LOST` stays per-occurrence | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:773-959@CyberneticsLoop::route_action_as_alert_inner` |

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
| Pending-event bound | 256 events in one queue; overflow records the inclusive lost-id interval | `kask/crates/hkask-regulation/src/inference_circuit.rs` |
| Source | `observe_since(cursor)` returns coherent later receipts and any unacknowledged overflow | `kask/crates/hkask-regulation/src/inference_resilience.rs` |
| Reconciliation | merge, sort, escalate marked overflow before advancing, reject unmarked sequence gaps, acknowledge only handled events | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs` |

Initial open and half-open receipts persist as circuit transitions. A close persists
`reg.inference.observed_recovery` with unverified causal attribution. A reopen,
permanent failure, or observation gap escalates to Curation
(`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs`).

## Reference-model traceability

These rows map a published authority to the local invariant it informs and the
check that can falsify that invariant. They are **model-anchored local
checks, not formal conformance proofs**: the final column names what the
check does not establish.

| Authority | Local invariant | Executable evidence | Not established |
|---|---|---|---|
| Wiener (1948); Ashby (1956) — cybernetic feedback loop | A sensor metric has one typed identity; comparison yields a deviation; an action tied to that metric is re-sensed on a later observation before recovery can be claimed | `loops/signals/tests.rs::from_signal_returns_none_at_set_point_equality`; `loops/core/tests.rs::loop_view_composes_four_modules_into_reading`; `loops/core/tests.rs::loop_view_stale_does_not_mask_live_defects`; `cybernetics_loop/cycle/tests.rs::memory_observations_report_all_metrics_and_recovery` | Stability, gain, damping, or causal action efficacy |
| Ashby (1956), Ch. 11 — requisite variety; Beer (1972) — algedonic channel | Each sensed deviation receives a typed disposition; computed-but-undelivered dispositions are failures; unresolved conditions reach a durable review surface and cannot self-verify Done | `sensor_provider/tests.rs::variety_sensor_emits_live_deficit_for_active_rut`; `cybernetics_loop/cycle/tests.rs::delivery_tally_separates_retained_from_lost`; `kask_bridge/src/gemba_walk_board.rs::repeated_skill_condition_reuses_card_and_redegrades_once` | That the response repertoire covers every real disturbance |
| Conant & Ashby (1970) — the regulator embodies a model of the system | `RegulationHealth` carries the latest demand, disposition, delivery, and liveness state; `LoopView` refuses to turn missing or stale state into health | `metacognition/tests.rs::loop_view_reads_the_live_cycle_demand`; `metacognition/tests.rs::loop_view_treats_delivery_failure_as_broken` | That the internal model is adequate for every operational disturbance |
| Nygard, *Release It!* — circuit breaker | Closed/open/half-open transitions and observation gaps are explicit; only handled events advance the observation cursor | `cybernetics_loop/cycle/tests.rs::open_circuit_snapshot_holds_recovery_signal_without_new_receipts`; `cybernetics_loop/cycle/tests.rs::failed_inference_escalation_does_not_advance_cursor` | Provider reliability, deployed failover, or recovery under production load |
| Shewhart/Deming/LEI PDCA; Rother (2010) — independent Check | Worker judgment, independent assessment, and authenticated human closure are separate records; the executor's own verdict is not the Check | `kask/mcp-servers/hkask-mcp-kata-kanban/tests/goal_lifecycle.rs::declaration_and_worker_progress_preserve_exact_criterion_obligations`; `kask/mcp-servers/hkask-mcp-kata-kanban/tests/goal_lifecycle.rs::failed_assessment_retries_and_only_fetched_ids_can_support` | That a reviewed change improved outcomes; efficacy needs its own evidence |

The test paths above are relative to `kask/crates/hkask-regulation/src/`
unless they name another crate. Ontology anchors are resolved terms, not
implementation evidence. `feedback polarity`, `memory consolidation`, and
the agent-turn loop are used only at their actual resolved or unmatched status
and are not claimed as published-model conformance.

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
| `Sensor` trait | `kask/crates/hkask-regulation/src/sensor_provider.rs:44-56` |
| `SensorBus` registry | `kask/crates/hkask-regulation/src/sensor_provider.rs:65-110` |
| `SignalMetric` declaration table | `kask/crates/hkask-regulation/src/loops/signals.rs:11-127@signal_metric` |
| `Signal` and `Deviation` | `kask/crates/hkask-regulation/src/loops/signals.rs:212-270@Signal` |
| `RegulationPolicy` | `kask/crates/hkask-regulation/src/regulation_policy.rs:145-380@RegulationPolicy::default` |
| `SetPoints` | `kask/crates/hkask-regulation/src/set_points.rs:135-401@SetPoints` |
| Sensor wiring | `kask/crates/hkask-regulation/src/cybernetics_loop.rs:222-234@CyberneticsLoop::with_set_points` |
| Central dispositions | `kask/crates/hkask-regulation/src/loops/actions.rs:122-186@RegulatoryAction` |

`Sensor::observe` returns a typed `SensorOutcome`: `Signal` is a real
measurement (including a healthy zero), `NoData` is a legitimate quiet state,
and `Unavailable` means a configured source could not be read. `SensorBus`
retains those outcomes per `SignalMetric` in `SensorCoverage` and derives one
`SenseReading`: any unavailable source gives `Fault`; otherwise no measured
sources gives `Idle`; mixed measured/no-data coverage gives `Partial`; a fully
measured set gives `Empty`. `Fault` makes `LoopView` read `Broken`, and an
already-recorded `Stalled` demand outranks `Idle`/`Partial` so a quiet sibling
cannot hide a live defect. `curator_status` renders the per-metric coverage
alongside `Loop Reading`; homeostatic demand on partial coverage reads
"partly observed", not full health. A measured zero is therefore never the
default for a missing or broken source.

The procedure:

```mermaid
flowchart TD
    A[Add SignalMetric declaration-table entry] --> B[Add RegulationReason and policy rule]
    B --> C[Add set-point configuration and validation]
    C --> D[Implement Sensor observe]
    D --> E[Register sensor by metric]
    E --> F[Choose Notify or Escalate]
    F --> G[Add behavior tests]
    G --> H[Run crate tests and project clippy]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REG-002
verified_date: 2026-12-28
verified_against: kask/crates/hkask-regulation/src/sensor_provider.rs:22-110; kask/crates/hkask-regulation/src/cybernetics_loop.rs:220-250; kask/crates/hkask-regulation/src/loops/signals.rs:11-270; kask/crates/hkask-regulation/src/regulation_policy.rs:18-63,145-380; kask/crates/hkask-regulation/src/loops/actions.rs:122-186; kask/crates/hkask-regulation/src/set_points.rs:124-401
status: VERIFIED
-->

#### 1. Add the metric identity

Add one `Variant => "snake_case_name"` entry to the `signal_metric!` declaration
table (`kask/crates/hkask-regulation/src/loops/signals.rs:11-39@signal_metric`).
The same entry generates the enum variant, its serde name, `as_str()`, and the
test-only `SignalMetric::ALL` iteration order — do not add a second name or
parser list. Name-based metric parsing is not a production extension point:
actions carry `Option<SignalMetric>` directly. The stable identity is used by
observations and policy matching (report-only metrics such as `NativeFirstRate`
carry a `SetPoints` display threshold without a central `RegulationPolicy` rule,
per operator commit `d5b02f4691`).

#### 2. Add the reason and policy rule

Add a `RegulationReason` variant and its wire string
(`kask/crates/hkask-regulation/src/regulation_policy.rs:18-63@RegulationReason`). Add one
`RegulationRule` to `RegulationPolicy::default()` with the metric, deviation
direction, target, reason, and an `ActionType`
(`kask/crates/hkask-regulation/src/regulation_policy.rs:145-380@RegulationPolicy::default`).

Choose only:

- `Notify` for an informational observation that requires no intervention.
- `Escalate` for an evidence-bearing condition requiring Curation or human review.

Do not add an action label without an implemented handler. Automatic control
belongs in a target-local controller with a typed observation or receipt seam back
to Regulation. The implemented central action enum is exactly
`Escalate | Notify` (`kask/crates/hkask-regulation/src/loops/actions.rs:181-186@ActionType`).

#### 3. Add the set-point

Add the field to `SetPoints` and `SetPointsConfig`, declare its default once as a
`DEFAULT_*` constant, map it in `from_config`, and add range or ordering checks in
`validate()` when applicable
(`kask/crates/hkask-regulation/src/set_points.rs:10-119,124-394`).

#### 4. Implement `Sensor::observe`

Implement `Sensor` in `kask/crates/hkask-regulation/src/sensor_provider.rs:44-56`.
Return `SensorOutcome::Signal(signal)` for both healthy and degraded current
observations, `SensorOutcome::NoData(reason)` when the source is legitimately
idle, and `SensorOutcome::Unavailable` when a configured source cannot be read.
Healthy readings are required so durable conditions can later be reconciled as
recovered. `Signal::new` stamps the observation time
(`kask/crates/hkask-regulation/src/loops/signals.rs:235-246`).

For a source exposing several independent conditions, use one sensor identity per
metric so one deficit cannot hide another metric's recovery.

#### 5. Wire the sensor

For a startup-stable source, register the sensor in `CyberneticsLoop::build`
(`kask/crates/hkask-regulation/src/cybernetics_loop.rs:230-260`). Register every
sensor by `SignalMetric` through `SensorBus::register`; re-registering the same
metric replaces the prior source, so late wiring cannot duplicate a sensor
(`kask/crates/hkask-regulation/src/sensor_provider.rs:78-82`).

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
