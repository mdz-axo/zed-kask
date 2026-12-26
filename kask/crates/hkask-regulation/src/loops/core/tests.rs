use super::super::actions::{ActionType, RegulatoryActionParams};
use super::super::signals::{Signal, SignalMetric};
use super::*;

/// Pins F1 + F2 + F3: when no deviations or measurements exist
/// (the healthy steady-state), delivery coverage and fidelity are 1.0,
/// and no outcome is claimed.
#[test]
fn from_cycle_healthy_reports_trivially_correct_metrics() {
    let metrics = LoopMetrics::from_cycle(
        0,
        &[], // no deviations — healthy
        &[], // no actions
        &CycleOutcome::default(),
        0,
        TriggerOrigin::Scheduled,
    );
    assert_eq!(
        metrics.delivery_coverage, 1.0,
        "delivery coverage is 1.0 when healthy"
    );
    assert_eq!(
        metrics.outcome_coverage, None,
        "no outcome evidence is unknown, not 0.0 or 1.0"
    );
    assert_eq!(
        metrics.fidelity_score, 1.0,
        "fidelity=1.0 when healthy (trivially matched)"
    );
}

/// Delivery coverage counts handled deviations and remains bounded.
#[test]
fn from_cycle_delivery_coverage_is_dispositions_over_deviations() {
    let signal_a = Signal::new(LoopId::Cybernetics, SignalMetric::ToolReliability, 0.1, 0.2);
    let signal_b = Signal::new(
        LoopId::Cybernetics,
        SignalMetric::VarietyDeficit,
        200.0,
        100.0,
    );
    let deviations = [
        Deviation::from_signal(&signal_a).unwrap(),
        Deviation::from_signal(&signal_b).unwrap(),
    ];
    let action = RegulatoryAction::with_metric(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::reason("tool_reliability_degraded"),
        SignalMetric::ToolReliability,
    );
    let delivery = DeliveryTally {
        typed: 1,
        retained: 1,
        lost: 0,
    };
    let cycle = CycleOutcome {
        delivery,
        outcome: OutcomeTally::default(),
    };
    let metrics = LoopMetrics::from_cycle(
        0,
        &deviations,
        &[action],
        &cycle,
        0,
        TriggerOrigin::Scheduled,
    );
    assert_eq!(
        metrics.delivery_coverage, 0.5,
        "1 retained disposition / 2 deviations = 0.5"
    );
    assert_eq!(
        metrics.fidelity_score, 0.5,
        "1 matched / 2 deviations = 0.5"
    );
}

/// A computed-but-lost disposition is not coverage: the telemetry and the
/// LoopView must agree that delivery failed.
#[test]
fn from_cycle_lost_delivery_is_not_coverage() {
    let signal = Signal::new(LoopId::Cybernetics, SignalMetric::ToolReliability, 0.1, 0.2);
    let deviation = Deviation::from_signal(&signal).unwrap();
    let action = RegulatoryAction::with_metric(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::reason("tool_reliability_degraded"),
        SignalMetric::ToolReliability,
    );
    let delivery = DeliveryTally {
        typed: 1,
        retained: 0,
        lost: 1,
    };
    let cycle = CycleOutcome {
        delivery,
        outcome: OutcomeTally::default(),
    };
    let metrics = LoopMetrics::from_cycle(
        0,
        &[deviation],
        &[action],
        &cycle,
        0,
        TriggerOrigin::Scheduled,
    );
    assert_eq!(metrics.delivery_coverage, 0.0);
    assert_eq!(metrics.delivery_failures, 1);
    assert_eq!(metrics.outcome_coverage, None);
}

#[test]
fn trigger_origin_wire_names_are_consistent_for_every_variant() {
    let mut names = Vec::with_capacity(TriggerOrigin::ALL.len());
    for origin in TriggerOrigin::ALL {
        let name = origin.as_str();
        names.push(name);
        assert_eq!(
            serde_json::to_value(origin).expect("trigger origin serializes"),
            serde_json::Value::String(name.to_string()),
            "serde and as_str must agree for every TriggerOrigin variant"
        );
    }
    names.sort_unstable();
    let unique = names.len();
    names.dedup();
    assert_eq!(names.len(), unique, "trigger wire names must be unique");
}

