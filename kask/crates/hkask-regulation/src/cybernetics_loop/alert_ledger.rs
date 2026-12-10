//! Per-condition pending-alert ledger — emission separated from retention.
//!
//! `route_action_as_alert` observes a persistent condition every regulation
//! cycle. Without a ledger, each cycle re-emitted the same Critical alert to
//! the live Curator channel (94 identical emissions per domain per 20
//! minutes, observed 2026-12-06). The ledger records one entry per active
//! condition and answers three questions per occurrence:
//!
//! * is this the condition's transition (first occurrence)?
//! * what occurrence number is this (for `RuntimeAlert::occurrence_count`)?
//! * is board delivery due (first attempt, bounded cadence retry, or
//!   repeat-comment coalescing on an already-confirmed card)?
//!
//! Retention (`board_confirmed` / `archive_persisted`) and live emission
//! (`live_emitted`) are tracked per condition, so a recurrence neither
//! re-emits nor re-persists. The ledger never suppresses the honest-failure
//! signal: the caller still evaluates "no board, no archive, no live" per
//! occurrence and logs `CRITICAL: Algedonic alert LOST`.

use std::collections::{HashMap, HashSet};

/// How many regulation cycles between board-delivery retries while a
/// condition is pending. The board is reached through the governed tool
/// channel; a wedged MCP plane must not be hammered every 13s cycle.
pub(crate) const BOARD_RETRY_INTERVAL_CYCLES: u64 = 5;

/// How many regulation cycles between repeat deliveries once a condition's
/// card is confirmed. The board coalesces repeats into at most one comment
/// per hour, so per-cycle delivery only buys a full board read; this cadence
/// matches the board's ~60s reconciliation interval.
pub(crate) const BOARD_REPEAT_INTERVAL_CYCLES: u64 = 5;

/// The per-occurrence decision the ledger hands the routing path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AlertOccurrence {
    /// First occurrence of a condition since it cleared (or since boot).
    pub(crate) is_transition: bool,
    /// 1-based occurrence count, carried by `RuntimeAlert::occurrence_count`.
    pub(crate) occurrence_count: u64,
    /// Whether the board should be called for this occurrence.
    pub(crate) board_due: bool,
}

/// How the board answered one delivery attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoardDelivery {
    /// The board confirmed durable retention. `repeat` is true when an
    /// existing open card received a repeat comment (`Confirmed(None)`).
    Confirmed { repeat: bool },
    /// The board was called but did not confirm (no sink, `Attempted`, or
    /// an error). The condition stays pending for a cadence retry.
    Unconfirmed,
    /// The board was not called this occurrence (cadence not due).
    NotAttempted,
}

/// A snapshot of one condition's ledger state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PendingAlertStatus {
    pub(crate) occurrence_count: u64,
    pub(crate) live_emitted: bool,
    pub(crate) board_confirmed: bool,
    pub(crate) board_pending: bool,
    pub(crate) archive_persisted: bool,
}

#[derive(Debug, Clone)]
struct PendingAlert {
    occurrence_count: u64,
    last_occurrence_cycle: u64,
    last_board_attempt_cycle: Option<u64>,
    live_emitted: bool,
    board_confirmed: bool,
    board_pending: bool,
    archive_persisted: bool,
}

impl PendingAlert {
    fn new(cycle: u64) -> Self {
        Self {
            occurrence_count: 1,
            last_occurrence_cycle: cycle,
            last_board_attempt_cycle: None,
            live_emitted: false,
            board_confirmed: false,
            board_pending: true,
            archive_persisted: false,
        }
    }

    fn status(&self) -> PendingAlertStatus {
        PendingAlertStatus {
            occurrence_count: self.occurrence_count,
            live_emitted: self.live_emitted,
            board_confirmed: self.board_confirmed,
            board_pending: self.board_pending,
            archive_persisted: self.archive_persisted,
        }
    }

