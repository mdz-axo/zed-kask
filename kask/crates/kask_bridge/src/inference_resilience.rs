//! Fast, local inference resilience at the dispatch enforcement boundary.
//!
//! The circuit is deliberately a pure state machine. `LanguageModelInferencePort`
//! supplies wall-clock instants and owns synchronization, while tests can advance
//! time deterministically without sleeping.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Maximum number of unobserved inference events retained in memory. Overflow
/// is reported as an explicit lost-id interval; it is never silently skipped.
const MAX_PENDING_INFERENCE_EVENTS: usize = 256;

/// Fail-closed deadline when a configured `open_duration` cannot be added to
/// the current instant (an out-of-range setting). Matches the settings default
/// so a bad value degrades to normal circuit behavior, never a panic.
const FALLBACK_OPEN_DURATION: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InferenceResilienceConfig {
    pub transient_failure_threshold: u32,
    pub open_duration: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CircuitState {
    Closed,
    Open { until: Instant },
    HalfOpen { probe_in_flight: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CircuitAdmission {
    Admitted { probe: bool },
    Rejected { retry_after: Duration },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CircuitTransition {
    Opened,
    HalfOpened,
    Closed,
    Reopened,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InferenceInterventionReceipt {
    pub id: u64,
    pub transition: CircuitTransition,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
}

pub(crate) struct InferenceCircuitObservation {
    pub state: CircuitState,
    pub receipts: Vec<InferenceInterventionReceipt>,
    pub permanent_failures: Vec<hkask_regulation::InferencePermanentFailureReceipt>,
    pub gap: Option<hkask_regulation::InferenceObservationGap>,
    pub next_cursor: u64,
}

#[derive(Debug, Clone)]
enum PendingInferenceEvent {
    Intervention(InferenceInterventionReceipt),
    PermanentFailure(hkask_regulation::InferencePermanentFailureReceipt),
}

impl PendingInferenceEvent {
    fn id(&self) -> u64 {
        match self {
            Self::Intervention(receipt) => receipt.id,
            Self::PermanentFailure(receipt) => receipt.id,
        }
    }
}

pub(crate) struct InferenceCircuit {
    config: InferenceResilienceConfig,
    state: CircuitState,
    consecutive_transient_failures: u32,
    next_event_id: u64,
    events: VecDeque<PendingInferenceEvent>,
    dropped_event_range: Option<(u64, u64)>,
}

/// A non-destructive read of circuit state. Unlike `observe_since`, this
/// never trims receipt history, so a forecast snapshot cannot consume
/// receipts before the resilience loop reads them.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InferenceCircuitSnapshot {
    pub state: CircuitState,
}

impl InferenceCircuit {
    pub(crate) fn snapshot(&self) -> InferenceCircuitSnapshot {
        InferenceCircuitSnapshot { state: self.state }
    }

    pub(crate) fn new(mut config: InferenceResilienceConfig) -> Self {
        config.transient_failure_threshold = config.transient_failure_threshold.max(1);
        Self {
            config,
            state: CircuitState::Closed,
            consecutive_transient_failures: 0,
            next_event_id: 1,
            events: VecDeque::new(),
            dropped_event_range: None,
        }
    }

    /// expect: "A transient inference storm stops new work before it amplifies the outage"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: `now` is the dispatch layer's monotonic clock reading
    /// post: closed circuits admit; open circuits reject until cooldown; half-open admits one probe
    /// [P2] Constraining: Affirmative Consent — only bounded non-spending safety control is automatic
    pub(crate) fn admit_at(&mut self, now: Instant) -> CircuitAdmission {
        match self.state {
            CircuitState::Closed => CircuitAdmission::Admitted { probe: false },
            CircuitState::Open { until } if now < until => CircuitAdmission::Rejected {
                retry_after: until.saturating_duration_since(now),
            },
            CircuitState::Open { .. } => {
                self.state = CircuitState::HalfOpen {
                    probe_in_flight: true,
                };
                self.push_receipt(CircuitTransition::HalfOpened);
                CircuitAdmission::Admitted { probe: true }
            }
            CircuitState::HalfOpen {
                probe_in_flight: false,
            } => {
                self.state = CircuitState::HalfOpen {
                    probe_in_flight: true,
                };
                CircuitAdmission::Admitted { probe: true }
            }
            CircuitState::HalfOpen {
                probe_in_flight: true,
            } => CircuitAdmission::Rejected {
                retry_after: self.config.open_duration,
            },
        }
    }

    pub(crate) fn record_transient_failure_at(&mut self, now: Instant) {
        match self.state {
            CircuitState::Closed => {
                self.consecutive_transient_failures =
                    self.consecutive_transient_failures.saturating_add(1);
                if self.consecutive_transient_failures >= self.config.transient_failure_threshold {
                    self.state = CircuitState::Open {
                        until: self.open_until(now),
                    };
                    self.consecutive_transient_failures = 0;
                    self.push_receipt(CircuitTransition::Opened);
                }
            }
            CircuitState::HalfOpen { .. } => {
                self.state = CircuitState::Open {
                    until: self.open_until(now),
                };
                self.push_receipt(CircuitTransition::Reopened);
            }
            CircuitState::Open { .. } => {}
        }
    }

    /// The instant a newly opened circuit admits a probe again. Total for any
    /// configured duration: an out-of-range value falls back to the default
    /// deadline instead of panicking the inference completion path.
    fn open_until(&self, now: Instant) -> Instant {
        now.checked_add(self.config.open_duration)
            .unwrap_or(now + FALLBACK_OPEN_DURATION)
    }

    pub(crate) fn record_success(&mut self) {
        self.consecutive_transient_failures = 0;
        if matches!(self.state, CircuitState::HalfOpen { .. }) {
            self.state = CircuitState::Closed;
            self.push_receipt(CircuitTransition::Closed);
        }
    }

    pub(crate) fn cancel_probe(&mut self) {
        if matches!(
            self.state,
            CircuitState::HalfOpen {
                probe_in_flight: true
            }
        ) {
            self.state = CircuitState::HalfOpen {
                probe_in_flight: false,
            };
        }
    }

    /// Return one cursor-consistent view of circuit state and all receipt kinds.
    ///
    /// Both histories share `next_event_id`, so reading them under different lock
    /// acquisitions can advance past an event inserted between those reads.
    pub(crate) fn observe_since(&mut self, cursor: u64) -> InferenceCircuitObservation {
        while self
            .events
            .front()
            .is_some_and(|event| event.id() <= cursor)
        {
            self.events.pop_front();
        }

        let gap = if cursor == u64::MAX {
            None
        } else {
            self.dropped_event_range.and_then(|(first, last)| {
                let first_lost_id = first.max(cursor + 1);
                (first_lost_id <= last).then_some(hkask_regulation::InferenceObservationGap {
                    first_lost_id,
                    last_lost_id: last,
                })
            })
        };
        if self
            .dropped_event_range
            .is_some_and(|(_, last)| last <= cursor)
        {
            self.dropped_event_range = None;
        }

        let mut receipts = Vec::new();
        let mut permanent_failures = Vec::new();
        let mut next_cursor = cursor;
        for event in &self.events {
            next_cursor = next_cursor.max(event.id());
            match event {
                PendingInferenceEvent::Intervention(receipt) => receipts.push(receipt.clone()),
                PendingInferenceEvent::PermanentFailure(receipt) => {
                    permanent_failures.push(receipt.clone());
                }
            }
        }
        if let Some(gap) = gap {
            next_cursor = next_cursor.max(gap.last_lost_id);
        }

        InferenceCircuitObservation {
            state: self.state,
            receipts,
            permanent_failures,
            gap,
            next_cursor,
        }
    }

    pub(crate) fn record_permanent_failure(
        &mut self,
        kind: hkask_regulation::InferencePermanentFailureKind,
        detail: String,
    ) {
        let id = self.next_event_id;
        self.next_event_id = self.next_event_id.saturating_add(1);
        self.push_event(PendingInferenceEvent::PermanentFailure(
            hkask_regulation::InferencePermanentFailureReceipt {
                id,
                kind,
                detail,
                occurred_at: chrono::Utc::now(),
            },
        ));
    }

    fn push_receipt(&mut self, transition: CircuitTransition) {
        let id = self.next_event_id;
        self.next_event_id = self.next_event_id.saturating_add(1);
        self.push_event(PendingInferenceEvent::Intervention(
            InferenceInterventionReceipt {
                id,
                transition,
                occurred_at: chrono::Utc::now(),
            },
        ));
    }

    fn push_event(&mut self, event: PendingInferenceEvent) {
        while self.events.len() >= MAX_PENDING_INFERENCE_EVENTS {
            let Some(dropped) = self.events.pop_front() else {
                break;
            };
            let dropped_id = dropped.id();
            self.dropped_event_range = Some(match self.dropped_event_range {
                Some((first, last)) => (first, last.max(dropped_id)),
                None => (dropped_id, dropped_id),
            });
        }
        self.events.push_back(event);
    }
}

#[derive(Clone)]
pub(crate) struct InferenceResilience {
    circuit: Arc<Mutex<InferenceCircuit>>,
}

impl InferenceResilience {
    pub(crate) fn new(config: InferenceResilienceConfig) -> Self {
        Self {
            circuit: Arc::new(Mutex::new(InferenceCircuit::new(config))),
        }
    }

    pub(crate) fn admit(&self) -> Result<InferenceCircuitPermit, Duration> {
        match self.lock().admit_at(Instant::now()) {
            CircuitAdmission::Admitted { probe } => Ok(InferenceCircuitPermit {
                resilience: self.clone(),
                probe,
                completed: false,
            }),
            CircuitAdmission::Rejected { retry_after } => Err(retry_after),
        }
    }

    pub(crate) fn observe_since(&self, cursor: u64) -> InferenceCircuitObservation {
        self.lock().observe_since(cursor)
    }

    pub(crate) fn snapshot(&self) -> InferenceCircuitSnapshot {
        self.lock().snapshot()
    }

    fn lock(&self) -> MutexGuard<'_, InferenceCircuit> {
        self.circuit.lock().unwrap_or_else(|error| {
            tracing::warn!(
                target: "hkask.inference",
                "inference resilience mutex poisoned — recovering via into_inner"
            );
            error.into_inner()
        })
    }
}

pub(crate) struct InferenceCircuitPermit {
    resilience: InferenceResilience,
    probe: bool,
    completed: bool,
}

impl InferenceCircuitPermit {
    pub(crate) fn complete(
        mut self,
        succeeded: bool,
        transient_failure: bool,
        permanent_failure: Option<(hkask_regulation::InferencePermanentFailureKind, String)>,
    ) {
        {
            let mut circuit = self.resilience.lock();
            if let Some((kind, detail)) = permanent_failure {
                circuit.record_permanent_failure(kind, detail);
            }
            if succeeded {
                circuit.record_success();
            } else if transient_failure {
                circuit.record_transient_failure_at(Instant::now());
            } else if self.probe {
                circuit.cancel_probe();
            }
        }
        self.completed = true;
    }
}

impl Drop for InferenceCircuitPermit {
    fn drop(&mut self) {
        if self.probe && !self.completed {
            self.resilience.lock().cancel_probe();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CircuitAdmission, CircuitState, FALLBACK_OPEN_DURATION, InferenceCircuit,
        InferenceResilienceConfig,
    };
    use std::time::{Duration, Instant};

    /// expect: "A transient inference storm stops new work before it amplifies the outage"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: the circuit is closed and the configured transient-failure threshold is reached
    /// post: the circuit is open, admission is rejected, and one intervention receipt exists
    /// [P2] Constraining: Affirmative Consent — only bounded non-spending safety control is automatic
    #[test]
    fn transient_failure_threshold_opens_circuit_and_rejects_admission() {
        let start = Instant::now();
        let mut circuit = InferenceCircuit::new(InferenceResilienceConfig {
            transient_failure_threshold: 3,
            open_duration: Duration::from_secs(30),
        });

        for offset in 0..3 {
            circuit.record_transient_failure_at(start + Duration::from_secs(offset));
        }

        assert!(matches!(
            circuit.observe_since(0).state,
            CircuitState::Open { .. }
        ));
        assert!(matches!(
            circuit.admit_at(start + Duration::from_secs(3)),
            CircuitAdmission::Rejected { .. }
        ));
        assert_eq!(circuit.observe_since(0).receipts.len(), 1);
    }

    /// An out-of-range configured duration must not panic the inference
    /// completion path: the circuit opens fail-closed on the fallback
    /// deadline and admits one probe after it.
    #[test]
    fn out_of_range_open_duration_opens_on_the_fallback_deadline() {
        let start = Instant::now();
        let mut circuit = InferenceCircuit::new(InferenceResilienceConfig {
            transient_failure_threshold: 1,
            open_duration: Duration::from_secs(u64::MAX),
        });
        circuit.record_transient_failure_at(start);
        assert_eq!(
            circuit.state,
            CircuitState::Open {
                until: start + FALLBACK_OPEN_DURATION
            }
        );
        assert!(matches!(
            circuit.admit_at(start),
            CircuitAdmission::Rejected { .. }
        ));
        assert_eq!(
            circuit.admit_at(start + FALLBACK_OPEN_DURATION),
            CircuitAdmission::Admitted { probe: true }
        );
    }

    /// expect: "Transition and permanent-failure receipts share one lossless observation cursor"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: both receipt kinds were recorded under one monotonically increasing event sequence
    /// post: one observation returns both kinds and advances to their maximum id without skipping either
    #[test]
    fn snapshot_does_not_trim_receipt_history() {
        let mut circuit = InferenceCircuit::new(InferenceResilienceConfig {
            transient_failure_threshold: 1,
            open_duration: Duration::from_secs(30),
        });
        circuit.record_transient_failure_at(Instant::now());
        assert_eq!(circuit.events.len(), 1, "fixture: one receipt");

        let _ = circuit.snapshot();
        let observation = circuit.observe_since(0);
        assert_eq!(
            observation.receipts.len(),
            1,
            "a forecast snapshot must not consume resilience receipts"
        );
    }

    #[test]
    fn observation_reconciles_both_receipt_kinds_under_one_cursor() {
        let start = Instant::now();
        let mut circuit = InferenceCircuit::new(InferenceResilienceConfig {
            transient_failure_threshold: 1,
            open_duration: Duration::from_secs(30),
        });
        circuit.record_transient_failure_at(start);
        circuit.record_permanent_failure(
            hkask_regulation::InferencePermanentFailureKind::Authorization,
            "missing key".to_string(),
        );

        let observation = circuit.observe_since(0);

        assert_eq!(
            observation.state,
            CircuitState::Open {
                until: start + Duration::from_secs(30)
            }
        );
        assert_eq!(observation.receipts.len(), 1);
        assert_eq!(observation.permanent_failures.len(), 1);
        assert_eq!(observation.next_cursor, 2);
        let acknowledged = circuit.observe_since(observation.next_cursor);
        assert!(acknowledged.receipts.is_empty());
        assert!(acknowledged.permanent_failures.is_empty());
    }

    /// expect: "Inference recovery is probed once and returns the circuit to normal service"
    /// [P9] Motivating: Homeostatic Self-Regulation
    /// pre: an open circuit's cooldown has elapsed
    /// post: one half-open probe is admitted, concurrent probes are rejected, and success closes
    #[test]
    fn half_open_admits_one_probe_and_success_closes_circuit() {
        let start = Instant::now();
        let mut circuit = InferenceCircuit::new(InferenceResilienceConfig {
            transient_failure_threshold: 1,
            open_duration: Duration::from_secs(10),
        });
        circuit.record_transient_failure_at(start);

        assert_eq!(
            circuit.admit_at(start + Duration::from_secs(10)),
            CircuitAdmission::Admitted { probe: true }
        );
        assert!(matches!(
            circuit.admit_at(start + Duration::from_secs(10)),
            CircuitAdmission::Rejected { .. }
        ));

        circuit.record_success();

        assert_eq!(circuit.observe_since(0).state, CircuitState::Closed);
        let transitions: Vec<_> = circuit
            .observe_since(0)
            .receipts
            .into_iter()
            .map(|receipt| receipt.transition)
            .collect();
        assert_eq!(
            transitions,
            vec![
                super::CircuitTransition::Opened,
                super::CircuitTransition::HalfOpened,
                super::CircuitTransition::Closed,
            ]
        );
    }
}