/// Outcome coverage is unknown until an outcome is observed. Once one is,
/// pending interventions stay in the denominator so coverage reflects the
/// whole intervention surface.
#[test]
fn from_cycle_outcome_coverage_requires_observed_outcome() {
    let cycle = CycleOutcome {
        delivery: DeliveryTally {
            typed: 2,
            retained: 2,
            lost: 0,
        },
        outcome: OutcomeTally {
            verified: 1,
            failed: 1,
            pending: 1,
            not_applicable: 2,
            unknown: 0,
        },
    };
    let metrics = LoopMetrics::from_cycle(0, &[], &[], &cycle, 0, TriggerOrigin::Scheduled);
    assert_eq!(metrics.outcome_coverage, Some(1.0 / 3.0));
    assert_eq!(metrics.outcome_pending, 1);
    assert_eq!(metrics.outcome_not_applicable, 2);
    assert_eq!(metrics.outcome_unknown, 0);
}

/// Notify is a delivered observation with no outcome path: delivery is
/// complete, outcome remains unknown.
#[test]
fn from_cycle_notify_only_has_delivery_but_no_outcome() {
    let signal = Signal::new(LoopId::Cybernetics, SignalMetric::ToolReliability, 0.1, 0.2);
    let deviation = Deviation::from_signal(&signal).unwrap();
    let action = RegulatoryAction::new(
        LoopId::Curation,
        ActionType::Notify,
        RegulatoryActionParams::reason("informational_observation"),
    );
    let cycle = CycleOutcome {
        delivery: DeliveryTally {
            typed: 1,
            retained: 1,
            lost: 0,
        },
        outcome: OutcomeTally {
            not_applicable: 1,
            ..OutcomeTally::default()
        },
    };
    let metrics = LoopMetrics::from_cycle(
        0,
        &[deviation],
        &[action],
        &cycle,
        0,
        TriggerOrigin::Scheduled,
    );
    assert_eq!(metrics.delivery_coverage, 1.0);
    assert_eq!(metrics.outcome_coverage, None);
    assert_eq!(metrics.outcome_not_applicable, 1);
}

/// The action's wire shape carries the typed metric under `metric`; the
/// retired string field is not kept as a compatibility alias. Event-only
/// actions omit the field entirely.
#[test]
fn regulatory_action_serializes_typed_metric_identity() {
    let metric_action = RegulatoryAction::with_metric(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::reason("tool_reliability_degraded"),
        SignalMetric::ToolReliability,
    );
    let value = serde_json::to_value(&metric_action).expect("action serializes");
    assert_eq!(value["metric"], "tool_reliability");
    assert!(value.get("metric_name").is_none());

    let event_action = RegulatoryAction::new(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::reason("inference_observation_gap"),
    );
    let value = serde_json::to_value(&event_action).expect("event action serializes");
    assert!(value.get("metric").is_none());
}

// ── TriggerOrigin::Prompted tests (F1) ─────────────────────────────────

/// Pin F1: `TriggerOrigin::Prompted` is distinct from `Manual`. The
/// `Prompted` variant represents a model-initiated-but-human-gated stage
/// (e.g. `gemba-walk` step 4), while `Manual` is operator-initiated.
#[test]
fn triggered_origin_prompted_is_distinct_from_manual() {
    assert_ne!(TriggerOrigin::Prompted, TriggerOrigin::Manual);
    assert_ne!(TriggerOrigin::Prompted, TriggerOrigin::Scheduled);
    assert_ne!(TriggerOrigin::Prompted, TriggerOrigin::AlertDriven);
    assert_ne!(TriggerOrigin::Prompted, TriggerOrigin::EventDriven);
}

