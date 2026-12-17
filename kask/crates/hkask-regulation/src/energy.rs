//! Per-agent tool-call cap.
//!
//! Model: 1 unit = 1 governed tool invocation. Each agent has a hard ceiling on
//! calls per window; the cap refills when its own monotonic window elapses. A
//! call either fits (`remaining > 0`) or it does not. Exhaustion remains
//! observable until the next regulation tick; it never becomes a global
//! inference throttle.
//!
//! Curation can override an agent's ceiling (`OverrideEnergyBudget`), clear the
//! override (`ClearOverride`), or credit calls (`ReplenishBudget`); an override
//! survives window refills until cleared.

use hkask_types::WebID;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use tokio::time::Instant;

/// The cap-owned refill window.
///
/// Matches the regulation tick cadence, but the refill is owned by the cap so
/// safety does not depend on the Curator tick running. The deadline is anchored
/// at registration or the last due refill, not at exhaustion.
pub(crate) const CALL_CAP_WINDOW: Duration = Duration::from_secs(10);

/// Per-window call ceiling applied to an agent the composition root never
/// registered.
///
/// This is a runaway-loop breaker, not a budget: it is set high enough that no
/// terminating task reaches it, and low enough that a non-terminating tool loop
/// cannot run unbounded while Curator ticking is unavailable. An unregistered
/// agent is auto-registered at this ceiling rather than denied, because a
/// missing registration is a wiring omission, not an authorization decision.
pub const DEFAULT_RUNAWAY_CALL_CEILING: u32 = 10_000;

/// Result of metering one call against an agent's runaway ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallMeterOutcome {
    /// The call was charged against an already-registered ceiling.
    Charged,
    /// The agent had no ceiling; one was created at
    /// [`DEFAULT_RUNAWAY_CALL_CEILING`] and the call charged against it. The
    /// caller should log this once — it means the composition root did not seed
    /// this persona.
    AutoRegistered,
    /// The agent has burned its whole per-window ceiling. The call must not
    /// proceed; the cap refills when its monotonic window elapses.
    CeilingReached { ceiling: u32 },
}

/// A hard per-agent call ceiling with a mutable remaining counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallCap {
    ceiling: u32,
    remaining: u32,
}

impl CallCap {
    #[must_use]
    pub fn new(ceiling: u32) -> Self {
        Self {
            ceiling,
            remaining: ceiling,
        }
    }

    #[must_use]
    pub fn ceiling(&self) -> u32 {
        self.ceiling
    }

    /// True if at least one call is still available.
    #[must_use]
    pub fn can_proceed(&self) -> bool {
        self.remaining > 0
    }

    /// Consume one call. Returns `false` (and leaves the counter at 0) if empty.
    pub fn charge(&mut self) -> bool {
        if self.remaining > 0 {
            self.remaining -= 1;
            true
        } else {
            false
        }
    }

    /// Credit `amount` calls, saturating at the ceiling. Returns whether the
    /// remaining count changed.
    pub fn credit(&mut self, amount: u32) -> bool {
        let before = self.remaining;
        self.remaining = self.remaining.saturating_add(amount).min(self.ceiling);
        self.remaining != before
    }

    /// Reset remaining to the ceiling.
    pub fn reset(&mut self) {
        self.remaining = self.ceiling;
    }

    /// True when no calls remain in the current window.
    #[must_use]
    pub fn is_exhausted(&self) -> bool {
        self.remaining == 0
    }

    /// Replace the ceiling (used by curation overrides). Clamps `remaining` down
    /// if it now exceeds the new ceiling.
    pub fn set_ceiling(&mut self, ceiling: u32) {
        self.ceiling = ceiling;
        if self.remaining > ceiling {
            self.remaining = ceiling;
        }
    }
}

/// Read-only status snapshot for tests.
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct AgentCallCapStatus {
    pub ceiling: u32,
    pub remaining: u32,
}

#[cfg(test)]
impl From<&CallCap> for AgentCallCapStatus {
    fn from(cap: &CallCap) -> Self {
        Self {
            ceiling: cap.ceiling,
            remaining: cap.remaining,
        }
    }
}

/// A cap plus its independent window and the exhaustion event still owed to
/// the regulation tick. Kept manager-private so `CallCap`'s serialized shape
/// is unchanged.
#[derive(Debug, Clone, Copy)]
struct ManagedCallCap {
    cap: CallCap,
    reset_at: Instant,
    exhausted_since_observed: bool,
    exhausted_ceiling: u32,
}

