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

/// expect: "A curation override ceiling survives the cap's own window refill" [P9]
#[tokio::test(start_paused = true)]
async fn override_ceiling_survives_window_refill() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.apply_override(agent, 5).await;
    for _ in 0..5 {
        assert_eq!(
            manager.charge_metered(&agent).await,
            CallMeterOutcome::Charged
        );
    }
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::CeilingReached { ceiling: 5 }
    );

    tokio::time::advance(std::time::Duration::from_secs(10)).await;
    for call in 0..5 {
        assert_eq!(
            manager.charge_metered(&agent).await,
            CallMeterOutcome::Charged,
            "post-refill call {call} must use the override ceiling"
        );
    }
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::CeilingReached { ceiling: 5 },
        "the refill must use the override ceiling, not the default"
    );
}

/// expect: "The runaway-loop breaker refills its window without a regulation tick" [P9]
#[tokio::test(start_paused = true)]
async fn cap_refills_after_window_without_regulation_tick() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.register_call_cap(agent, 2).await;

    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::CeilingReached { ceiling: 2 }
    );

    tokio::time::advance(std::time::Duration::from_secs(9)).await;
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::CeilingReached { ceiling: 2 },
        "the window must not refill early"
    );

    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged,
        "the cap owns its window; no tick is required"
    );
}

/// expect: "Credit cannot erase an exhaustion event before the next tick observes it" [P9]
#[tokio::test]
async fn pending_exhaustion_survives_credit() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.register_call_cap(agent, 1).await;
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );

    manager.credit(&agent, 1).await;

    assert_eq!(manager.take_exhausted().await.len(), 1);
    assert!(manager.take_exhausted().await.is_empty());
}

/// expect: "An override cannot erase an exhaustion event before the next tick observes it" [P9]
#[tokio::test]
async fn pending_exhaustion_survives_override() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.register_call_cap(agent, 1).await;
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );

    manager.apply_override(agent, 2).await;

    assert_eq!(manager.take_exhausted().await.len(), 1);
    assert!(manager.take_exhausted().await.is_empty());
}

/// expect: "Clearing an override cannot erase an exhaustion event before the next tick observes it" [P9]
#[tokio::test]
async fn pending_exhaustion_survives_override_clear() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.apply_override(agent, 1).await;
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );

    manager.clear_override(agent).await;

    assert_eq!(manager.take_exhausted().await.len(), 1);
    assert!(manager.take_exhausted().await.is_empty());
}

/// expect: "Repeated refused calls do not re-arm an exhaustion already observed" [P9]
#[tokio::test]
async fn refused_charge_does_not_rearm_exhaustion() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.register_call_cap(agent, 1).await;
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );
    assert_eq!(manager.take_exhausted().await.len(), 1);

    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::CeilingReached { ceiling: 1 }
    );

    assert!(manager.take_exhausted().await.is_empty());
}

/// expect: "Re-registering a cap cannot erase a pending exhaustion event" [P9]
#[tokio::test]
async fn register_preserves_pending_exhaustion() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.register_call_cap(agent, 1).await;
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );

    manager.register_call_cap(agent, 1).await;

    assert_eq!(manager.take_exhausted().await.len(), 1);
}

/// expect: "Re-registering a cap preserves an active curation override" [P9]
#[tokio::test]
async fn register_preserves_active_override() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.apply_override(agent, 5).await;

    manager.register_call_cap(agent, 10).await;

    let statuses = manager.all_agent_statuses().await;
    let (_, status) = statuses
        .iter()
        .find(|(id, _)| *id == agent)
        .expect("registered");
    assert_eq!(status.ceiling, 5);
}

/// expect: "A window refill cannot erase an exhaustion event before the tick" [P9]
#[tokio::test(start_paused = true)]
async fn exhaustion_survives_window_without_recharge() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.register_call_cap(agent, 1).await;
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );

    tokio::time::advance(std::time::Duration::from_secs(10)).await;

    assert_eq!(manager.take_exhausted().await.len(), 1);
}

/// expect: "An exhaustion event reports the ceiling in force when it occurred" [P9]
#[tokio::test]
async fn exhaustion_event_keeps_original_ceiling() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.register_call_cap(agent, 1).await;
    assert_eq!(
        manager.charge_metered(&agent).await,
        CallMeterOutcome::Charged
    );

    manager.apply_override(agent, 5).await;

    let exhausted = manager.take_exhausted().await;
    assert_eq!(exhausted.len(), 1);
    assert_eq!(exhausted[0].1, 1);
}

/// expect: "An override to a zero ceiling is an observable exhaustion" [P9]
#[tokio::test]
async fn override_to_zero_arms_exhaustion() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.register_call_cap(agent, 5).await;

    manager.apply_override(agent, 0).await;

    let exhausted = manager.take_exhausted().await;
    assert_eq!(exhausted.len(), 1);
    assert_eq!(exhausted[0].1, 0);
}

/// expect: "Clearing an override back to a zero ceiling is an observable exhaustion" [P9]
#[tokio::test]
async fn clear_override_to_zero_arms_exhaustion() {
    let manager = CallCapManager::new();
    let agent = agent();
    manager.register_call_cap(agent, 0).await;
    assert_eq!(manager.take_exhausted().await.len(), 1);
    manager.apply_override(agent, 5).await;

    manager.clear_override(agent).await;

    let exhausted = manager.take_exhausted().await;
    assert_eq!(exhausted.len(), 1);
    assert_eq!(exhausted[0].1, 0);
}
