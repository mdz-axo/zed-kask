---
title: "Scenarios Reference Model — a quilted reference graph across scenario planning, superforecasting, EQMs, and MCDA"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-29
version: "1.0.0"
status: "Active"
domain: "Scenarios / Forecasting / Decision Analysis"
mds_categories: [domain, trust, lifecycle]
---

# Scenarios reference model (quilted reference graph)

This document synthesizes the external reference-model segments that `hkask-mcp-scenarios` (28 pinned tools) and its four consuming skills (`scenario-planning`, `superforecasting`, `eqm`, `mcda`) stitch together into one coherent decision-and-forecasting pipeline. Unlike single-paper subsystems, the scenarios server deliberately **quilts five published methodological segments** across clear deterministic/probabilistic (D/P) seams so each stage is governed by the authority that owns it.

**Provenance.** Authored 2026-12-27 under operator ruling R2 (Code Simplification Ratchet Cycle 3, Open Questions card `627f9973-ba65-4d64-a309-f1e4c86c33d5`). Every external citation below is already anchored in the consuming skills' `Reference models` sections and derived ontology rulings; no citation is fabricated. The accepted 2026-12-27 revision is indexed in sealed `zk-ref-open` run `c7372037…`; this edited working-tree revision is a post-seal delta and must be re-synced before release.

---

## 1. The Quilted Reference Graph

