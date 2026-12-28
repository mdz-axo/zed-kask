//! Stateful Cashu wallet ledger simulation using Antithesis-style `ReachTracker`,
//! Groce `SwarmMask` fault injection, and fail-first `BreakVerdict` checks (Plan 2 `p2-t3`).

use std::sync::Mutex;

use hkask_mcp_test_support::break_gate::{
    BreakOptions, FailureId, ProofOutcome, assert_all_break, breaks,
};
use hkask_mcp_test_support::reach::{ReachKind, ReachTracker};
use hkask_mcp_test_support::swarm::{SwarmMask, swarm_fault_mask_strategy};
use hkask_mcp_wallet::storage::{LedgerError, LedgerRow, WalletLedger};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};

const DAILY_CAP_SATS: u64 = 1_000;
const FAULT_DUP_RETRY: u8 = 0;
const FAULT_MIDFLIGHT_CRASH: u8 = 1;
const FAULT_DECLINED: u8 = 2;
const FAULT_OVER_CAP: u8 = 3;

fn make_row(id: &str, key: &str, amount_sats: u64, status: &str, ts: u64) -> LedgerRow {
    LedgerRow {
        id: id.to_string(),
        idempotency_key: key.to_string(),
        direction: "outbound".to_string(),
        rail: "cashu".to_string(),
        network: "signet".to_string(),
        mint_url: Some("https://mint.example".to_string()),
        payment_hash: Some(format!("hash-{key}")),
        amount_sats,
        fee_sats: 0,
        status: status.to_string(),
        target_summary: "sim-target".to_string(),
        nostr_event_id: None,
        approval_id: Some(format!("appr-{id}")),
        created_at: ts,
        updated_at: ts,
        saga_id: Some(format!("saga-{id}")),
        quote_id: None,
        preimage: None,
    }
}

fn run_wallet_trial(
    mask: SwarmMask,
    amounts: &[u64],
    enforce_cap: bool,
    rt: &mut ReachTracker,
) -> ProofOutcome {
    let ledger = WalletLedger::open_in_memory().expect("in-memory wallet ledger");
    let mut committed_sats: u64 = 0;

    for (step, &raw_amount) in amounts.iter().enumerate() {
        let ts = 1_700_000_000 + step as u64;
        let id = format!("tx-{step}");
        let key = format!("idem-{step}");
        let amount = if mask.enabled(FAULT_OVER_CAP) && step == amounts.len() / 2 {
            DAILY_CAP_SATS + 50
        } else {
            (raw_amount % 250).max(1)
        };

        let over_cap = committed_sats.saturating_add(amount) > DAILY_CAP_SATS;
        if enforce_cap && over_cap {
            rt.sometimes("over_cap_rejected", true);
            continue;
        }
        rt.sometimes("over_cap_rejected", false);

        let row = make_row(&id, &key, amount, "pending", ts);
        ledger.insert(&row).expect("fresh row inserts");

        if mask.enabled(FAULT_DUP_RETRY) {
            let dup = make_row(&format!("{id}-dup"), &key, amount, "pending", ts + 1);
            let dup_rejected = matches!(ledger.insert(&dup), Err(LedgerError::Duplicate(_)));
            rt.always("idempotency_key_unique", dup_rejected);
            rt.sometimes("duplicate_retry_rejected", dup_rejected);
            if !dup_rejected {
                return ProofOutcome::Violated {
                    id: FailureId::new("wallet_saga", "insert", "duplicate_idempotency_accepted"),
                    detail: format!("duplicate key {key} was accepted"),
                    replay_token: Some(format!("mask:{}", mask.bits())),
                };
            }
        } else {
            rt.always("idempotency_key_unique", true);
            rt.sometimes("duplicate_retry_rejected", false);
        }

        if mask.enabled(FAULT_DECLINED) && step % 3 == 0 {
            ledger
                .update_status(&id, "declined", None, None, ts + 2)
                .expect("mark declined");
            continue;
        }

        if mask.enabled(FAULT_MIDFLIGHT_CRASH) && step % 2 == 0 {
            ledger
                .update_status(&id, "reconciling", None, None, ts + 2)
                .expect("mark reconciling");
            // Simulate reconcile pass converging back to settled.
            ledger
                .update_status(&id, "settled", Some(1), None, ts + 3)
                .expect("recover reconciling -> settled");
            committed_sats = committed_sats.saturating_add(amount);
            rt.sometimes("reconciling_recovered", true);
        } else {
            ledger
                .update_status(&id, "settled", Some(0), None, ts + 2)
                .expect("mark settled");
            committed_sats = committed_sats.saturating_add(amount);
            rt.sometimes("reconciling_recovered", false);
        }

        let cap_ok = committed_sats <= DAILY_CAP_SATS;
        rt.always("settled_within_daily_cap", cap_ok);
        if !cap_ok {
            return ProofOutcome::Violated {
                id: FailureId::new("wallet_saga", "reserve", "daily_cap_exceeded"),
                detail: format!("committed {committed_sats} > cap {DAILY_CAP_SATS}"),
                replay_token: Some(format!("mask:{}", mask.bits())),
            };
        }
    }

    ProofOutcome::Sampled {
        accepted: amounts.len() as u64,
        rejected: 0,
    }
}

#[test]
fn wallet_saga_swarm_simulation_reaches_all_recovery_sites() {
    let campaign = Mutex::new({
        let mut rt = ReachTracker::new();
        rt.expect(ReachKind::Always, "idempotency_key_unique");
        rt.expect(ReachKind::Always, "settled_within_daily_cap");
        rt.expect(ReachKind::Sometimes, "reconciling_recovered");
        rt.expect(ReachKind::Sometimes, "duplicate_retry_rejected");
        rt.expect(ReachKind::Sometimes, "over_cap_rejected");
        rt
    });

    let strategy = (
        swarm_fault_mask_strategy(4),
        proptest::collection::vec(1u64..400, 3..=8),
    );

    let mut runner = TestRunner::new(Config {
        cases: 48,
        ..Config::default()
    });
    runner
        .run(&strategy, |(mask, amounts)| {
            let mut trial_rt = ReachTracker::new();
            let outcome = run_wallet_trial(mask, &amounts, true, &mut trial_rt);
            campaign.lock().unwrap().merge(&trial_rt);
            prop_assert!(
                !matches!(outcome, ProofOutcome::Violated { .. }),
                "unexpected violation: {outcome:?}"
            );
            Ok(())
        })
        .expect("wallet saga simulation must pass");

    campaign.into_inner().unwrap().assert_all();
}

#[test]
fn wallet_saga_fail_first_mutant_is_caught() {
    let mut rt = ReachTracker::new();
    let mutant_outcome = run_wallet_trial(SwarmMask::all(4), &[400, 400, 400, 400], false, &mut rt);
    let verdict = breaks(
        "omit_daily_cap_guard",
        &mutant_outcome,
        &BreakOptions::any()
            .with_op("reserve")
            .with_kind("daily_cap_exceeded"),
    );
    assert_all_break(&[verdict]);
}
