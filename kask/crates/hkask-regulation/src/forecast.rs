//! Advisory inference-health forecast — a sensor, never an actuator.
//!
//! The forecaster consumes coherent `InferenceSnapshot`s through a
//! cursor-isolated port and emits an advisory `Signal`. It never opens or
//! closes a circuit, never calls `InferenceResilienceSource::observe_since`,
//! and never claims a causal effect on failed calls. Its first evaluation is
//! calibration-only: the probability fields are forecast scores until a
//! shadow calibration study supports them.

use std::collections::VecDeque;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};

use crate::inference_resilience::{InferenceObservationError, InferenceSnapshot};
use crate::loops::{LoopId, NoDataReason, Signal, SignalMetric};
use crate::sensor_provider::{Sensor, SensorOutcome};

/// Provisional forecaster defaults. They are configuration choices, not
/// calibrated constants.
pub(crate) const DEFAULT_ALPHA: f64 = 0.3;
pub(crate) const DEFAULT_MIN_SAMPLES: u64 = 5;
pub const DEFAULT_HORIZON_SECS: u64 = 60;

/// Bound on the trailing event history. The default 60 s horizon at the 10 s
/// cybernetics tick needs about six entries; the cap only guards a
/// pathologically large configured horizon.
const MAX_EVENT_HISTORY: usize = 4096;

/// The E4 timeout event, detected at `current`: the trailing-window timeout
/// count strictly increased between adjacent snapshots. This is the single
/// event definition shared by the forecaster and the shadow outcome runner, so
/// the forecast target and the scored outcome cannot drift apart.
#[must_use]
pub fn timeout_event(previous: &InferenceSnapshot, current: &InferenceSnapshot) -> bool {
    current.recent_timeout_count > previous.recent_timeout_count
}

/// The E4 saturation event, detected at `snapshot`: in-flight calls reached
/// the configured concurrency bound. Shared with the shadow outcome runner.
#[must_use]
pub fn saturation_event(snapshot: &InferenceSnapshot) -> bool {
    snapshot.max_concurrency > 0 && snapshot.in_flight >= snapshot.max_concurrency
}

/// Provenance for a forecast: the sample state behind the scores.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForecastBasis {
    pub sample_count: u64,
    /// EWMA-smoothed frequency of the timeout horizon event.
    pub timeout_event_ewma: f64,
    /// EWMA-smoothed frequency of the saturation horizon event.
    pub saturation_event_ewma: f64,
    /// Latest raw trailing-300s timeout count. Diagnostic, not a probability.
    pub timeout_level: f64,
    /// Latest raw in-flight/max-concurrency ratio. Diagnostic, not a probability.
    pub saturation_utilization: f64,
    /// False until a shadow calibration study supports the probability fields.
    pub calibrated: bool,
}

/// One advisory forecast. `timeout_probability` and `saturation_probability`
/// are scores in `[0,1]` until `basis.calibrated` is true.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InferenceHealthForecast {
    pub horizon_secs: u64,
    pub timeout_probability: f64,
    pub saturation_probability: f64,
    pub confidence: f64,
    pub basis: ForecastBasis,
}

/// Cursor-isolated snapshot port. Implementations must not consume or trim
/// the resilience receipt history.
#[async_trait::async_trait]
pub trait InferenceSnapshotSource: Send + Sync {
    async fn snapshot(&self) -> Result<InferenceSnapshot, InferenceObservationError>;
}

/// Deterministic EWMA forecaster over the E4 event definitions. No ML, no
/// causal claim. The probability readout is the smoothed frequency of the
/// horizon-level event, not a clamped telemetry level.
#[derive(Debug, Clone)]
pub struct EwmaForecaster {
    alpha: f64,
    min_samples: u64,
    horizon_secs: u64,
    sample_count: u64,
    timeout_event_ewma: f64,
    saturation_event_ewma: f64,
    timeout_variance: f64,
    saturation_variance: f64,
    last_observed_at: Option<DateTime<Utc>>,
    previous_snapshot: Option<InferenceSnapshot>,
    /// Event detections at prior snapshots, oldest first, over the trailing
    /// window `(t - horizon, t)`.
    event_history: VecDeque<(DateTime<Utc>, bool, bool)>,
}