```mermaid
flowchart TD
    subgraph SegA [Segment A — Qualitative Framing & Assessment: Schwartz 1991 + Chermack 2011]
        A1[scenario_frame / scenario_frame_document\nFocal question, scope, stakeholders] --> A2[scenario_brainstorm\nDivergent multi-persona ideation]
    end

    subgraph SegB [Segment B — Event-Based Structural Bridge: MAIA Template]
        B1[scenario_build\n3 horizons, 4 scenario types, 3 certainty tiers]
    end

    subgraph SegC [Segment C — Quantitative Event Tree & Calibration: Tetlock 2015 + Brier 1950]
        C1[scenario_triage + scenario_calibrate\nGoldilocks triage, Fermi + outside view] --> C2[scenario_quantify / scenario_propagate\nDAG marginalization + noisy-OR]
        C2 --> C3[scenario_recompute_posteriors / scenario_update\nCausal & diagnostic Bayesian updates]
        C3 --> C4[scenario_synthesize / scenario_cross_validate\nEqual-weight dragonfly-eye aggregation]
        C4 --> C5[scenario_declare → scenario_score → scenario_calibration\nProspective freeze, resolution_at cutoff, Brier curve]
        C5 --> C6[scenario_risk_measure & forecast_persist/record/list\nBranch sigma + equity target Brier ledger]
    end

    subgraph SegD [Segment D — Rationale Quality Audit: Karvetski et al. 2026 EQMs]
        D1[market_score_rationale\n12 predictive EQMs, 0/1/2 Decisions API\nAsymmetric signal: flags weak reasoning]
    end

    subgraph SegE [Segment E — Multi-Criteria Decision Analysis: Belton & Stewart 2002 + Keeney & Raiffa 1976]
        E1[mcda_weight_score\nDirect/swing weights + 1-10 pre-inverted cost scores\nDecisions API → MCDA-2 compensation & sensitivity gates]
    end

    A2 --> B1
    B1 --> C1
    C4 -.->|Audit forecast rationale| D1
    D1 -.->|Revise weak rationale| C1
    C2 -.->|Evaluate strategic options| E1
    C5 --> A3[scenario_assess\nChermack Phase 5 effectiveness]
    A3 -->|Learning back-edge| A1
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REF-SCENARIOS-001
verified_date: 2026-12-27
verified_against: kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs
status: VERIFIED
-->

---

## 2. Segment Authority Table

| Segment | Published Authorities | `onto_anchor` Identity | Server Tools (`hkask-mcp-scenarios`) | Consuming Skill |
|---|---|---|---|---|
| **A. Framing & Assessment** | Schwartz, *The Art of the Long View* (1991); Chermack, *Scenario Planning in Organizations* (2011) | `derived:scenario_planning` | `scenario_frame`, `scenario_frame_document`, `scenario_brainstorm`, `scenario_assess`, `scenario_project_{list,get,update,delete}`, `scenario_status` | `scenario-planning` |
| **B. Event-Based Bridge** | MAIA, *"Time Horizons, Expected Events and the Scenario Process"* (`zk-reference/maia-corpus/`) | `derived:maia_event_based_scenario_template` | `scenario_build` (3 horizons: `tactical`/`strategic`/`long_term`; 4 types; 3 certainty tiers; `technical_feasibility`/`scaling_distribution` basis) | `scenario-planning` |
| **C. Quantitative Tree & Superforecasting** | Tetlock & Gardner, *Superforecasting* (2015); Brier (1950); Murphy (1973) | `derived:superforecasting`, `derived:fermi_decomposition`, `derived:reference_class_forecasting`, `derived:brier_score` | `scenario_triage`, `scenario_calibrate`, `scenario_quantify`, `scenario_propagate`, `scenario_recompute_posteriors`, `scenario_update`, `scenario_synthesize`, `scenario_cross_validate`, `scenario_declare`, `scenario_score`, `scenario_calibration`, `scenario_forecast_list`, `scenario_risk_measure`, `forecast_{persist,record,list}` | `superforecasting`, `scenario-planning` |
| **D. Explanation Quality Markers** | Karvetski et al. (2026, `arXiv:2606.30987`, Forecasting Research Institute) | `derived:explanation_quality_marker` | `market_score_rationale` (12 predictive EQMs on 0/1/2 scale via `kask.models.decision_model`, Decisions API only) | `eqm` |
| **E. Multi-Criteria Decision Analysis** | Belton & Stewart (2002); Keeney & Raiffa (1976) | `derived:multi_criteria_decision_analysis` (`cso:multi-criteria_decision_analysis`) | `mcda_weight_score` (direct/swing weighting + 1–10 pre-inverted cost scores via `kask.models.decision_model`, Decisions API only) | `mcda` |

---

## 3. Stitch Seams & D/P Boundary

Each cross-segment boundary enforces strict **deterministic vs. probabilistic (D/P)** separation:

1. **A → B → C (Narrative to Binomial DAG):** Qualitative driving forces and personas (P) must be compiled into yes/no `ScenarioEvent` nodes with explicit deadlines, `[0, 1]` probabilities, and bitmap-indexed conditional probability tables of exact length `2^|parents|` (D: `ScenarioEvent::validate` in `kask/mcp-servers/hkask-mcp-scenarios/src/types.rs:654-708`). Multiply-connected graphs are rejected so marginalization stays coherent over undirected forests.
2. **C Calibration Seam (No Silent Blending):** `scenario_calibrate` reports the Fermi summary and any historical outside-view frequency **separately**—never silently blending or claiming Bayesian calibration. `scenario_synthesize` aggregates perspectives with equal weights; `historical_brier` is retained as context only, never invented as a weight.
3. **C Prospective Freeze Seam:** `scenario_declare` requires exact RFC 3339 `resolution_at` cutoffs in the future and a named `resolver`; `scenario_score` refuses early resolution or mismatched IDs. Calibration curves on small resolved samples are labeled descriptive (`insufficient` / `descriptive_only`), never certified calibration.
4. **C ↔ D / E Decisions-API Seam (`decision_common.rs`):** Both `market_score_rationale` and `mcda_weight_score` route exclusively through `kask.models.decision_model` (`HKASK_DECISION_MODEL`, OpenRouter Decisions API — never a chat endpoint), using a single shared argmax rule (`decision_common::answer_level`) over calibrated per-level probability distributions. An unset decision model is a typed refusal, never a fallback.

---

## 4. Formal Spec Pins & Verification Oracles

| Layer | Oracle / Artifact | What It Pins |
|---|---|---|
| **Lean (Event-Tree Math)** | `kask/lean/event_tree_marginalization.lean` (+ `_negative_control.lean`) | CPT length completeness & soundness (`2^|parents|`), 1- and 2-parent bitmap wire contracts, `[0, 1]` marginal bounds, certainty preservation, and noisy-OR channel bounds over an abstract ordered field `OrdField F`. |
| **Lean (Brier Scoring)** | `kask/lean/audit_scoring_invariants.lean` (+ `_negative_control.lean`) | Binary Brier score `[0, 1]` bounds for `hkask_forecast::brier_score`. |
| **Rust Property & Tool Pins** | `kask/mcp-servers/hkask-mcp-scenarios/src/property_tests.rs`, `tests/tool_behavior.rs`, `tests/review_pins.rs`, `tests/schema_compliance.rs` | Correlated-parent independence approximation, journal+snapshot crash recovery, 28-tool `tool_surface_pin!`, and dual-axis P5.4 ontology totality (`src/ontology.rs`). |
| **Skill Lisp Gates** | `bash kask/scripts/check-skill-lisp-forms.sh` | `SF-1..SF-3` (`superforecasting`), `MCDA-1..MCDA-2` (`mcda`), and `scenario-planning` convergence gates. |

---

## 5. Open Gaps & Maintenance Rules

- **`zk-ref-open` Sync:** The accepted revision is in sealed run `c7372037…`. Re-run `zk-ref-open-sync` after this edit, verify the new seal, and keep the post-seal delta visible until the release is re-bound.
- **Scope Boundary:** This server does not host an external prediction-market client (`hkask-mcp-prediction-markets` was retired 2026-11-28) or a DCF valuation engine (`scenario_risk_measure` takes caller-supplied branch returns).
- **Surface Alignment:** The built server surface is documented in [`reference/mcp-servers/scenarios.md`](../reference/mcp-servers/scenarios.md) and pinned to 28 tools by `tool_surface_is_exactly_28_registered_tools`.