/// Pin F1: `LoopMetrics::from_cycle` accepts `Prompted` as a trigger and
/// records it. The trigger is carried through to the `LoopMetrics.trigger`
/// field so downstream consumers can distinguish `Prompted` cycles from
/// `Manual` cycles.
#[test]
fn prompted_triggers_tracked_separately_from_manual() {
    let metrics_prompted = LoopMetrics::from_cycle(
        0,
        &[],
        &[],
        &CycleOutcome::default(),
        0,
        TriggerOrigin::Prompted,
    );
    assert_eq!(metrics_prompted.trigger, TriggerOrigin::Prompted);

    let metrics_manual = LoopMetrics::from_cycle(
        0,
        &[],
        &[],
        &CycleOutcome::default(),
        0,
        TriggerOrigin::Manual,
    );
    assert_eq!(metrics_manual.trigger, TriggerOrigin::Manual);
    assert_ne!(
        metrics_prompted.trigger, metrics_manual.trigger,
        "Prompted and Manual must be distinguishable in LoopMetrics"
    );
}

// ── LoopView tests (F2 + F5) ───────────────────────────────────────────

/// Pin F5: `SenseReading` has five distinct variants. Empty is never
/// blank — idle, partial, fault, and unknown are distinct states, not a
/// single "no data" bucket.
#[test]
fn sense_reading_distinguishes_five_states() {
    let states = [
        SenseReading::Empty,
        SenseReading::Idle,
        SenseReading::Partial,
        SenseReading::Fault,
        SenseReading::Unknown,
    ];
    for (index, state) in states.iter().enumerate() {
        for other in &states[index + 1..] {
            assert_ne!(state, other);
        }
    }
}

/// Quiet coverage must not mask a live defect, while a measured homeostatic
/// cycle remains a real observation with partial coverage.
#[test]
fn loop_view_partial_coverage_preserves_demand_and_defects() {
    let defect = LoopView::new(
        LoopModel::Stalled,
        SenseReading::Partial,
        OutcomeTrust::Unverified,
        LivenessTrust::Live,
    );
    assert_eq!(
        defect.reading,
        Reading::Broken,
        "a measured, undispositioned deviation remains Broken despite a quiet sibling"
    );

    let all_quiet_defect = LoopView::new(
        LoopModel::Stalled,
        SenseReading::Idle,
        OutcomeTrust::Unverified,
        LivenessTrust::Live,
    );
    assert_eq!(
        all_quiet_defect.reading,
        Reading::Broken,
        "coverage never erases an already-recorded unmet demand"
    );

    let met = LoopView::new(
        LoopModel::Producing,
        SenseReading::Partial,
        OutcomeTrust::Unverified,
        LivenessTrust::Live,
    );
    assert_eq!(
        met.reading,
        Reading::Homeostatic,
        "measured signals can establish demand met; coverage is reported separately"
    );
}

