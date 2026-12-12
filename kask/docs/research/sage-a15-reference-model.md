---
title: "Sage-A1.5 — reference-model record"
audience: [architects, developers, agents]
last_updated: 2026-12-11
version: "0.1.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle]
---

# Sage-A1.5 — reference-model record

## Citation

Sage-A1.5 Team, Shanghai Artificial Intelligence Laboratory. (2026).
*Sage-A1.5: From Long-Horizon Execution to Scientific Exploration with
Capability Composition*. arXiv:2610.28578.
<https://arxiv.org/abs/2610.28578>

- **Source read:** full 40-page PDF retrieved and read 2026-12-10.
- **D10 license class (proposed):** `arxiv_nonexclusive`. Operator approval
  is required before `zk-ref-open` ingestion; this record is the codebase
  citation surface, not the corpus mutation.

## What the model is

A 35B mixture-of-experts agentic model (3B active) that trains task
delegation, parallel subagent orchestration, and evidence verification into
the model's execution policy. Its two named composition patterns —
exploratory (alternative hypotheses on one question) and constructive
(complementary subproblems integrated into one result) — and its structured
subagent feedback protocol (answer, status, evidence, unresolved issues)
are the load-bearing design references for zed-kask's delegation surface.

## Citing surfaces

| Surface | What it takes from the paper |
|---|---|
| `crates/agent/src/templates/system_prompt.hbs` | Exploratory/constructive composition taxonomy and the report self-assessment warning |
| `crates/agent/src/tools/subagent_report.rs` | Sentinel-delimited structured feedback protocol (answer, status, evidence, unresolved issues), adapted fail-soft |
| `kask/docs/architecture/compaction-pipeline-spec.md#verification-anchored-compaction-design-note-folded-2026-12-11` | Verification points as compression boundaries (design proposal only) |
| `kask/docs/architecture/core/co-research-environment.md` | The lineage contrast: in-weights orchestration/verification vs harness-held discipline |
| `DIVERGENCE.md` D125 | The `report_contract` divergence and its opt-in product decision |

## What is adopted, and what is not

**Adopted:** the two composition patterns as delegation vocabulary; the
structured subagent feedback shape; verification episodes as candidate
compaction boundaries.

**Not adopted:** in-weights verification as the locus of authority. The
paper argues that delegation and verification should become learned model
capabilities rather than external-harness rules. zed-kask keeps them in
the harness — inspectable skills, deterministic gates, independent
assessment, and native human closure — because in-weights verification is
opaque and cannot supply the accountability the co-research charter
requires. The paper's own case studies support the distinction: when a
real structural update is committed, an independent numerical gate
overrides the model's acceptance recommendation.

## Evidence status

The paper's reported results are cited as the authors' claims, not
re-verified here. The zed-kask A/B evidence for the adapted report contract
is recorded separately in
`~/Documents/zk-data/experiments/report-contract-ab-replication-2026-12-10/`
(feasibility; ED-2 `inconclusive` on precision).