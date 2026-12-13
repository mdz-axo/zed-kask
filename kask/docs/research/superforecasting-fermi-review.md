---
title: "Superforecasting and Fermi-ization review"
audience: [developers, architects, agents]
last_updated: 2026-12-12
version: "1.0.0"
status: "Active"
domain: "Forecasting"
mds_categories: [trust, lifecycle]
---

# Superforecasting and Fermi-ization review

## Scope and method

Review of the deterministic forecasting surface after the 2026-12-12 changes:
`hkask-forecast` primitives, the `hkask-mcp-scenarios` calibration and
synthesis tools, and the `superforecasting` skill's stage-5 synthesis. Method:
code reading plus the crate test suites; every behavioral claim cites
`file:line`. IS statements describe the code as it stands; OUGHT statements
are recommendations, not facts.

## Changes verified in this pass

1. **Fermi evidence refusal.** `calibrate_from_fermi` returns
   `ForecastError::NoFermiEvidence` for empty input or zero total confidence
   instead of synthesizing a neutral 0.5
   (`kask/crates/hkask-forecast/src/hkask_forecast.rs:70-94`). A missing
   anchor is an evidence gap, not a prior. The scenarios server maps it to
   `invalid_argument` through `ScenarioError::Forecast`
   (`kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs:98-105`).
2. **Wilson intervals.** `wilson_bounds` returns `None` for zero trials
   (`kask/crates/hkask-forecast/src/hkask_forecast.rs:243`); calibration bins
   carry `hit_rate_wilson_95` only when the bin is non-empty
   (`kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/assess.rs:601-618`).
   The tool wire format exposes `count` and a `hit_rate_ci` object
   (`low`/`high`/`low_pct`/`high_pct`) and withholds the `hit_rate_pct`
   headline below `MIN_N_FOR_HEADLINE = 30`
   (`kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs:2148-2178`;
   `kask/crates/hkask-forecast/src/hkask_forecast.rs:236`).
3. **Named triage threshold.** The inline `0.4` became the policy constant
   `TRIAGE_GOLDILOCKS_MIN`
   (`kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/assess.rs:49`,
   used at `assess.rs:682`).
4. **Wire-contract test corrected.** The calibration test now reads the wire
   keys `count` and `hit_rate_ci`, not the internal `CalibrationBin` field
   names, and pins the small-sample headline withholding
   (`kask/mcp-servers/hkask-mcp-scenarios/tests/tool_behavior.rs:2340-2356`).

## Fermi-ization: what the primitive does

`calibrate_from_fermi` validates each estimate and confidence in `[0,1]`, then
returns `Σ(estimate·confidence) / Σ(confidence)`
(`kask/crates/hkask-forecast/src/hkask_forecast.rs:70-94`). This is IS.

Assessment:

- **Sound:** empty and zero-weight evidence are refused; non-finite values are
  rejected; the computation is deterministic and property-tested.
- **Limit 1 — weights are not probabilities.** Confidence is a self-assessed
  weight. The weighted mean summarizes the caller's sub-question judgments; it
  is not a calibrated probability, and no calibration claim is available until
  outcomes are scored.
- **Limit 2 — no dependence model.** Correlated sub-questions double-count
  shared evidence. The primitive has no representation of that dependence.
- **Limit 3 — no extremizing.** A weighted mean of probabilities is typically
  less extreme than independent signals warrant. The current surface
  deliberately does not extremize; that is conservative, and it should be
  named rather than left implicit.

OUGHT: keep the refusal. Document the weighted mean as a judgment summary, not
a probability. If extremizing is ever added, it must be a separate,
explicitly parameterized primitive with its own tests — never a silent change
to `calibrate_from_fermi`.

## Stage-5 synthesis: two aggregators that must not be conflated

1. **Server `scenario_synthesize` — explicit equal weights**
   (`kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/assess.rs:481-562`).
   It refuses fewer than two perspectives, validates probabilities, and reports
   a disagreement score and dissenting view. Raw historical loss from
   unmatched populations does not establish a defensible weighting policy
   (`assess.rs:477-478`). This is the defensible default.
