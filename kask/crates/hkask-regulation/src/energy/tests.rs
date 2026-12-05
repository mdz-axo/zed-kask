use super::*;

fn agent() -> WebID {
    WebID::from_persona(b"override-agent")
}

/// expect: "A curation override applies to an agent before its first metered call" [P9]
#[tokio::test]
async fn override_before_first_charge_enforces_override_ceiling() {
    let manager = CallCapManager::new();
    let agent = agent();

    manager.apply_override(agent, 5).await;

    for call in 0..5 {
        assert_eq!(
            manager.charge_metered(&agent).await,
            CallMeterOutcome::Charged,
            "call {call} must be charged against the override ceiling"
        );
    }
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::CeilingReached { ceiling: 5 },
        "the override ceiling must bind before any auto-registration default"
    );
}

/// expect: "Clearing an override on a never-registered agent restores the auto-registration default" [P9]
#[tokio::test]
async fn clear_override_restores_default_for_unknown_agent() {
    let manager = CallCapManager::new();
    let agent = agent();

    manager.apply_override(agent, 5).await;
    manager.apply_override(agent, 7).await;
    manager.clear_override(agent).await;

    let statuses = manager.all_agent_statuses().await;
    let (_, status) = statuses
        .iter()
        .find(|(id, _)| *id == agent)
        .expect("override creates the cap");
    assert_eq!(status.ceiling, DEFAULT_RUNAWAY_CALL_CEILING);
    assert_eq!(status.remaining, DEFAULT_RUNAWAY_CALL_CEILING);
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );
}