impl ManagedCallCap {
    fn new(cap: CallCap, now: Instant) -> Self {
        let exhausted_since_observed = cap.is_exhausted();
        Self {
            cap,
            reset_at: now + CALL_CAP_WINDOW,
            exhausted_since_observed,
            exhausted_ceiling: cap.ceiling,
        }
    }

    fn replace_cap(&mut self, cap: CallCap, now: Instant) {
        self.cap = cap;
        self.reset_at = now + CALL_CAP_WINDOW;
        self.arm_if_exhausted();
    }

    fn arm_if_exhausted(&mut self) {
        if self.cap.is_exhausted() {
            self.exhausted_since_observed = true;
            self.exhausted_ceiling = self.cap.ceiling;
        }
    }

    fn reset_if_due(&mut self, now: Instant) {
        if now >= self.reset_at {
            self.cap.reset();
            self.reset_at = now + CALL_CAP_WINDOW;
        }
    }

    fn charge(&mut self) -> CallMeterOutcome {
        let was_exhausted = self.cap.is_exhausted();
        let outcome = if self.cap.charge() {
            CallMeterOutcome::Charged
        } else {
            CallMeterOutcome::CeilingReached {
                ceiling: self.cap.ceiling(),
            }
        };
        if !was_exhausted {
            self.arm_if_exhausted();
        }
        outcome
    }
}

/// A curation override: remembers the agent's original ceiling so `clear_override`
/// can restore it.
#[derive(Debug, Clone, Copy)]
struct OverrideRecord {
    original_ceiling: u32,
    override_ceiling: u32,
}

/// Per-agent call-cap registry with curation overrides.
///
/// The cap/override maps are interior-mutable (`Arc<RwLock<..>>`) so the manager
/// can be shared behind an `Arc<RwLock<CallCapManager>>` while still exposing
/// `&self` async methods — matching the prior budget manager shape callers
/// depend on. Administrative operations hold `overrides` before `caps`; no path
/// acquires them in the opposite order. [`Self::can_proceed`] fails closed for an
/// unregistered agent; the dispatch path's [`Self::charge_metered`] instead
/// auto-registers at the runaway ceiling and reports that wiring gap.
pub(crate) struct CallCapManager {
    caps: Arc<RwLock<HashMap<WebID, ManagedCallCap>>>,
    overrides: Arc<RwLock<HashMap<WebID, OverrideRecord>>>,
}

impl Default for CallCapManager {
    fn default() -> Self {
        Self::new()
    }
}

