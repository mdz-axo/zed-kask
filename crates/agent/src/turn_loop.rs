//! Turn-loop legs: the policy blocks that drive one agent-to-model turn,
//! extracted from `Thread::run_turn_internal` one leg at a time.
//!
//! SakanaCode loop-composition reference model (design authority, operator
//! ruling 2026-12-14; `kask/docs/research/sakanacode-loop-composition-reference-model.md`):
//! the tiny driver calls named legs on a concrete deep host — the builtin
//! engine takes `Arc<Session>` directly, with no trait. zed-kask conforms:
//! each leg is a named, directly-testable function over the concrete
//! `WeakEntity<Thread>` host. Behavior is unchanged — the loop calls the
//! legs in the same order with the same arguments (structure-only
//! extraction; the existing loop tests pass with unchanged assertions).

use anyhow::{Result, anyhow};
use chrono::Utc;
use gpui::{AsyncApp, WeakEntity};

use crate::Thread;

/// The pre-loop gates for a durable-delegation turn: the execution must be
/// live, the turn-request budget must admit this turn, and the wall-clock
/// budget must not already be exhausted. `Err` aborts the turn before any
/// model request is built.
pub(crate) async fn preflight_delegation(
    this: &WeakEntity<Thread>,
    cx: &mut AsyncApp,
) -> Result<()> {
    if let Some(runtime) = this.read_with(cx, |this, _| this.kask.delegation_runtime_snapshot())? {
        if runtime.execution.state != crate::delegation_ledger::DelegationExecutionState::Executing
        {
            return Err(anyhow!(
                "durable delegation is {}; no turn was started",
                runtime.execution.state.as_str()
            ));
        }
        let database = cx
            .update(|cx| crate::db::ThreadsDatabase::connect(cx))
            .await
            .map_err(|error| anyhow!(error.to_string()))?;
        match database
            .begin_delegation_turn(
                runtime.execution.execution_key.clone(),
                runtime.limits().max_turn_requests,
                Utc::now(),
            )
            .await
            .map_err(|error| anyhow!(error.to_string()))?
        {
            crate::delegation_ledger::DelegationTurnStart::Started { execution } => {
                this.update(cx, |this, _| {
                    if let Some(runtime) = this.kask.delegation_runtime_mut().as_mut() {
                        runtime.execution = execution;
                    }
                })?;
            }
            crate::delegation_ledger::DelegationTurnStart::BudgetExhausted {
                execution,
                reason,
            } => {
                this.update(cx, |this, _| {
                    if let Some(runtime) = this.kask.delegation_runtime_mut().as_mut() {
                        runtime.execution = execution;
                    }
                })?;
                return Err(anyhow!(reason));
            }
            crate::delegation_ledger::DelegationTurnStart::Inactive { reason, .. } => {
                return Err(anyhow!(reason));
            }
        }
    }
    if let Some(runtime) = this.read_with(cx, |this, _| this.kask.delegation_runtime_snapshot())?
        && runtime.wall_clock_remaining_ms(Utc::now()) == Some(0)
    {
        let reason = format!(
            "wall-clock budget exhausted ({} ms)",
            runtime.limits().max_wall_clock_ms
        );
        let mut runtime = runtime;
        runtime.mark_terminal(
            crate::delegation_ledger::DelegationExecutionState::BudgetExhausted,
            reason.clone(),
        );
        let execution_key = runtime.execution.execution_key.clone();
        this.update(cx, |this, _| {
            this.kask.set_delegation_runtime(runtime);
        })?;
        let database = cx
            .update(|cx| crate::db::ThreadsDatabase::connect(cx))
            .await
            .map_err(|error| anyhow!(error.to_string()))?;
        let _ = database
            .mark_delegation_budget_exhausted(execution_key, reason, Utc::now())
            .await;
        return Err(anyhow!(
            "durable delegation wall-clock budget exhausted; no turn was started"
        ));
    }
    Ok(())
}
