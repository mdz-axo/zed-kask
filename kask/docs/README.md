---
title: "zed-kask Documentation"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-16
version: "3.0.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# zed-kask Documentation

> **zed-kask** is a **minimal-cost divergence** fork of the
> [Zed editor](https://zed.dev) with the hKask agent platform compiled
> in-process. The agent runtime, skills, Regulation nervous system, and
> sovereign memory are native editor surfaces. Twelve managed MCP servers run
> as child processes over stdio under the governed `McpRuntime` (D3).

## Current state

| Surface | Current inventory | Authority |
| --- | ---: | --- |
| Documentation corpus | **70 files: 69 Markdown + 1 YAML** | `find kask/docs -type f` |
| MCP fleet | **12 servers / 270 tools** | `kask/scripts/build/mcp-servers.txt`; `BUILT_IN_MCP_SERVERS`; `tool_surface_pin!` |
| Skills | **69 skills / 9 core** | `.agents/skills/*/SKILL.md`; `crates/agent_skills/build.rs` |
| Prompt templates | **259 `.j2` / 63 namespaces** | `kask/registry/templates/` |
| Diataxis sets | **16 artifacts / 8 sets** | [Diataxis map](#diataxis-map) |
| Diagram records | **77 current records / 77 unique IDs** | [`DIAGRAMS_INDEX.md`](DIAGRAMS_INDEX.md) |
| Loop register | **21 current records (20 live + L20 retired); 4 historical-only IDs** | [`loop-register.md`](loop-register.md) |
| Derived ontology registry | **333 derived concepts on `HEAD`** | `kask/crates/hkask-bridge-ontology/src/derived.rs` (333 top-level entries; the `v0.42.3` tag has 326, so the corpus must be re-synced before re-cutting the release) |
| D-seam register | **D1–D138: 91 active + 14 removal; 33 retired** | [`DIVERGENCE.md`](../../DIVERGENCE.md) |

**Corpus size (measured 2026-12-16):** 70 files total under `find kask/docs -type f | wc -l` — 69 Markdown documents plus the live `principle-constraints.yaml` inventory, at the 70-file working target and below the fewer-than-80 cap.
`principle-constraints.yaml` is a live governance inventory consumed by
`kask/scripts/check-principle-constraints.sh`, not a deletion candidate.
Counts are current-state claims: re-run the named source or gate before
repeating them in another artifact.

**Canonical architecture:** [`architecture/zed-host-architecture-plan.md`](architecture/zed-host-architecture-plan.md).
**Integration authority:** [`DIVERGENCE.md`](../../DIVERGENCE.md).
**Pre-collapse hashes:** citations to commits that predate the 2026-10-27
history collapse are historical references and may not resolve in this
repository.

## Plans and current repair records

`kask/docs/plans/` contains only operator-retained, not-yet-authorized
`Proposed` plans. Implemented plans are folded into current-state references;
completed or stale plans are removed, with git history as the archive.

| Document | Status and purpose |
| --- | --- |
| [`architecture/repair-program.md`](architecture/repair-program.md) | **Active, partially implemented repair program.** Current finding dispositions, open work, and completion evidence for core/MCP repair and editor responsiveness. |
| [`plans/experimentation-mcp-capability-refactor-2026-12-09.md`](plans/experimentation-mcp-capability-refactor-2026-12-09.md) | **Proposed, blocked Slice M.** The registry recomposition is implemented; executor math parity awaits a real executor target. |
| [`plans/nostr-kanban-phase-2-2026-12-16.md`](plans/nostr-kanban-phase-2-2026-12-16.md) | **Proposed Phase 2.** Multi-author sync, governance firewall, multiplexed watcher, and tracker cards. Phase 1 is implemented and documented in the current server references. |

## Architecture

| Document | Description |
| --- | --- |
| [`zed-host-architecture-plan.md`](architecture/zed-host-architecture-plan.md) | **Canonical architecture** — composition root, current crate inventory, 12-server load set, and §15 private-inference/memory-privacy contract. |
| [`standardized-artifact-storage.md`](architecture/standardized-artifact-storage.md) | **D28** — canonical path layout for persistent Kask databases (`data_dir`) and visible artifacts (`artifacts_dir`). |
| [`memory-system-specification.md`](architecture/memory-system-specification.md) | Dual-lane `curator.db` + `curator-private.db`, INT8 vector schema, ingestion, recall, consolidation, decay, hygiene, and sovereignty. |
| [`skills-and-composition.md`](architecture/skills-and-composition.md) | **Agent system and skill registry** — prompt surfaces, skill anatomy and injection, composition, the 69-skill registry, 259 templates, and compact-Curator verification. |
| [`functional-interaction-spec.md`](architecture/functional-interaction-spec.md) | Functional interaction design record. The four-moves prompt implementation was retired on 2026-10-31; §9's user–Curator dyad levels remain live. |
| [`compaction-pipeline-spec.md`](architecture/compaction-pipeline-spec.md) | Three entry points and the always-succeed, deterministic-stage-first compaction contract. |
| [`longitudinal-agent-harness-bindings.md`](architecture/longitudinal-agent-harness-bindings.md) | Runtime authority, memory legibility, and non-delegable human PI closure mapped to Adoption Bar Conditions 2, 3, and 6. |
| [`repair-program.md`](architecture/repair-program.md) | Current repair register and open work; the former mixed plan was recomposed here. |
| [`core/PRINCIPLES.md`](architecture/core/PRINCIPLES.md) | Architecture principles P1–P12. |
| [`core/magna-carta.md`](architecture/core/magna-carta.md) | Four sovereignty principles and their `principle-constraints.yaml` enforcement ledger. |
| [`core/magnifica-humanitas.md`](architecture/core/magnifica-humanitas.md) | Values charter grounding P1–P12 in human dignity. |
| [`core/co-research-environment.md`](architecture/core/co-research-environment.md) | Thesis charter: identity, anatomy, lineage, and the collaboration test. |
| [`core/MDS.md`](architecture/core/MDS.md) | Five-category taxonomy, composition crates, and the 12-server registry. |
| [`DOCUMENTATION_STANDARDS.md`](architecture/DOCUMENTATION_STANDARDS.md) | Metadata, lifecycle, Mermaid alignment, citation, condensation, and writing standards. |

## Reference

| Document | Description |
| --- | --- |
| [`reference/testing-protocol.md`](reference/testing-protocol.md) | Expectation contracts, test layers, bounded proofs, WoN/rubric verification, and the almost.green CTest adapter. |
| [dme-harness README](../crates/dme-harness/README.md) | Rust direct-model-edit instrument: probe, contrast, convert, GGUF edit, rank-one LoRA adapter, and summary modes; optional `dme-capture`; Lisp decision gates. Its process authority is the [`direct-model-edit` skill](../../.agents/skills/direct-model-edit/SKILL.md). |
| [WoN protocol and schemas](../crates/hkask-won/schemas/README.md) | WoN v1 event kinds, work/assessment flow, rubric execution, signed DM return, settlement rows, and verification. |
| [Rubric runtime data contracts](../../.agents/skills/elicit-rubric/data-contracts.md) | `elicit-rubric` authoring contracts mapped to the `hkask-rubric` runtime subset. |
| [`reference/verification-ladder.md`](reference/verification-ladder.md) | Presence, liveness, truth, grounding, and binding rungs; provenance lattice; open gaps; magic-number audit. |
| [`reference/regulation-spans.md`](reference/regulation-spans.md) | Regulation tracing, persisted records, and actual MCP outcome paths. |
| [`reference/agent-trap-history.md`](reference/agent-trap-history.md) | Retired `.rules` trap reference and the live keyring-respawn runbook. Consult on demand; it is not binding current guidance. |
| [`reference/mcp-servers/README.md`](reference/mcp-servers/README.md) | **MCP registry — 12 servers, 270 tools**, common patterns, per-server pin sites, and the forecasting stack. |
| [`reference/mcp-servers/corpus.md`](reference/mcp-servers/corpus.md) | Corpus server — process → output pipeline (20 tools). |
| [`reference/mcp-servers/curator.md`](reference/mcp-servers/curator.md) | Curator server — sovereign memory, regulation readback, algedonic log (18 tools). |
| [`reference/mcp-servers/experimentation.md`](reference/mcp-servers/experimentation.md) | Experimentation server — registry, continuation, derived stages, review snapshots (10 tools). |
| [`reference/mcp-servers/git-nostr.md`](reference/mcp-servers/git-nostr.md) | Git Nostr server — managed Rust-native NIP-34 lifecycle, write path, receipts, backup/restore (24 tools). |
| [`reference/mcp-servers/kata-kanban.md`](reference/mcp-servers/kata-kanban.md) | Kata-kanban server — boards, NIP-100 import/export, and canonical goals (29 tools). |
| [`reference/mcp-servers/media.md`](reference/mcp-servers/media.md) | Media server — research evidence, gallery, transcription, educt, media layers, voice (81 tools). |
| [`reference/mcp-servers/nostr-blossom.md`](reference/mcp-servers/nostr-blossom.md) | Nostr Blossom sidecar — content-addressed media with reference-counted deletes (3 tools). |
| [`reference/mcp-servers/nostr-client.md`](reference/mcp-servers/nostr-client.md) | Nostr Client — reads, editor-signed publishing, NIP-34/NIP-100/WoN, Blossom archive/mirror (31 tools). |
| [`reference/mcp-servers/nostr-relay.md`](reference/mcp-servers/nostr-relay.md) | Nostr Relay — loopback LMDB archive for allowlisted authors (4 tools). |
| [`reference/mcp-servers/research.md`](reference/mcp-servers/research.md) | Research server — retrieval, evidence scoring, run ledger, paper identity (11 tools). |
| [`reference/mcp-servers/scenarios.md`](reference/mcp-servers/scenarios.md) | Scenarios server — Schwartz/Tetlock pipeline, equity forecasts, EQM, MCDA (28 tools). |
| [`reference/mcp-servers/wallet.md`](reference/mcp-servers/wallet.md) | Wallet server — Cashu e-cash + Lightning NWC with native spend approval and WoN settlement (11 tools). |
| [`loop-register.md`](loop-register.md) | Current loop index plus historical audit evidence — 25 numbered IDs across the audit history, with 21 current detailed records (L20 retired) and L13/L18/L19/L22 retained only in the historical audit tables. |
| [`reference/kask-settings.md`](reference/kask-settings.md) | Kask settings and environment reference. |
| [`reference/lisp-eval-dialect.md`](reference/lisp-eval-dialect.md) | Sandboxed `lisp_eval` dialect and `form`/`env` contract. |
| [`reference/ontology-bridge.md`](reference/ontology-bridge.md) | Published-vocabulary bridge, exact term resolver, and `onto_anchor` ladder. |
| [`reference/native-ontologies.md`](reference/native-ontologies.md) | 89 pinned ontology source files, 333 derived concepts on `HEAD` (326 at `v0.42.3`), and ladder tiers. |
| [`reference/upstream-rebase-process.md`](reference/upstream-rebase-process.md) | Upstream rebase process and removal principles for numbered D-seams. |

## Diagrams

| Document | Description |
| --- | --- |
| [`DIAGRAMS_INDEX.md`](DIAGRAMS_INDEX.md) | Registry of 77 records / 77 unique IDs: 16 in the two consolidated diagram files and 61 inline. |
| [`diagrams/architecture.md`](diagrams/architecture.md) | Cross-cutting architecture, ontology, credential, skill/MCP/Lisp, learning-loop, and MCP-dispatch diagrams. |
| [`diagrams/ui-widgets.md`](diagrams/ui-widgets.md) | Native UI-widget structures plus task, move-controller, and goal-lifecycle state diagrams. |

## Research

| Document | Description |
| --- | --- |
| [`research/d-seam-audit.md`](research/d-seam-audit.md) | Resumable per-seam worklist over the live `DIVERGENCE.md` surface; coverage checked by `kask/scripts/check-d-seam-audit-ledger.sh`. |
| [`research/experimentation-reference-model.md`](research/experimentation-reference-model.md) | Vary-locally/select-centrally/retain-durably pattern, locked decisions, CNS map, and P8 execution records. |
| [`research/goal-reference-models.md`](research/goal-reference-models.md) | Goal-system anchor models, schema-evolution contract, and boundary pins. |
| [`research/kanban-board-reference-models.md`](research/kanban-board-reference-models.md) | Wekan, Planka, Kan, and Kanboard reference models; R1–R8 invariants and gaps. |
| [`research/dunning-kruger-lens.md`](research/dunning-kruger-lens.md) | LOG-1-labeled abductive synthesis of metacognitive expertise asymmetry; hypothesis lens, not settled fact. |
| [`research/sage-a15-reference-model.md`](research/sage-a15-reference-model.md) | Sage-A1.5 citation/adoption record; its D10 license class remains proposed, not approved. |
| [`research/sakanacode-loop-composition-reference-model.md`](research/sakanacode-loop-composition-reference-model.md) | Operator-elevated design authority for the agent-to-model loop recomposition. |
| [`research/ai-alliance-co-research-transfer.md`](research/ai-alliance-co-research-transfer.md) | Dated AI Alliance research run `f46c5f1b5c9ad8a6`, transfer analysis, recommendations, and falsifiers. |
| [`research/weight-cascade-adequacy-2026-12-16.md`](research/weight-cascade-adequacy-2026-12-16.md) | Weight-cascade program state, operator decisions, artifact map, and current gates. |
| [`research/temporal-bitemporal-and-tbox-reference-models.md`](research/temporal-bitemporal-and-tbox-reference-models.md) | Temporal, bitemporal, and TBox-consistency models backing memory and ontology audit. |
| [`.agents/skills/patterns/SKILL.md`](../../.agents/skills/patterns/SKILL.md) | `patterns` skill — eight-pattern set, PD gates, measurement tiers, and routing benchmark. |

## Diataxis map

The retained set is **16 artifacts across 8 cross-cutting sets**. Per-crate
how-to procedures live in each set's reference under `Procedures`; one tutorial
remains at `hkask-mcp-server/tutorial.md`.

| Quadrant | Purpose | MDS category | Typical diagram |
| --- | --- | --- | --- |
| Tutorial | Learn a concept | lifecycle | step flow |
| How-to | Accomplish a task | composition | procedure flow |
| Reference | Look up a fact | domain | class or data model |
| Explanation | Understand why | trust and curation | state or sequence |

| Set | Tutorial | How-to | Reference | Explanation |
| --- | --- | --- | --- | --- |
| `hkask-types` | folded | folded | [Reference](diataxis/hkask-types/reference.md) | [Explanation](diataxis/hkask-types/explanation.md) |
| `hkask-storage` | folded | folded | [Reference](diataxis/hkask-storage/reference.md) | [Explanation](diataxis/hkask-storage/explanation.md) |
| `hkask-regulation` | folded | folded | [Reference](diataxis/hkask-regulation/reference.md) | [Explanation](diataxis/hkask-regulation/explanation.md) |
| `hkask-inference` | folded | folded | [Reference](diataxis/hkask-inference/reference.md) | [Explanation](diataxis/hkask-inference/explanation.md) |
| `hkask-condenser` | folded | folded | [Reference](diataxis/hkask-condenser/reference.md) | [Explanation](diataxis/hkask-condenser/explanation.md) |
| `hkask-mcp-server` | [Tutorial](diataxis/hkask-mcp-server/tutorial.md) | folded | [Reference](diataxis/hkask-mcp-server/reference.md) | [Explanation](diataxis/hkask-mcp-server/explanation.md) |
| `kask_bridge` | folded | folded | [Reference](diataxis/kask_bridge/reference.md) | [Explanation](diataxis/kask_bridge/explanation.md) |
| `media_panel` | — | — | [Reference](diataxis/media_panel/reference.md) | — |

The 12 MCP server crates are documented cross-cuttingly in the
[server registry](reference/mcp-servers/README.md), not duplicated as 12 more
Diataxis sets. The `kask/crates/` inventory has **29 top-level entries**: the
28 platform crates listed in the canonical architecture plus `wa-read`. Seven
have retained crate-named sets above; `hkask-bridge-ontology` is covered by
[`ontology-bridge.md`](reference/ontology-bridge.md). Small support crates are
covered by cross-cutting docs and crate-local implementation context.

Zed-side crates are documented only where a zed-kask capability or D-seam
requires it. `DIVERGENCE.md` remains the authoritative numbered and retired
seam register.

## Verification gate

**Current pass:** not yet green. The consolidation must be re-verified on the
final tree; earlier gates describe earlier states and are not completion
evidence for this pass. Required checks:

- [ ] `bash kask/scripts/check-docs-count-gate.sh` — Document count is 70 in this change's working tree (measured 2026-12-16: 69 Markdown + 1 live `principle-constraints.yaml`), at the working target of 70 and under the fewer-than-80 cap; the commit must carry both untracked survivors and all eight deletions
- [ ] frontmatter, relative-link, citation, citation-anchor, and citation-drift sweeps
- [ ] `bash kask/scripts/check-diagram-registry-parity.sh` — fence/record/index parity and no deleted surfaces
- [ ] `bash kask/scripts/check-mcp-readme-counts.sh`, `check-mcp-servers.sh`, and `check-mcp-registration.sh`
- [ ] `bash kask/scripts/check-d-seam-audit-ledger.sh`
- [ ] per-server `tool_surface_pin!` tests and the canonical validation entry points
- [ ] manual review of recomposed claims against current code, including release/package behavior

The previous `0 rotted`, `0 @sym mismatches`, and green-gate statements were
removed because they were stale or unverified for the consolidated tree. This
section will be updated only from observed command results.

## See also

- [`DIVERGENCE.md`](../../DIVERGENCE.md) — authoritative numbered divergence manifest.
- [`DIAGRAMS_INDEX.md`](DIAGRAMS_INDEX.md) — Mermaid verification registry.
- [`AGENTS.md`](../../AGENTS.md) — build, validation, and contributor workflow.