impl EwmaForecaster {
    pub fn new(alpha: f64, min_samples: u64, horizon_secs: u64) -> Self {
        Self {
            alpha: alpha.clamp(0.0, 1.0),
            min_samples: min_samples.max(1),
            horizon_secs,
            sample_count: 0,
            timeout_event_ewma: 0.0,
            saturation_event_ewma: 0.0,
            timeout_variance: 0.0,
            saturation_variance: 0.0,
            last_observed_at: None,
            previous_snapshot: None,
            event_history: VecDeque::new(),
        }
    }

    /// Observe one snapshot. Returns `None` before `min_samples` or when the
    /// snapshot is older than the last observation (out-of-order input is
    /// ignored deterministically, never allowed to rewrite the EWMA).
    pub fn observe(&mut self, snapshot: &InferenceSnapshot) -> Option<InferenceHealthForecast> {
        if self
            .last_observed_at
            .is_some_and(|last| snapshot.observed_at < last)
        {
            return None;
        }
        self.last_observed_at = Some(snapshot.observed_at);

        // Predict from the trailing window `(t - horizon, t)`: events
        // detected at prior snapshots only, so the forecast never uses the
        // current instant that the outcome window `(t, t + horizon]` excludes.
        let horizon = chrono::Duration::from_std(std::time::Duration::from_secs(self.horizon_secs))
            .unwrap_or_else(|_| chrono::Duration::zero());
        let window_start = snapshot.observed_at - horizon;
        while self
            .event_history
            .front()
            .is_some_and(|(at, _, _)| *at <= window_start)
        {
            self.event_history.pop_front();
        }
        let timeout_sample = if self.event_history.iter().any(|(_, timeout, _)| *timeout) {
            1.0
        } else {
            0.0
        };
        let saturation_sample = if self
            .event_history
            .iter()
            .any(|(_, _, saturation)| *saturation)
        {
            1.0
        } else {
            0.0
        };

        // Detect the current events for future forecasts, then append.
        let timeout_now = self
            .previous_snapshot
            .as_ref()
            .is_some_and(|previous| timeout_event(previous, snapshot));
        let saturation_now = saturation_event(snapshot);
        self.previous_snapshot = Some(snapshot.clone());
        self.event_history
            .push_back((snapshot.observed_at, timeout_now, saturation_now));
        while self.event_history.len() > MAX_EVENT_HISTORY {
            self.event_history.pop_front();
        }

        let timeout_level = snapshot.recent_timeout_count as f64;
        let saturation_utilization = if snapshot.max_concurrency == 0 {
            0.0
        } else {
            snapshot.in_flight as f64 / snapshot.max_concurrency as f64
        };

        self.sample_count = self.sample_count.saturating_add(1);
        if self.sample_count == 1 {
            self.timeout_event_ewma = timeout_sample;
            self.saturation_event_ewma = saturation_sample;
        } else {
            let timeout_delta = timeout_sample - self.timeout_event_ewma;
            self.timeout_event_ewma += self.alpha * timeout_delta;
            self.timeout_variance = (1.0 - self.alpha)
                * (self.timeout_variance + self.alpha * timeout_delta * timeout_delta);

            let saturation_delta = saturation_sample - self.saturation_event_ewma;
            self.saturation_event_ewma += self.alpha * saturation_delta;
            self.saturation_variance = (1.0 - self.alpha)
                * (self.saturation_variance + self.alpha * saturation_delta * saturation_delta);
        }

        if self.sample_count < self.min_samples {
            return None;
        }

        let sample_factor =
            (self.sample_count as f64 / (self.sample_count as f64 + 10.0)).clamp(0.0, 1.0);
        let variance = ((self.timeout_variance + self.saturation_variance) / 2.0).clamp(0.0, 1.0);
        let confidence = (sample_factor * (1.0 - variance)).clamp(0.0, 1.0);

        Some(InferenceHealthForecast {
            horizon_secs: self.horizon_secs,
            timeout_probability: self.timeout_event_ewma.clamp(0.0, 1.0),
            saturation_probability: self.saturation_event_ewma.clamp(0.0, 1.0),
            confidence,
            basis: ForecastBasis {
                sample_count: self.sample_count,
                timeout_event_ewma: self.timeout_event_ewma,
                saturation_event_ewma: self.saturation_event_ewma,
                timeout_level,
                saturation_utilization,
                calibrated: false,
            },
        })
    }
}

