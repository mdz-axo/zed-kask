//! Superforecasting computation engine (Tetlock GJP methodology).
//!
//! Four-stage pipeline:
//! 1. Fermi decomposition — break forecast into sub-questions
//! 2. Outside view — base rate calibration from reference class
//! 3. Inside view — case-specific adjustments
//! 4. Bayesian updating — revise probabilities as evidence arrives
//!
//! Plus: event tree computation (conditional probability propagation)
//! and Brier scoring for calibration tracking.

use hkask_forecast as forecast;

// ── Re-exports from hkask-forecast (pure pass-throughs eliminated) ───────
pub(crate) use forecast::{bayesian_update, brier_score};
// ── Forecast math (pure deterministic functions) ───────────────────────────
// Extracted to `superforecast/math.rs` (deep-module split: the pure math — Fermi
// decomposition, event-tree propagation, Brier scoring, sensitivity ranking — is
// independent of the stateful orchestration that remains in this file).
mod math;
pub(crate) use math::{
    build_event_tree, calibrate_from_fermi, parents_are_independent, sensitivity_ranking,
    structure_framing_document,
};

// ── Assessment (Chermack + Dragonfly-Eye + Calibration + Triage) ────────────
// Extracted to `superforecast/assess.rs` (deep-module split: the assessment
// concern — project scoring, perspective synthesis, calibration-curve tracking,
// triage — is independent of the forecast math and market composition).
mod assess;
pub(crate) use assess::{
    assess_project, compute_calibration_curve, synthesize_perspectives, triage_question,
};

// ── Persistence ──────────────────────────────────────────────────────
// Extracted to `superforecast/store.rs` (deep-module split: the persistence
// concern — journal + snapshot compaction — is independent of the forecast
// math and composition concerns that remain in this file).
mod store;
pub use store::{ForecastStore, JournalStore};

// ── Project records ──────────────────────────────────────────────────────
// Extracted to `superforecast/project.rs` (the scenario project record's
// file-backed store — Chermack's unit of assessment, PR-01/PR-07).
mod project;
pub use project::ProjectStore;

// ── Bridge: cross-validation ───────────────────────────────────────────────
// Extracted to `superforecast/bridge.rs` (deep-module split: comparing two
// estimates for one event). The former prediction-market record conversion
// was removed with the abandoned market/CMP surface.
mod bridge;
pub(crate) use bridge::cross_validate;

// ── Composition: Bayesian propagation ──────────────────────────────────────
// Extracted to `superforecast/compose.rs` (deep-module split: propagating
// prior updates through an event tree). The former market-tree composition
// was removed with the abandoned market/CMP surface.
mod compose;
pub(crate) use compose::propagate_prior_update;