    /// A pending condition retries on the bounded retry cadence; a confirmed
    /// one delivers on the repeat cadence so the board can coalesce the repeat
    /// as a comment on its open card without a full board read every cycle.
    fn board_due(&self, cycle: u64) -> bool {
        let interval = if self.board_pending {
            BOARD_RETRY_INTERVAL_CYCLES
        } else {
            BOARD_REPEAT_INTERVAL_CYCLES
        };
        match self.last_board_attempt_cycle {
            None => true,
            Some(last) => cycle.saturating_sub(last) >= interval,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct PendingAlertLedger {
    /// The current regulation cycle. Advanced at the END of `act`, so a
    /// condition routed from both `sense` and `act` in one tick is one
    /// occurrence, not two.
    cycle: u64,
    entries: HashMap<String, PendingAlert>,
}

impl PendingAlertLedger {
    /// Reconcile against the conditions the current cycle's actions carry.
    /// A condition that left the action set clears, so a later recurrence is
    /// a new transition (the 2026-09-28 clearing ruling). A condition routed
    /// outside the action set — an inference-resilience receipt escalated
    /// from `sense` — is retained for the cycle in which it was observed,
    /// so it is not mistaken for a fresh transition on the next tick.
    pub(crate) fn begin_cycle(&mut self, active_conditions: &HashSet<String>) {
        let cycle = self.cycle;
        self.entries.retain(|condition, entry| {
            active_conditions.contains(condition) || entry.last_occurrence_cycle == cycle
        });
    }

    /// Advance the cycle after `act` has routed its actions.
    pub(crate) fn end_cycle(&mut self) {
        self.cycle = self.cycle.wrapping_add(1);
    }

    /// Record one observation of `condition` and decide the occurrence.
    pub(crate) fn observe(&mut self, condition: &str) -> AlertOccurrence {
        let cycle = self.cycle;
        match self.entries.get_mut(condition) {
            Some(entry) => {
                if entry.last_occurrence_cycle != cycle {
                    entry.last_occurrence_cycle = cycle;
                    entry.occurrence_count = entry.occurrence_count.saturating_add(1);
                }
                let board_due = entry.board_due(cycle);
                if board_due {
                    entry.last_board_attempt_cycle = Some(cycle);
                }
                AlertOccurrence {
                    is_transition: false,
                    occurrence_count: entry.occurrence_count,
                    board_due,
                }
            }
            None => {
                let mut entry = PendingAlert::new(cycle);
                // The first attempt is always due.
                entry.last_board_attempt_cycle = Some(cycle);
                self.entries.insert(condition.to_string(), entry);
                AlertOccurrence {
                    is_transition: true,
                    occurrence_count: 1,
                    board_due: true,
                }
            }
        }
    }

    /// Record the board outcome for the current occurrence.
    pub(crate) fn record_board_outcome(&mut self, condition: &str, delivery: BoardDelivery) {
        let Some(entry) = self.entries.get_mut(condition) else {
            return;
        };
        match delivery {
            BoardDelivery::Confirmed { repeat: _ } => {
                entry.board_confirmed = true;
                entry.board_pending = false;
            }
            BoardDelivery::Unconfirmed => {
                entry.board_pending = true;
            }
            BoardDelivery::NotAttempted => {}
        }
    }

    /// Whether this occurrence should reach the live Curator channel. Only
    /// the transition emits; a recurrence is carried by `occurrence_count`.
    pub(crate) fn should_emit_live(&self, condition: &str, is_transition: bool) -> bool {
        if !is_transition {
            return false;
        }
        self.entries
            .get(condition)
            .is_some_and(|entry| !entry.live_emitted)
    }

    pub(crate) fn record_live_emission(&mut self, condition: &str, sent: bool) {
        if let Some(entry) = self.entries.get_mut(condition)
            && sent
        {
            entry.live_emitted = true;
        }
    }

    /// Whether the archive should retain this occurrence. Once per
    /// condition: board confirmation is retention; otherwise the archive is
    /// the fallback (including when the live channel never delivered).
    pub(crate) fn archive_due(&self, condition: &str) -> bool {
        self.entries.get(condition).is_some_and(|entry| {
            !entry.archive_persisted && (!entry.board_confirmed || !entry.live_emitted)
        })
    }

    pub(crate) fn record_archive_result(&mut self, condition: &str, persisted: bool) {
        if let Some(entry) = self.entries.get_mut(condition)
            && persisted
        {
            entry.archive_persisted = true;
        }
    }

    /// A new durable sink must be able to retain conditions that were
    /// archived under the old one — the re-arm `set_event_sink` performs.
    pub(crate) fn rearm_archive(&mut self) {
        for entry in self.entries.values_mut() {
            entry.archive_persisted = false;
        }
    }

    pub(crate) fn status(&self, condition: &str) -> Option<PendingAlertStatus> {
        self.entries.get(condition).map(PendingAlert::status)
    }

    #[cfg(test)]
    pub(crate) fn is_pending(&self, condition: &str) -> bool {
        self.entries
            .get(condition)
            .is_some_and(|entry| entry.board_pending)
    }

    #[cfg(test)]
    pub(crate) fn is_retained(&self, condition: &str) -> bool {
        self.entries
            .get(condition)
            .is_some_and(|entry| entry.board_confirmed || entry.archive_persisted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(conditions: &[&str]) -> HashSet<String> {
        conditions
            .iter()
            .map(|condition| (*condition).to_string())
            .collect()
    }

    #[test]
    fn first_occurrence_is_a_transition_and_the_board_is_due() {
        let mut ledger = PendingAlertLedger::default();
        let occurrence = ledger.observe("inference_model_unavailable");
        assert!(occurrence.is_transition);
        assert_eq!(occurrence.occurrence_count, 1);
        assert!(occurrence.board_due);
    }

    #[test]
    fn recurrence_counts_once_per_cycle_and_never_re_emits_live() {
        let mut ledger = PendingAlertLedger::default();
        let first = ledger.observe("circuit_breaker_open");
        assert!(ledger.should_emit_live("circuit_breaker_open", first.is_transition));
        ledger.record_live_emission("circuit_breaker_open", true);
        ledger.end_cycle();

        let second = ledger.observe("circuit_breaker_open");
        assert!(!second.is_transition);
        assert_eq!(second.occurrence_count, 2);
        assert!(!ledger.should_emit_live("circuit_breaker_open", second.is_transition));

        // A condition routed from both sense and act in one tick is one
        // occurrence, not two.
        let duplicate = ledger.observe("circuit_breaker_open");
        assert_eq!(duplicate.occurrence_count, 2);
    }

    #[test]
    fn board_retry_is_bounded_while_pending_and_clears_on_confirmation() {
        let mut ledger = PendingAlertLedger::default();
        let first = ledger.observe("variety_deficit_exceeded");
        assert!(first.board_due);
        ledger.record_board_outcome("variety_deficit_exceeded", BoardDelivery::Unconfirmed);

        for _ in 0..BOARD_RETRY_INTERVAL_CYCLES - 1 {
            ledger.end_cycle();
            let next = ledger.observe("variety_deficit_exceeded");
            assert!(!next.board_due, "retry must wait for the bounded cadence");
        }
        ledger.end_cycle();
        assert!(ledger.observe("variety_deficit_exceeded").board_due);

        ledger.record_board_outcome(
            "variety_deficit_exceeded",
            BoardDelivery::Confirmed { repeat: false },
        );
        ledger.end_cycle();
        let confirmed = ledger.observe("variety_deficit_exceeded");
        assert!(!ledger.is_pending("variety_deficit_exceeded"));
        assert!(
            !confirmed.board_due,
            "a confirmed condition waits for the repeat cadence instead of reading the board every cycle"
        );
    }

    #[test]
    fn confirmed_condition_delivers_repeats_on_the_repeat_cadence() {
        let mut ledger = PendingAlertLedger::default();
        let first = ledger.observe("condition");
        assert!(first.board_due);
        ledger.record_board_outcome("condition", BoardDelivery::Confirmed { repeat: false });

        // The delivery cycle's attempt is already recorded; the next repeat
        // waits for the full repeat interval.
        for _ in 0..BOARD_REPEAT_INTERVAL_CYCLES - 1 {
            ledger.end_cycle();
            assert!(
                !ledger.observe("condition").board_due,
                "repeat delivery must wait for the bounded cadence"
            );
        }
        ledger.end_cycle();
        assert!(
            ledger.observe("condition").board_due,
            "a confirmed condition still coalesces repeat comments on the card"
        );
    }

    #[test]
    fn archive_retention_is_once_per_condition_until_the_sink_rearms() {
        let mut ledger = PendingAlertLedger::default();
        ledger.observe("condition");
        assert!(ledger.archive_due("condition"));
        ledger.record_archive_result("condition", true);
        assert!(!ledger.archive_due("condition"));

        ledger.end_cycle();
        ledger.observe("condition");
        assert!(!ledger.archive_due("condition"));

        // `set_event_sink` re-arms retention against the new sink.
        ledger.rearm_archive();
        assert!(ledger.archive_due("condition"));
    }

    #[test]
    fn clearing_a_condition_makes_recurrence_a_new_transition() {
        let mut ledger = PendingAlertLedger::default();
        ledger.observe("condition");
        ledger.record_live_emission("condition", true);
        // The condition is absent from the next act's action set.
        ledger.end_cycle();
        ledger.begin_cycle(&active(&[]));
        ledger.end_cycle();

        let recurrence = ledger.observe("condition");
        assert!(recurrence.is_transition);
        assert_eq!(recurrence.occurrence_count, 1);
    }

    #[test]
    fn a_sense_routed_condition_survives_the_cycle_that_observed_it() {
        let mut ledger = PendingAlertLedger::default();
        // Sense routes a receipt before act reconciles an action list that
        // does not carry it (the snapshot can be healthy while the receipt
        // still requires escalation).
        let first = ledger.observe("circuit_breaker_open");
        ledger.begin_cycle(&active(&[]));
        ledger.end_cycle();
        assert!(
            ledger.status("circuit_breaker_open").is_some(),
            "a condition observed this cycle must not be cleared by act"
        );

        // Not re-observed next tick: it clears, and a later receipt is a new
        // transition.
        ledger.begin_cycle(&active(&[]));
        assert!(ledger.status("circuit_breaker_open").is_none());
        ledger.end_cycle();
        let recurrence = ledger.observe("circuit_breaker_open");
        assert!(recurrence.is_transition);
        assert_eq!(recurrence.occurrence_count, 1);
        assert!(first.is_transition);
    }

    #[test]
    fn board_confirmation_and_archive_retention_are_tracked_independently() {
        let mut ledger = PendingAlertLedger::default();
        ledger.observe("condition");
        ledger.record_archive_result("condition", true);
        assert!(ledger.is_retained("condition"));
        assert!(ledger.is_pending("condition"));

        ledger.record_board_outcome("condition", BoardDelivery::Confirmed { repeat: true });
        assert!(!ledger.is_pending("condition"));
        assert!(ledger.is_retained("condition"));
    }

    #[test]
    fn live_emission_is_suppressed_when_the_board_already_holds_the_card() {
        let mut ledger = PendingAlertLedger::default();
        ledger.observe("condition");
        ledger.record_live_emission("condition", false);
        ledger.record_board_outcome("condition", BoardDelivery::Confirmed { repeat: true });
        // The caller returns early on a repeat comment; no live emission.
        let status = ledger.status("condition").expect("pending entry");
        assert!(!status.live_emitted);
        assert!(status.board_confirmed);
    }
}
