#![cfg_attr(not(test), forbid(unsafe_code))]
#![warn(clippy::let_underscore_future)]
//! hKask Regulation — Cybernetic Nervous System
//!
//! Homeostatic self-regulation: variety sensing, algedonic alerts, per-agent
//! tool-call caps, OCAP governance, sovereignty enforcement. Per Ashby's Law
//! of Requisite Variety.

// Used by src/bin/check_test_evidence.rs (bin-only dependency).
use sha2 as _;

pub(crate) mod algedonic;
pub(crate) mod calibration;
pub(crate) mod cybernetics_loop;
pub(crate) mod dampener;
pub(crate) mod energy;
pub(crate) mod forecast;
pub mod inference_circuit;
mod inference_resilience;

pub(crate) mod metacognition;
pub(crate) mod regulation_policy;
pub(crate) mod set_points;

pub(crate) mod loops;
pub(crate) mod sensor_provider;

pub(crate) mod runtime;
pub use algedonic::{
    AlertDeliveryOutcome, AlertEscalationSink, AlertPersistError, ObservedOutcome,
    OpenConditionCard, OutcomeEvidence, OutcomeObservation, OutcomeProbe, Reconciliation,
    RuntimeAlert,
};
pub use calibration::{
    BaselineClimatology, BaselineSnapshotError, BaselineSnapshotSink, BaselineWindowSummary,
    CalibrationCriterion, CalibrationReport, EventClimatology, ForecastKind, ReliabilityBin,
    ShadowForecast, ShadowOutcome, ShadowRecordError, ShadowRecorder, baseline_climatology,
    brier_score, calibration_report, reliability_bins,
};
pub use cybernetics_loop::CyberneticsLoop;
pub use energy::{CallMeterOutcome, DEFAULT_RUNAWAY_CALL_CEILING};
pub use forecast::{
    DEFAULT_HORIZON_SECS, EwmaForecaster, ForecastBasis, InferenceHealthForecast,
    InferenceSnapshotSource, saturation_event, timeout_event,
};
pub use inference_resilience::{
    InferenceCircuitState, InferenceInterventionKind, InferenceInterventionReceipt,
    InferenceObservation, InferenceObservationError, InferenceObservationGap,
    InferencePermanentFailureKind, InferencePermanentFailureReceipt, InferenceResilienceSource,
    InferenceSnapshot,
};
pub use metacognition::{AlertEvent, AlertSink, HealthSnapshot, MetacognitionLoop};

pub use loops::signals::Signal;
pub use loops::{
    LivenessTrust, LoopModel, LoopView, NoDataReason, OutcomeTrust, Reading, SenseReading,
    SensorCoverage, SignalMetric, StageActions, TriggerOrigin, UnobservedMetric,
};
pub use regulation_policy::alert_condition;
pub use runtime::NoopEventSink;
pub use runtime::{
    FeedbackProvenance, NeurosymbolicOracle, NeurosymbolicReceipt, NeurosymbolicSummary,
    OBSERVATION_WINDOW_SECS, OperatorFeedbackObservation, RegulationLedger, RoutingRegion,
    SkillPhase, TurnCostBaselineRatios, TurnCostRecord, TurnCostSummary, TurnEndOutcome,
};
pub use sensor_provider::ContextServerHealthSource;
pub use sensor_provider::MemoryHealthSource;
pub use sensor_provider::OcrHealthError;
pub use sensor_provider::OcrHealthSource;
pub use sensor_provider::{ExperimentationHealthError, ExperimentationHealthSource};
pub use set_points::{DEFAULT_VARIETY_MAX_DEFICIT, SetPoints, load_set_points};