/// Pin F2: `LoopView` composes four modules into a `Reading`. The
/// composition logic must distinguish wiring-closed (never ran) from
/// turning (running and verified) from broken (running but failing)
/// from unobserved (can't tell).
#[test]
fn loop_view_composes_four_modules_into_reading() {
    // NeverRun -> WiringClosed (dominant failure mode: wired but never ticked)
    let view = LoopView::new(
        LoopModel::Producing,
        SenseReading::Empty,
        OutcomeTrust::Trusted,
        LivenessTrust::NeverRun,
    );
    assert_eq!(
        view.reading,
        Reading::WiringClosed,
        "NeverRun -> WiringClosed regardless of other modules"
    );

    // Live + Fault -> Broken (sensor is broken, loop is turning but can't sense)
    let view = LoopView::new(
        LoopModel::Producing,
        SenseReading::Fault,
        OutcomeTrust::Trusted,
        LivenessTrust::Live,
    );
    assert_eq!(
        view.reading,
        Reading::Broken,
        "Fault sensor -> Broken (turning but can't sense)"
    );

    // Live + Unknown -> Unobserved (can't read the sensor)
    let view = LoopView::new(
        LoopModel::Producing,
        SenseReading::Unknown,
        OutcomeTrust::Trusted,
        LivenessTrust::Live,
    );
    assert_eq!(
        view.reading,
        Reading::Unobserved,
        "Unknown sensor -> Unobserved"
    );

    // Live + Empty + NotProducing -> WiringClosed (chain not producing)
    let view = LoopView::new(
        LoopModel::NotProducing,
        SenseReading::Empty,
        OutcomeTrust::Unverified,
        LivenessTrust::Live,
    );
    assert_eq!(
        view.reading,
        Reading::WiringClosed,
        "NotProducing -> WiringClosed (wired but not turning)"
    );

    // Live + Empty + Producing + Untrusted -> Broken (actions making things worse)
    let view = LoopView::new(
        LoopModel::Producing,
        SenseReading::Empty,
        OutcomeTrust::Untrusted,
        LivenessTrust::Live,
    );
    assert_eq!(
        view.reading,
        Reading::Broken,
        "Untrusted -> Broken (turning but not working)"
    );

    // Live + Empty + Producing + Trusted -> Turning (working!)
    let view = LoopView::new(
        LoopModel::Producing,
        SenseReading::Empty,
        OutcomeTrust::Trusted,
        LivenessTrust::Live,
    );
    assert_eq!(
        view.reading,
        Reading::Turning,
        "Trusted + Producing + Live -> Turning"
    );

    // Live + Empty + Stalled + Unverified -> Broken: deviations exist with
    // no typed disposition — the unacknowledged-alarm class (sensed, then
    // dropped with no action). The former Stalled + Unverified -> Unobserved
    // mapping read this defect as "not enough data" (the weeks-long
    // `deviations: 1, advisories_computed: 0` signature read `unobserved`
    // while the healthy side of a higher-is-worse ratio was silently
    // dropped by the policy — observed live through 2026-11-02).
    let view = LoopView::new(
        LoopModel::Stalled,
        SenseReading::Empty,
        OutcomeTrust::Unverified,
        LivenessTrust::Live,
    );
    assert_eq!(
        view.reading,
        Reading::Broken,
        "Stalled (undispositioned deviations) -> Broken, never Unobserved"
    );

    // Live + Empty + Producing + Unverified -> Homeostatic: the chain met
    // its cycle's demand (no deviations, or all dispositioned) with impact
    // unverified — the ordinary healthy quiet session. Before this state
    // existed, every such session read `unobserved` indefinitely.
    let view = LoopView::new(
        LoopModel::Producing,
        SenseReading::Empty,
        OutcomeTrust::Unverified,
        LivenessTrust::Live,
    );
    assert_eq!(
        view.reading,
        Reading::Homeostatic,
        "Producing (demand met) + Unverified -> Homeostatic, never Unobserved"
    );

    // Stale + Empty + Producing + Unverified -> WiringClosed: a stopped
    // writer cannot claim a current healthy observation.
    let view = LoopView::new(
        LoopModel::Producing,
        SenseReading::Empty,
        OutcomeTrust::Unverified,
        LivenessTrust::Stale,
    );
    assert_eq!(
        view.reading,
        Reading::WiringClosed,
        "Stale + Producing + Unverified -> WiringClosed"
    );

    // Stale + Empty + Producing + Trusted -> WiringClosed: even a verified
    // prior outcome is not a current observation.
    let view = LoopView::new(
        LoopModel::Producing,
        SenseReading::Empty,
        OutcomeTrust::Trusted,
        LivenessTrust::Stale,
    );
    assert_eq!(
        view.reading,
        Reading::WiringClosed,
        "Stale + Trusted + Producing -> WiringClosed"
    );

    // Live + Idle + Producing + Unverified -> Unobserved (sensor hasn't ticked)
    let view = LoopView::new(
        LoopModel::Producing,
        SenseReading::Idle,
        OutcomeTrust::Unverified,
        LivenessTrust::Live,
    );
    assert_eq!(
        view.reading,
        Reading::Unobserved,
        "Idle sensor + Unverified -> Unobserved"
    );
}

