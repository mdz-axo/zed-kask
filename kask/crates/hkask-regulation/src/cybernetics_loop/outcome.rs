//! Outcome ledger — the loop-owned record of retained interventions and
//! their observed terminal outcomes.
//!
//! F-04 made outcome coverage honest but inert: nothing recorded whether a
//! retained Escalate was ever verified. This ledger is the producer. It is
//! keyed by intervention id, dedupes open interventions by condition, and
//! transitions an intervention to a terminal outcome exactly once. The sink
//! supplies observations; the ledger alone mutates the counters.

use chrono::{DateTime, Utc};

use crate::algedonic::{
    ObservedOutcome, OpenConditionCard, OutcomeEvidence, OutcomeObservation, OutcomeProbe,
};

#[derive(Debug, Clone)]
struct OpenIntervention {
    id: u64,
    condition: String,
    card_task_id: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedOutcome {
    pub(crate) intervention_id: u64,
    pub(crate) condition: String,
    pub(crate) outcome: ObservedOutcome,
    pub(crate) evidence: OutcomeEvidence,
    pub(crate) resolved_at: DateTime<Utc>,
}

#[derive(Debug, Default)]
pub(crate) struct OutcomeLedger {
    next_id: u64,
    open: Vec<OpenIntervention>,
    verified_total: u64,
    failed_total: u64,
    unknown_total: u64,
    resolutions: Vec<ResolvedOutcome>,
}

impl OutcomeLedger {
    /// Ensure one open intervention for `condition`. Idempotent: a repeat
    /// disposition for an already-open condition only fills a missing card
    /// binding. Returns the new intervention id when one was created.
    pub(crate) fn ensure_pending(
        &mut self,
        condition: String,
        card_task_id: Option<String>,
        now: DateTime<Utc>,
    ) -> Option<u64> {
        if let Some(existing) = self
            .open
            .iter_mut()
            .find(|entry| entry.condition == condition)
        {
            if existing.card_task_id.is_none() {
                existing.card_task_id = card_task_id;
            }
            return None;
        }
        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        self.open.push(OpenIntervention {
            id,
            condition,
            card_task_id,
            created_at: now,
        });
        Some(id)
    }

    /// Adopt open condition cards as pending interventions. The first
    /// successful board reconcile after startup rehydrates the ledger from
    /// the review board's current open work. Idempotent per condition;
    /// Done cards are never supplied here, so cumulative counters stay
    /// process-lifetime.
    pub(crate) fn adopt_open_cards(
        &mut self,
        cards: &[OpenConditionCard],
        now: DateTime<Utc>,
    ) -> usize {
        let mut adopted = 0;
        for card in cards {
            if self
                .ensure_pending(card.condition.clone(), Some(card.task_id.clone()), now)
                .is_some()
            {
                adopted += 1;
            }
        }
        adopted
    }

    pub(crate) fn probes(&self) -> Vec<OutcomeProbe> {
        self.open
            .iter()
            .map(|entry| OutcomeProbe {
                intervention_id: entry.id,
                condition: entry.condition.clone(),
                card_task_id: entry.card_task_id.clone(),
                created_at: entry.created_at,
            })
            .collect()
    }

    /// Apply sink observations. Bindings fill a missing card id; terminal
    /// outcomes resolve an open intervention exactly once. Observations for
    /// unknown or already-resolved ids are ignored.
    pub(crate) fn apply(&mut self, observations: Vec<OutcomeObservation>, now: DateTime<Utc>) {
        for observation in observations {
            let OutcomeObservation {
                intervention_id,
                outcome,
                card_task_id,
                evidence,
            } = observation;
            let Some(index) = self
                .open
                .iter()
                .position(|entry| entry.id == intervention_id)
            else {
                continue;
            };
            if let Some(card_task_id) = card_task_id
                && self.open[index].card_task_id.is_none()
            {
                self.open[index].card_task_id = Some(card_task_id);
            }
            let Some(outcome) = outcome else {
                continue;
            };
            let entry = self.open.remove(index);
            match outcome {
                ObservedOutcome::Verified => {
                    self.verified_total = self.verified_total.saturating_add(1);
                }
                ObservedOutcome::Failed => {
                    self.failed_total = self.failed_total.saturating_add(1);
                }
                ObservedOutcome::Unknown => {
                    self.unknown_total = self.unknown_total.saturating_add(1);
                }
            }
            self.resolutions.push(ResolvedOutcome {
                intervention_id: entry.id,
                condition: entry.condition,
                outcome,
                evidence,
                resolved_at: now,
            });
        }
    }

    pub(crate) fn drain_resolutions(&mut self) -> Vec<ResolvedOutcome> {
        std::mem::take(&mut self.resolutions)
    }

    pub(crate) fn pending(&self) -> u64 {
        self.open.len() as u64
    }