2. **Skill stage 5 — MCDA-style weighted aggregation** via `lisp_eval`
   (`.agents/skills/superforecasting/SKILL.md:139-149`). Each causal model
   receives four criterion scores in `[1,10]`; composite = sum; normalized
   weight = composite / Σcomposites; synthesized probability =
   `Σ(p_i·composite_i) / Σcomposites`. A deterministic compensation-masking
   flag (`min < 4` or `max − min > 5`) is computed over the same raw scores.

### Why the MCDA-weighted result is a heuristic, not a coherent probability model

- The weights are rubric scores, not probabilities or likelihoods. Nothing in
  the construction makes the weighted average a posterior or a calibrated
  probability.
- The weighting is compensatory by construction: a high score on one criterion
  offsets a low score on another. The masking flag surfaces this; it does not
  remove it.
- There is no dependence model between causal models. Shared evidence is
  treated as independent support.
- The result is sensitive to rubric scaling (1–10) and criterion count;
  changing either changes the probability without new evidence.

### What would make it defensible (OUGHT)

- Keep it explicitly labeled a judgment-aggregation heuristic, never a
  calibrated probability.
- Report the equal-weight aggregate alongside the MCDA-weighted aggregate and
  their spread. A large gap is a signal to inspect, not to average away.
- When the compensation-masking flag fires, block stage 6 or require an explicit
  human override recorded in the forecast record.
- If a probability-model interpretation is wanted, replace rubric weights with
  explicit likelihoods and a stated dependence assumption — a different
  construction with its own evidence requirements.

## Calibration readback

`compute_calibration_curve` bins resolved prospective forecasts into ten
equal-width bins and reports `hit_rate`, `expected_rate`, signed error, and the
Wilson interval per bin
(`kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/assess.rs:586-647`).
`scenario_calibration` withholds the point-estimate headline below
`MIN_N_FOR_HEADLINE` and serves the interval whenever a sample exists
(`kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs:2148-2178`).
The dependence caveat is explicit: Wilson intervals assume independent trials,
and declared event versions are not independent outcomes
(`hkask_mcp_scenarios.rs:2179`).

## Verification

Commands run in this pass and their results:

| Command | Result |
|---|---|
| `cargo test -p hkask-forecast --offline` | 52 passed |
| `cargo test -p hkask-mcp-scenarios --offline` | 70 passed |
| `cargo test -p hkask-mcp --offline` | 43 passed |
| `cargo test -p hkask-research-rubrics --offline` | 4 passed |
| `cargo check -p hkask-ipc-wire -p hkask-bridge-ontology --offline` | clean |
| `cargo check -p scenarios_panel --offline` | clean |
| `bash kask/scripts/check-clippy.sh` | OK |
| `bash kask/scripts/check-skill-lisp-forms.sh` | 0 defects |
| `bash kask/scripts/check-skill-crossrefs.sh` | all resolve |
| docs gates (citations, anchors, drift, code-docs, count, frontmatter, diagram parity) | all pass |
| `bash kask/scripts/check-mcp-registration.sh` | 11 servers, 0 failed |
| `bash kask/scripts/check-mcp-tool-tests.sh` | 0 violations |

**Known pre-existing advisory failure.**
`bash kask/scripts/check-forecast-conformance.sh` reports `scenario_calibrate`
as a dangling contract reference. The contract table at HEAD already lists the
MCP tool name in the function column
(`kask/registry/templates/superforecasting/README.md:56`), and the gate is
advisory and unwired by operator mandate (script header, 2026-10-31). It is
not caused by this pass. The fix is a contract-table edit — move the tool name
out of the function column — and is left for the contract owner.

## Open questions

- Should stage-5 MCDA weighting be replaced by equal-weight plus a sensitivity
  report, or retained with a mandatory masking block? The current code supports
  either; this is an operator decision.
- Should `calibrate_from_fermi` expose a dependence diagnostic over
  sub-question evidence? There is no data model for it today.
- Should the conformance contract's function column be restricted to
  `hkask-forecast` primitives, with MCP tool names moved to notes? (The
  pre-existing advisory failure above.)