/// The advisory sensor. It writes the latest forecast to a shared readback
/// slot and emits one Notify-only signal whose value is the worse of the two
/// forecast scores.
pub(crate) struct InferenceForecastSensor {
    source: Arc<dyn InferenceSnapshotSource>,
    forecaster: Mutex<EwmaForecaster>,
    latest: Arc<RwLock<Option<InferenceHealthForecast>>>,
    threshold: f64,
}

impl InferenceForecastSensor {
    pub(crate) fn new(
        source: Arc<dyn InferenceSnapshotSource>,
        forecaster: EwmaForecaster,
        latest: Arc<RwLock<Option<InferenceHealthForecast>>>,
        threshold: f64,
    ) -> Self {
        Self {
            source,
            forecaster: Mutex::new(forecaster),
            latest,
            threshold,
        }
    }
}

#[async_trait::async_trait]
impl Sensor for InferenceForecastSensor {
    async fn observe(&self) -> SensorOutcome {
        let snapshot = match self.source.snapshot().await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                tracing::warn!(
                    target: "reg.inference",
                    %error,
                    "inference-health forecast snapshot failed"
                );
                return SensorOutcome::Unavailable;
            }
        };
        let Some(forecast) = self.forecaster.lock().observe(&snapshot) else {
            // `observe` returns `None` before `min_samples` and for an ignored
            // out-of-order snapshot; it cannot separate the two, so the reason
            // states only that no observation was available.
            return SensorOutcome::NoData(NoDataReason::NoObservationsAvailable);
        };
        let value = forecast
            .timeout_probability
            .max(forecast.saturation_probability);
        *self.latest.write() = Some(forecast);
        SensorOutcome::Signal(Signal::new(
            LoopId::Cybernetics, // backfilled by SensorBus::sense_all
            SignalMetric::InferenceHealthForecast,
            value,
            self.threshold,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inference_resilience::InferenceCircuitState;

    fn snapshot(at_secs: i64, timeouts: u64, in_flight: usize, max: usize) -> InferenceSnapshot {
        InferenceSnapshot {
            observed_at: DateTime::<Utc>::from_timestamp(at_secs, 0).expect("timestamp"),
            in_flight,
            max_concurrency: max,
            recent_timeout_count: timeouts,
            circuit_state: InferenceCircuitState::Closed,
        }
    }

    #[test]
    fn no_forecast_before_min_samples() {
        let mut forecaster = EwmaForecaster::new(0.5, 3, 60);
        assert!(forecaster.observe(&snapshot(1, 0, 0, 10)).is_none());
        assert!(forecaster.observe(&snapshot(2, 0, 0, 10)).is_none());
        let forecast = forecaster
            .observe(&snapshot(3, 0, 0, 10))
            .expect("third sample forecasts");
        assert_eq!(forecast.basis.sample_count, 3);
        assert!(!forecast.basis.calibrated);
        assert_eq!(forecast.horizon_secs, 60);
        assert_eq!(forecast.timeout_probability, 0.0);
        assert_eq!(forecast.saturation_probability, 0.0);
    }

    #[test]
    fn event_predicates_match_the_outcome_definitions() {
        let previous = snapshot(1, 2, 5, 10);
        assert!(timeout_event(&previous, &snapshot(2, 3, 5, 10)));
        assert!(!timeout_event(&previous, &snapshot(2, 2, 5, 10)));
        assert!(!timeout_event(&previous, &snapshot(2, 1, 5, 10)));

        assert!(saturation_event(&snapshot(1, 0, 10, 10)));
        assert!(!saturation_event(&snapshot(1, 0, 9, 10)));
        assert!(!saturation_event(&snapshot(1, 0, 0, 0)));
    }

    #[test]
    fn forecaster_predicts_the_horizon_event_not_the_level() {
        // alpha = 1 makes the EWMA equal the latest horizon-event indicator.
        let mut forecaster = EwmaForecaster::new(1.0, 1, 60);

        // t=0: no prior events; the current saturation is detected for future
        // forecasts but is not part of the (t-60, t) trailing window.
        let first = forecaster
            .observe(&snapshot(0, 0, 10, 10))
            .expect("forecast");
        assert_eq!(first.timeout_probability, 0.0);
        assert_eq!(first.saturation_probability, 0.0);
        assert_eq!(first.basis.saturation_utilization, 1.0);

        // t=10: the trailing window now contains the t=0 saturation event.
        let second = forecaster
            .observe(&snapshot(10, 1, 0, 10))
            .expect("forecast");
        assert_eq!(second.timeout_probability, 0.0);
        assert_eq!(second.saturation_probability, 1.0);
        assert_eq!(second.basis.timeout_level, 1.0);

        // t=20: the timeout increase detected at t=10 is now in the window.
        let third = forecaster
            .observe(&snapshot(20, 1, 0, 10))
            .expect("forecast");
        assert_eq!(third.timeout_probability, 1.0);
        assert_eq!(third.saturation_probability, 1.0);

        // t=90: the 60 s trailing window (30, 90) has evicted both events.
        let fourth = forecaster
            .observe(&snapshot(90, 1, 0, 10))
            .expect("forecast");
        assert_eq!(fourth.timeout_probability, 0.0);
        assert_eq!(fourth.saturation_probability, 0.0);
    }

    #[test]
    fn out_of_order_snapshots_are_ignored() {
        let mut forecaster = EwmaForecaster::new(0.5, 1, 60);
        assert!(forecaster.observe(&snapshot(10, 1, 1, 10)).is_some());
        assert!(forecaster.observe(&snapshot(9, 5, 9, 10)).is_none());
        let forecast = forecaster
            .observe(&snapshot(11, 1, 1, 10))
            .expect("next in-order sample");
        assert_eq!(forecast.basis.sample_count, 2);
    }

    #[test]
    fn scores_are_bounded_and_confidence_is_finite() {
        let mut forecaster = EwmaForecaster::new(0.5, 1, 60);
        let forecast = forecaster
            .observe(&snapshot(1, 100, 20, 10))
            .expect("forecast");
        assert!((0.0..=1.0).contains(&forecast.timeout_probability));
        assert!((0.0..=1.0).contains(&forecast.saturation_probability));
        assert!((0.0..=1.0).contains(&forecast.confidence));
        assert!(forecast.confidence.is_finite());
    }

    struct FakeSource {
        snapshot: InferenceSnapshot,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl InferenceSnapshotSource for FakeSource {
        async fn snapshot(&self) -> Result<InferenceSnapshot, InferenceObservationError> {
            if self.fail {
                Err(InferenceObservationError("fake failure".to_string()))
            } else {
                Ok(self.snapshot.clone())
            }
        }
    }

    #[tokio::test]
    async fn sensor_emits_notify_signal_and_updates_latest() {
        let latest = Arc::new(RwLock::new(None));
        let sensor = InferenceForecastSensor::new(
            Arc::new(FakeSource {
                snapshot: snapshot(1, 2, 5, 10),
                fail: false,
            }),
            EwmaForecaster::new(0.5, 1, 60),
            Arc::clone(&latest),
            0.8,
        );

        let SensorOutcome::Signal(signal) = sensor.observe().await else {
            panic!("expected a measured signal");
        };
        assert_eq!(signal.metric, SignalMetric::InferenceHealthForecast);
        assert_eq!(signal.set_point, 0.8);
        // One healthy snapshot has no prior event in its trailing window.
        assert_eq!(signal.value, 0.0);
        assert!(latest.read().is_some());
    }

    #[tokio::test]
    async fn sensor_returns_none_on_source_failure() {
        let sensor = InferenceForecastSensor::new(
            Arc::new(FakeSource {
                snapshot: snapshot(1, 0, 0, 10),
                fail: true,
            }),
            EwmaForecaster::new(0.5, 1, 60),
            Arc::new(RwLock::new(None)),
            0.8,
        );
        assert!(matches!(sensor.observe().await, SensorOutcome::Unavailable));
    }
}