impl CallCapManager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            caps: Arc::new(RwLock::new(HashMap::new())),
            overrides: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Register (or replace) an agent's call cap.
    ///
    /// Re-registration updates the base ceiling without discarding a pending
    /// exhaustion event. If an override is active, its ceiling remains in force
    /// and `clear_override` restores the newly registered base ceiling.
    pub async fn register_call_cap(&self, agent: WebID, ceiling: u32) {
        let now = Instant::now();
        let mut overrides = self.overrides.write().await;
        let override_ceiling = overrides.get_mut(&agent).map(|record| {
            record.original_ceiling = ceiling;
            record.override_ceiling
        });
        let cap = CallCap::new(override_ceiling.unwrap_or(ceiling));
        let mut caps = self.caps.write().await;
        match caps.get_mut(&agent) {
            Some(entry) => entry.replace_cap(cap, now),
            None => {
                caps.insert(agent, ManagedCallCap::new(cap, now));
            }
        }
    }

    /// Fail-closed: an agent with no registered cap cannot proceed.
    pub async fn can_proceed(&self, agent: &WebID) -> bool {
        let mut caps = self.caps.write().await;
        let now = Instant::now();
        caps.get_mut(agent).is_some_and(|entry| {
            entry.reset_if_due(now);
            entry.cap.can_proceed()
        })
    }
    /// Meter one call, auto-registering an unknown agent at
    /// [`DEFAULT_RUNAWAY_CALL_CEILING`].
    ///
    /// This is the tool-dispatch path's entry point. Unlike [`Self::charge`], an
    /// unregistered agent is not an error: the ceiling exists to break runaway
    /// loops and to meter usage, so a missing registration auto-creates one and
    /// lets the call through (reporting [`CallMeterOutcome::AutoRegistered`] so
    /// the caller can log the wiring gap). The single refusal is
    /// [`CallMeterOutcome::CeilingReached`].
    ///
    /// Charging is a single write-locked read-modify-write, so concurrent callers
    /// cannot both observe remaining capacity and both charge it.
    pub async fn charge_metered(&self, agent: &WebID) -> CallMeterOutcome {
        let mut caps = self.caps.write().await;
        let now = Instant::now();
        match caps.get_mut(agent) {
            Some(entry) => {
                entry.reset_if_due(now);
                entry.charge()
            }
            None => {
                let mut cap = CallCap::new(DEFAULT_RUNAWAY_CALL_CEILING);
                cap.charge();
                caps.insert(*agent, ManagedCallCap::new(cap, now));
                CallMeterOutcome::AutoRegistered
            }
        }
    }

    /// Drain the cap-exhaustion events owed to the regulation tick. The flag
    /// survives a window refill so a cap that exhausted and recovered between
    /// ticks is still reported once. The returned ceiling is the one in force
    /// when the cap exhausted, not the ceiling after a later refill or override.
    pub(crate) async fn take_exhausted(&self) -> Vec<(WebID, u32)> {
        let mut caps = self.caps.write().await;
        let mut exhausted = Vec::new();
        for (agent, entry) in caps.iter_mut() {
            if entry.exhausted_since_observed {
                exhausted.push((*agent, entry.exhausted_ceiling));
                entry.exhausted_since_observed = false;
            }
        }
        exhausted
    }

    /// Credit `amount` calls to an agent (saturating at the ceiling). Returns
    /// false for an unknown agent or when the credit changes nothing.
    pub async fn credit(&self, agent: &WebID, amount: u32) -> bool {
        if let Some(entry) = self.caps.write().await.get_mut(agent) {
            entry.cap.credit(amount)
        } else {
            false
        }
    }

    /// Snapshot every agent's status for tests.
    #[cfg(test)]
    pub async fn all_agent_statuses(&self) -> Vec<(WebID, AgentCallCapStatus)> {
        self.caps
            .read()
            .await
            .iter()
            .map(|(id, entry)| (*id, AgentCallCapStatus::from(&entry.cap)))
            .collect()
    }

    /// Remove an agent's cap and any override. Called when the agent's session
    /// is released so per-thread WebIDs do not accumulate for the process
    /// lifetime. Lock order matches `register_call_cap` (overrides, then caps).
    pub async fn remove(&self, agent: &WebID) {
        let mut overrides = self.overrides.write().await;
        let mut caps = self.caps.write().await;
        overrides.remove(agent);
        caps.remove(agent);
    }

    /// Curation override: install a new ceiling for an agent. The override
    /// survives window refills until `clear_override` is called, which restores
    /// the agent's original ceiling. A second override replaces the first and
    /// still remembers the *original* (pre-override) ceiling for restore.
    pub async fn apply_override(&self, agent: WebID, ceiling: u32) {
        let mut overrides = self.overrides.write().await;
        let original = match overrides.get(&agent) {
            Some(rec) => rec.original_ceiling, // already overridden — keep the true original
            None => {
                let caps = self.caps.read().await;
                // An unknown agent has no registered ceiling. Its cap will be
                // auto-created at the override ceiling below, so the ceiling
                // to restore on clear is the auto-registration default — not
                // the override value itself.
                caps.get(&agent)
                    .map_or(DEFAULT_RUNAWAY_CALL_CEILING, |entry| entry.cap.ceiling())
            }
        };
        overrides.insert(
            agent,
            OverrideRecord {
                original_ceiling: original,
                override_ceiling: ceiling,
            },
        );
        let mut caps = self.caps.write().await;
        let now = Instant::now();
        if let Some(entry) = caps.get_mut(&agent) {
            entry.cap.set_ceiling(ceiling);
            entry.cap.reset();
            entry.reset_at = now + CALL_CAP_WINDOW;
            entry.arm_if_exhausted();
        } else {
            // The agent has no cap yet: create it at the override ceiling so
            // metered dispatch enforces the override immediately instead of
            // auto-registering at DEFAULT_RUNAWAY_CALL_CEILING.
            caps.insert(agent, ManagedCallCap::new(CallCap::new(ceiling), now));
        }
    }

    /// Remove a curation override, restoring the agent's original ceiling and
    /// resetting its remaining calls to that ceiling. Returns false when no
    /// override was installed.
    pub async fn clear_override(&self, agent: WebID) -> bool {
        let mut overrides = self.overrides.write().await;
        let removed = overrides.remove(&agent);
        if let Some(rec) = removed {
            let mut caps = self.caps.write().await;
            if let Some(entry) = caps.get_mut(&agent) {
                entry.cap.set_ceiling(rec.original_ceiling);
                entry.cap.reset();
                entry.reset_at = Instant::now() + CALL_CAP_WINDOW;
                entry.arm_if_exhausted();
            }
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests;