/// Staleness must not mask a stronger live defect. The priority order in
/// `compute_reading` is part of the shared feedback contract, so pin the
/// combinations where `Stale` competes with Fault, Unknown, Idle, and
/// Stalled rather than only testing Stale in an otherwise healthy view.
#[test]
fn loop_view_stale_does_not_mask_live_defects() {
    let stale_view = |loop_model, panel_absence, outcome_trust| {
        LoopView::new(
            loop_model,
            panel_absence,
            outcome_trust,
            LivenessTrust::Stale,
        )
        .reading
    };

    assert_eq!(
        stale_view(
            LoopModel::Producing,
            SenseReading::Fault,
            OutcomeTrust::Unverified
        ),
        Reading::Broken,
        "a broken sensor outranks a stale writer"
    );
    assert_eq!(
        stale_view(
            LoopModel::Stalled,
            SenseReading::Empty,
            OutcomeTrust::Unverified
        ),
        Reading::Broken,
        "unmet demand outranks a stale writer"
    );
    assert_eq!(
        stale_view(
            LoopModel::Producing,
            SenseReading::Unknown,
            OutcomeTrust::Unverified
        ),
        Reading::Unobserved
    );
    assert_eq!(
        stale_view(
            LoopModel::Producing,
            SenseReading::Idle,
            OutcomeTrust::Unverified
        ),
        Reading::Unobserved
    );
    assert_eq!(
        stale_view(
            LoopModel::Producing,
            SenseReading::Empty,
            OutcomeTrust::Unverified
        ),
        Reading::WiringClosed,
        "a healthy prior reading cannot remain current after the writer stops"
    );
}

/// Pin F2: `Reading::Display` produces a human-readable string for each
/// variant. The Fermi `LoopView` produces "a Reading and a sentence."
#[test]
fn reading_display_provides_human_readable_string() {
    assert_eq!(Reading::Turning.to_string(), "turning");
    assert_eq!(Reading::Homeostatic.to_string(), "homeostatic");
    assert_eq!(Reading::Strained.to_string(), "strained");
    assert_eq!(Reading::WiringClosed.to_string(), "wiring-closed");
    assert_eq!(Reading::Broken.to_string(), "broken");
    assert_eq!(Reading::Unobserved.to_string(), "unobserved");
}

#[test]
fn loop_view_active_dispositioned_deviations_read_strained() {
    let view = LoopView::new(
        LoopModel::Escalating,
        SenseReading::Partial,
        OutcomeTrust::Unverified,
        LivenessTrust::Live,
    );
    assert_eq!(
        view.reading,
        Reading::Strained,
        "active dispositioned deviations must read Strained, not Homeostatic"
    );
}

// ── StageActions tests (F4) ─────────────────────────────────────────────

/// Pin F4: `StageActions` registry maps `Prompted` stages to MCP tool
/// names. The registry is the declared surface — without it, a new
/// `Prompted` stage has no enforced door.
#[test]
fn stage_actions_registry_maps_prompted_stages_to_mcp_tools() {
    let mut actions = StageActions::new();
    assert!(actions.is_empty());

    // Register the gemba-walk ACT stage as a Prompted door.
    actions.register(
        TriggerOrigin::Prompted,
        "gemba_walk_act",
        vec!["kanban_task_verify".to_string()],
    );

    assert_eq!(actions.len(), 1);
    assert!(!actions.is_empty());

    // Look up the doors for the Prompted stage.
    let doors = actions.doors(TriggerOrigin::Prompted, "gemba_walk_act");
    assert_eq!(doors, ["kanban_task_verify"]);

    // A Manual trigger for the same stage name returns no doors —
    // Prompted and Manual are distinct trigger types.
    let manual_doors = actions.doors(TriggerOrigin::Manual, "gemba_walk_act");
    assert_eq!(
        manual_doors.len(),
        0,
        "Manual trigger has no doors for a Prompted stage"
    );

    // all_doors returns the full registry.
    let all = actions.all_doors();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].0, TriggerOrigin::Prompted);
    assert_eq!(all[0].1, "gemba_walk_act");
    assert_eq!(all[0].2, ["kanban_task_verify"]);
}