    pub(crate) fn verified(&self) -> u64 {
        self.verified_total
    }

    pub(crate) fn failed(&self) -> u64 {
        self.failed_total
    }

    pub(crate) fn unknown(&self) -> u64 {
        self.unknown_total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence() -> OutcomeEvidence {
        OutcomeEvidence {
            source: "test".to_string(),
            card_task_id: Some("card-1".to_string()),
            card_status: Some("done".to_string()),
            observed_at: Utc::now(),
            detail: "test evidence".to_string(),
        }
    }

    fn observation(id: u64, outcome: Option<ObservedOutcome>) -> OutcomeObservation {
        OutcomeObservation {
            intervention_id: id,
            outcome,
            card_task_id: Some("card-1".to_string()),
            evidence: evidence(),
        }
    }

    #[test]
    fn ensure_pending_is_idempotent_per_condition() {
        let mut ledger = OutcomeLedger::default();
        let now = Utc::now();
        assert_eq!(ledger.ensure_pending("cond".into(), None, now), Some(1));
        assert_eq!(ledger.ensure_pending("cond".into(), None, now), None);
        assert_eq!(ledger.pending(), 1);
        assert_eq!(ledger.ensure_pending("other".into(), None, now), Some(2));
        assert_eq!(ledger.pending(), 2);
    }

    #[test]
    fn verified_resolution_decrements_pending_exactly_once() {
        let mut ledger = OutcomeLedger::default();
        let now = Utc::now();
        ledger.ensure_pending("cond".into(), None, now);
        ledger.apply(vec![observation(1, Some(ObservedOutcome::Verified))], now);
        assert_eq!(ledger.pending(), 0);
        assert_eq!(ledger.verified(), 1);
        assert_eq!(ledger.drain_resolutions().len(), 1);

        // Replay of the same observation is ignored: no double count.
        ledger.apply(vec![observation(1, Some(ObservedOutcome::Verified))], now);
        assert_eq!(ledger.verified(), 1);
        assert_eq!(ledger.pending(), 0);
        assert!(ledger.drain_resolutions().is_empty());
    }

    #[test]
    fn bind_only_observation_does_not_resolve() {
        let mut ledger = OutcomeLedger::default();
        let now = Utc::now();
        ledger.ensure_pending("cond".into(), None, now);
        ledger.apply(vec![observation(1, None)], now);
        assert_eq!(ledger.pending(), 1);
        assert_eq!(ledger.verified(), 0);
        assert_eq!(ledger.probes()[0].card_task_id.as_deref(), Some("card-1"));
    }

    #[test]
    fn unknown_resolution_is_terminal_and_separate() {
        let mut ledger = OutcomeLedger::default();
        let now = Utc::now();
        ledger.ensure_pending("cond".into(), Some("card-1".into()), now);
        ledger.apply(vec![observation(1, Some(ObservedOutcome::Unknown))], now);
        assert_eq!(ledger.pending(), 0);
        assert_eq!(ledger.unknown(), 1);
        assert_eq!(ledger.verified(), 0);
        assert_eq!(ledger.failed(), 0);
    }

    #[test]
    fn adopt_open_cards_binds_once_and_leaves_terminal_counters_alone() {
        let mut ledger = OutcomeLedger::default();
        let now = Utc::now();
        let cards = vec![
            OpenConditionCard {
                condition: "memory_store_growth".into(),
                task_id: "card-1".into(),
                status: "ready".into(),
            },
            OpenConditionCard {
                condition: "memory_store_growth".into(),
                task_id: "card-1".into(),
                status: "in_progress".into(),
            },
            OpenConditionCard {
                condition: "tool_reliability_degraded".into(),
                task_id: "card-2".into(),
                status: "review".into(),
            },
        ];

        assert_eq!(ledger.adopt_open_cards(&cards, now), 2);
        assert_eq!(ledger.adopt_open_cards(&cards, now), 0);
        assert_eq!(ledger.pending(), 2);
        assert_eq!(ledger.verified(), 0);
        assert_eq!(ledger.failed(), 0);
        assert_eq!(ledger.unknown(), 0);
        let probes = ledger.probes();
        assert!(probes.iter().all(|probe| probe.card_task_id.is_some()));

        // Adoption fills a missing card binding without duplicating the
        // open condition, and never creates a second obligation.
        let mut ledger = OutcomeLedger::default();
        ledger.ensure_pending("cond".into(), None, now);
        let cards = vec![OpenConditionCard {
            condition: "cond".into(),
            task_id: "card-3".into(),
            status: "backlog".into(),
        }];
        assert_eq!(ledger.adopt_open_cards(&cards, now), 0);
        assert_eq!(ledger.pending(), 1);
        assert_eq!(ledger.probes()[0].card_task_id.as_deref(), Some("card-3"));
    }
}
