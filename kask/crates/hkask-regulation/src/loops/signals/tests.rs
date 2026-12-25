use super::*;

/// Pins the strict boundary semantics: a value exactly AT the
/// set-point is not a deviation. This is the boundary check behind
/// `tool_reliability_degraded` and friends — non-strict (`>=`/`<=`)
/// semantics here would fire an alert when value and threshold are
/// equal, the "0 exceeds 0" false-positive class.
#[test]
fn from_signal_returns_none_at_set_point_equality() {
    let signal = Signal::new(
        LoopId::Cybernetics,
        SignalMetric::ToolReliability,
        0.80,
        0.80,
    );
    assert!(
        Deviation::from_signal(&signal).is_none(),
        "value == set-point is the homeostatic state, not a deviation"
    );
}

#[test]
fn metric_wire_names_are_consistent_for_every_variant() {
    // `SignalMetric::ALL` is the single declaration table, so this test
    // covers every current and future variant instead of maintaining a
    // second hand-written list.
    let mut names = Vec::with_capacity(SignalMetric::ALL.len());
    for metric in SignalMetric::ALL {
        let name = metric.as_str();
        names.push(name);
        assert_eq!(
            serde_json::to_value(metric).expect("metric serializes"),
            serde_json::Value::String(name.to_string()),
            "serde and as_str must share the declaration-table name"
        );
    }
    names.sort_unstable();
    let unique = names.len();
    names.dedup();
    assert_eq!(names.len(), unique, "wire names must be unique");
}

#[test]
fn no_data_reason_wire_names_are_consistent_for_every_variant() {
    let mut names = Vec::with_capacity(NoDataReason::ALL.len());
    for reason in NoDataReason::ALL {
        let name = reason.as_str();
        names.push(name);
        assert_eq!(
            serde_json::to_value(reason).expect("reason serializes"),
            serde_json::Value::String(name.to_string()),
            "serde and as_str must agree for every NoDataReason variant"
        );
    }
    names.sort_unstable();
    let unique = names.len();
    names.dedup();
    assert_eq!(names.len(), unique, "reason wire names must be unique");
}

/// The healthy side of a higher-is-worse ratio is not a deviation: a
/// native-first rate BELOW its threshold is the compliant reading, never a
/// BelowSetPoint "deviation" that no policy rule can disposition (the
/// chronic `deviations: 1, advisories_computed: 0, coverage 0.0`
/// signature, observed live for weeks through 2026-11-02).
#[test]
fn native_first_rate_below_set_point_is_healthy() {
    let signal = Signal::new(
        LoopId::Cybernetics,
        SignalMetric::NativeFirstRate,
        0.0,
        0.65,
    );
    assert!(
        Deviation::from_signal(&signal).is_none(),
        "rate below threshold is the healthy side of a higher-is-worse ratio"
    );
}

/// The count family is healthy below a configured tolerance too
/// (`algedonic_events_max` is operator-configurable): a count under the
/// tolerance is not a deviation in either direction.
#[test]
fn count_under_configured_tolerance_is_healthy() {
    let signal = Signal::new(LoopId::Cybernetics, SignalMetric::AlgedonicEvents, 1.0, 3.0);
    assert!(
        Deviation::from_signal(&signal).is_none(),
        "count under the configured tolerance is healthy, not a BelowSetPoint deviation"
    );
}

/// Above the threshold the ratio still deviates — the fix must not
/// suppress the actionable side.
#[test]
fn native_first_rate_above_set_point_still_deviates() {
    let signal = Signal::new(
        LoopId::Cybernetics,
        SignalMetric::NativeFirstRate,
        1.0,
        0.65,
    );
    let deviation =
        Deviation::from_signal(&signal).expect("a rate above the threshold still deviates");
    assert_eq!(deviation.direction, DeviationDirection::AboveSetPoint);
}
