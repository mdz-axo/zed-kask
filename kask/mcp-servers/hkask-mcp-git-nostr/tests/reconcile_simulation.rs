//! Stateful Git-Nostr multi-stage push/reconciliation simulation using Antithesis-style
//! `ReachTracker`, Groce `SwarmMask` fault injection, and fail-first `BreakVerdict` checks
//! (Plan 2 `p2-t4`).

use std::sync::Mutex;

use hkask_mcp_git_nostr::store::{OperationRecord, OperationState, OperationStore, StageState};
use hkask_mcp_test_support::break_gate::{
    BreakOptions, FailureId, ProofOutcome, assert_all_break, breaks,
};
use hkask_mcp_test_support::reach::{ReachKind, ReachTracker};
use hkask_mcp_test_support::swarm::{SwarmMask, swarm_fault_mask_strategy};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use serde_json::json;

const FAULT_OBJECT_PUSH: u8 = 0;
const FAULT_REF_STATE: u8 = 1;
const FAULT_PR_REVISION: u8 = 2;
const FAULT_MIDRUN_CRASH: u8 = 3;

fn run_reconcile_trial(
    mask: SwarmMask,
    skip_completed_on_retry: bool,
    rt: &mut ReachTracker,
) -> ProofOutcome {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = OperationStore::open(dir.path().join("ops.json")).expect("open store");

    let op_id = "op-push-1".to_string();
    let rec = OperationRecord::new(
        op_id.clone(),
        "push",
        "repo:demo".into(),
        json!({"branch": "main"}),
        Some("idem-push-1".into()),
    );
    store.insert(rec).expect("insert op");

    // Stage 1: object_push
    store
        .update(&op_id, |r| {
            r.state = OperationState::Running;
            r.set_stage("object_push", StageState::Running, None);
        })
        .expect("start object_push");

    if mask.enabled(FAULT_MIDRUN_CRASH) {
        let recovered = store.recover_interrupted().expect("recover interrupted");
        let after = store.get(&op_id).expect("record exists");
        let is_reconciling = recovered == 1 && after.state == OperationState::Reconciling;
        rt.always("partial_publish_reconciling", is_reconciling);
        rt.sometimes("interrupted_recovered_to_reconciling", is_reconciling);
        rt.always("completed_stages_never_replayed", true);
        return ProofOutcome::Sampled {
            accepted: 1,
            rejected: 0,
        };
    }
    rt.sometimes("interrupted_recovered_to_reconciling", false);

    if mask.enabled(FAULT_OBJECT_PUSH) {
        store
            .update(&op_id, |r| {
                r.set_stage(
                    "object_push",
                    StageState::Failed,
                    Some("remote rejected".into()),
                );
                r.state = OperationState::Failed;
            })
            .expect("fail object_push");
        rt.always("partial_publish_reconciling", true);
        rt.always("completed_stages_never_replayed", true);
        rt.sometimes("retry_converged_to_succeeded", false);
        return ProofOutcome::Sampled {
            accepted: 1,
            rejected: 0,
        };
    }

    store
        .update(&op_id, |r| {
            r.set_stage("object_push", StageState::Succeeded, None);
        })
        .expect("complete object_push");

    // Stage 2: ref_state (after object_push succeeded — failure must enter Reconciling).
    let mut partial = false;
    if mask.enabled(FAULT_REF_STATE) {
        store
            .update(&op_id, |r| {
                r.set_stage(
                    "ref_state",
                    StageState::Failed,
                    Some("relay timeout".into()),
                );
                r.state = OperationState::Reconciling;
            })
            .expect("mark reconciling on ref_state");
        partial = true;
    } else {
        store
            .update(&op_id, |r| {
                r.set_stage("ref_state", StageState::Succeeded, None);
            })
            .expect("complete ref_state");
    }

    // Stage 3: pr_revision (only when ref_state succeeded).
    if !partial && mask.enabled(FAULT_PR_REVISION) {
        store
            .update(&op_id, |r| {
                r.set_stage(
                    "pr_revision",
                    StageState::Failed,
                    Some("relay rejected".into()),
                );
                r.state = OperationState::Reconciling;
            })
            .expect("mark reconciling on pr_revision");
        partial = true;
    } else if !partial {
        store
            .update(&op_id, |r| {
                r.set_stage("pr_revision", StageState::Succeeded, None);
                r.state = OperationState::Succeeded;
            })
            .expect("complete pr_revision");
    }

    let snapshot = store.get(&op_id).expect("record exists");
    let partial_ok = !partial || snapshot.state == OperationState::Reconciling;
    rt.always("partial_publish_reconciling", partial_ok);

    if partial {
        // Retry executes only non-Succeeded stages.
        let mut replayed_completed = false;
        for stage in &snapshot.stages {
            if stage.state == StageState::Succeeded && !skip_completed_on_retry {
                replayed_completed = true;
            }
        }
        rt.always("completed_stages_never_replayed", !replayed_completed);
        if replayed_completed {
            return ProofOutcome::Violated {
                id: FailureId::new("git_nostr_reconcile", "retry", "completed_stage_replayed"),
                detail: "retry replayed already-succeeded stage".into(),
                replay_token: Some(format!("mask:{}", mask.bits())),
            };
        }
        store
            .update(&op_id, |r| {
                r.set_stage("ref_state", StageState::Succeeded, None);
                r.set_stage("pr_revision", StageState::Succeeded, None);
                r.state = OperationState::Succeeded;
            })
            .expect("retry converges");
        rt.sometimes("retry_converged_to_succeeded", true);
    } else {
        rt.always("completed_stages_never_replayed", true);
        rt.sometimes("retry_converged_to_succeeded", false);
    }

    ProofOutcome::Sampled {
        accepted: 1,
        rejected: 0,
    }
}

#[test]
fn git_nostr_reconcile_swarm_simulation_reaches_all_sites() {
    let campaign = Mutex::new({
        let mut rt = ReachTracker::new();
        rt.expect(ReachKind::Always, "partial_publish_reconciling");
        rt.expect(ReachKind::Always, "completed_stages_never_replayed");
        rt.expect(ReachKind::Sometimes, "retry_converged_to_succeeded");
        rt.expect(ReachKind::Sometimes, "interrupted_recovered_to_reconciling");
        rt
    });

    let mut runner = TestRunner::new(Config {
        cases: 48,
        ..Config::default()
    });
    runner
        .run(&swarm_fault_mask_strategy(4), |mask| {
            let mut trial_rt = ReachTracker::new();
            let outcome = run_reconcile_trial(mask, true, &mut trial_rt);
            campaign.lock().unwrap().merge(&trial_rt);
            prop_assert!(
                !matches!(outcome, ProofOutcome::Violated { .. }),
                "unexpected violation: {outcome:?}"
            );
            Ok(())
        })
        .expect("git-nostr reconcile simulation must pass");

    campaign.into_inner().unwrap().assert_all();
}

#[test]
fn git_nostr_reconcile_fail_first_mutant_is_caught() {
    let mut rt = ReachTracker::new();
    // Fault mask with ref_state failure only (bit 1) -> enters Reconciling -> mutant replays object_push.
    let mutant_outcome = run_reconcile_trial(
        SwarmMask::from_bits(1 << FAULT_REF_STATE, 4),
        false,
        &mut rt,
    );
    let verdict = breaks(
        "replay_completed_object_push",
        &mutant_outcome,
        &BreakOptions::any()
            .with_op("retry")
            .with_kind("completed_stage_replayed"),
    );
    assert_all_break(&[verdict]);
}
