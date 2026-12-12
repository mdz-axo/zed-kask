use super::*;

fn agent() -> WebID {
    WebID::from_persona(b"dampener-agent")
}

/// expect: "Metacognitive directives dedup on the metacognitive window, not the standard window" [P9]
#[test]
fn metacognitive_directives_use_metacognitive_dedup_window() {
    let dampener = Dampener::with_windows(Duration::ZERO, Duration::from_secs(300), Duration::ZERO);
    let directive = CuratorDirective::OverrideEnergyBudget {
        agent: agent(),
        new_budget: 5,
    };

    assert!(!dampener.should_dampen_directive(&directive));
    assert!(
        dampener.should_dampen_directive(&directive),
        "an immediate repeat must be suppressed by the 300s metacognitive window even though the standard window is zero"
    );
}

/// expect: "Routine directives dedup on the standard window, not the metacognitive window" [P9]
#[test]
fn routine_directives_use_standard_dedup_window() {
    let dampener = Dampener::with_windows(Duration::from_secs(300), Duration::ZERO, Duration::ZERO);
    let directive = CuratorDirective::ReplenishBudget {
        agent: agent(),
        amount: 1,
        priority: None,
    };

    assert!(!dampener.should_dampen_directive(&directive));
    assert!(
        dampener.should_dampen_directive(&directive),
        "an immediate repeat must be suppressed by the 300s standard window even though the metacognitive window is zero"
    );
}

/// expect: "Domain-scoped directives dedup per domain, not across unrelated domains" [P9]
#[test]
fn distinct_domains_do_not_suppress_each_other() {
    let dampener = Dampener::with_windows(Duration::from_secs(300), Duration::ZERO, Duration::ZERO);
    let inference = CuratorDirective::EscalateDomain {
        domain: "inference".to_string(),
        severity: hkask_types::EscalationSeverity::Warning,
        evidence: "variety deficit".to_string(),
    };
    let storage = CuratorDirective::EscalateDomain {
        domain: "storage".to_string(),
        severity: hkask_types::EscalationSeverity::Warning,
        evidence: "variety deficit".to_string(),
    };

    assert!(!dampener.should_dampen_directive(&inference));
    assert!(
        !dampener.should_dampen_directive(&storage),
        "a directive for a different domain must not be suppressed"
    );
    assert!(
        dampener.should_dampen_directive(&inference),
        "an immediate same-domain repeat must still be suppressed"
    );
}
