---
title: "zed-kask Documentation"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-07
version: "2.15.2"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# zed-kask Documentation

> **zed-kask** is a **minimal-cost divergence** fork of the [Zed editor](https://zed.dev) with the hKask agent platform compiled in-process: it minimizes ongoing upstream-merge, maintenance, and cognitive cost while keeping `kask/` additive and registering every Zed-side seam or elimination in [`DIVERGENCE.md`](../../DIVERGENCE.md). The agent runtime, skills, Regulation nervous system, and sovereign memory run inside the editor as native surfaces; 11 managed MCP servers are launched as child processes over stdio by the governed `McpRuntime` (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:26-443@BUILT_IN_MCP_SERVERS`).

**Canonical reference:** [`architecture/zed-host-architecture-plan.md`](architecture/zed-host-architecture-plan.md) describes the composition root and current crate inventory. The authoritative integration surface is [`DIVERGENCE.md`](../../DIVERGENCE.md), which lists current and retired numbered seams (retired numbers are never reused).

**Pre-collapse hashes:** commit hashes cited in this corpus predate the 2026-10-27 history collapse (see [`DIVERGENCE.md`](../../DIVERGENCE.md), "History collapse and layered reconstruction") and reference erased pre-collapse history; they do not resolve in this repository. The seam register carries the durable record.

**Per-crate docs:** [`diataxis/INDEX.md`](diataxis/INDEX.md) lists 16 retained artifacts across 8 cross-cutting sets. Eight tutorials were folded on 2026-09-16; on 2026-09-28 the eight per-crate how-to documents were folded into their set references (each reference gained a Procedures section) and the hkask-tool-port explanation was folded into its reference (that set was later deleted with its crate on 2026-11-07, commit `9b6b648a20`); `diataxis/hkask-mcp-server/tutorial.md` is the one retained tutorial.

**Corpus size (measured 2026-12-07):** 78 Markdown documents plus one live YAML inventory, 79 files total under `find kask/docs -type f | wc -l` — the recorded count for the §3 condensation discipline, checked voluntarily with `kask/scripts/check-docs-count-gate.sh` (advisory agent tool; unwired from push/CI enforcement by operator mandate 2026-10-31 — nothing blocks a push or fails CI on this number). Cap and target: **fewer than 80 files**, working target 70. The 2026-12-01 doc-update pass deleted the completed tree-sitter adoption proposal, relocated `prompt-enhance-regression.md` beside its skill, folded the two private-inference plans into `plans/private-inference-requirements-and-read-side.md`, and relocated `fish-papers/` (the operator's own papers, previously gitignored in-tree) to `~/Documents/zk-data/fish-papers/`. The 2026-12-03 condensation folded the four-component refactor record into
`research/refactor-audit-2026-12-02.md` and the patterns routing benchmark into
`research/pattern-dynamics-skill-design-2026-12-01.md`; both standalone files
were removed. The compact Curator behavioral verification plan was added
2026-12-03 (`plans/compact-curator-behavioral-verification-plan-2026-12-03.md`,
operator-retained; behavioral target met 2026-12-03), bringing the tree to 79.
The 2026-12-04 pass removed the implemented elicit-rubric proposal/addendum
records and the stale unapproved egress-taint draft, and folded the
refactor-architecture follow-up into `research/refactor-audit-2026-12-02.md`;
the tree remained 79. The 2026-12-04 doc-update pass then removed the
implemented `elicit-rubric` skill specification (successor:
`.agents/skills/elicit-rubric/` and `kask/registry/templates/elicit-rubric/`),
re-anchored the rotted `file:line@symbol` citations to zero `@sym` mismatches
and zero anchor errors, and reconciled the skill (66), template (245 across 61
namespaces), MCP tool (240) and kask-crate (27) counts; the tree is 78. The
2026-12-05 pass recomposed the WoN/rubric core documents and the crate-local
WoN and rubric specifications without changing the file count. Cap and target
were lowered by operator ruling 2026-12-01. The 2026-12-08 pass followed the upstream rebase to 7abc5cfe and the history condensation: it retired the D55/D73/D84 rows from the D-seam audit ledger, reconciled the ledger gate (85 active + 10 removal records = 95 rows; 33 retired numbers), added the DIAG-PLAN-RELIABILITY-001 alignment record and registry row (77 implementation fences = 77 records = 77 index rows), and recorded the D84 retention-5 decision in the core/MCP plan; the tree remains 79.
`principle-constraints.yaml` is a live governance inventory consumed by `kask/scripts/check-principle-constraints.sh`, not a deletion candidate.

## Repair and improvement plans

| Document | Status and purpose |
| --- | --- |
| [`hKask core and MCP repair plan`](plans/hkask-core-mcp-repair-improvement-plan.md) | Active, operator-authorized repair plan; no backward-compatibility requirements. §9 separates verified gallery/packaging slices from unfinished authority, cancellation, containment, attribution and recovery work; P6 separates skill evaluation (algedonic review with operator and Curator) from skill execution; P8 records the experimentation program's execution records — the reference model is promoted to [`research/experimentation-reference-model.md`](research/experimentation-reference-model.md) (2026-10-05) with the locked operator decisions. |
| [`Nostr Kanban (NIP-100) Phase 1 & Phase 2 Improvement Plan`](plans/nostr-kanban-improvement-plan-2026-11-28.md) | Active — Phase 1 implemented (`hkask-kanban-nostr` codec/leak gate, editor-gated signing, NIP-100 export/import on `kata-kanban` and publish on `nostr-client`); Phase 2 (bidirectional multi-author sync and tracker cards) deferred. |
| [`Private inference — D-2 requirements and the FR-4 read-side (M5)`](plans/private-inference-requirements-and-read-side.md) | The FR-3/FR-4 contract (FR-1/FR-2/FR-5 superseded 2026-11-11 — private inference is served by local Ollama/llama.cpp through the built-in providers) and the M5 read-side execution record (landed 2026-11-05). Code cites FR-3/FR-4 by label; `DIVERGENCE.md` rows D9 and D100 carry the live record. |

## Architecture

| Document | Description |
| --- | --- |
| [`zed-host-architecture-plan.md`](architecture/zed-host-architecture-plan.md) | **Canonical architecture** — numbered D-seam integration authority, composition root, `kask/crates/` inventory, 11 MCP servers, deletion history. |
| [`standardized-artifact-storage.md`](architecture/standardized-artifact-storage.md) | **D28** — canonical path layout for persistent Kask databases (`data_dir`) and visible artifacts (`artifacts_dir`). |
| [`memory-system-specification.md`](architecture/memory-system-specification.md) | **Memory system specification** — dual-lane `curator.db` + `curator-private.db`, INT8 `vec0` schema, ingestion, recall, consolidation, decay, hygiene, sovereignty, and embedded diagrams. |
| [`skills-and-composition.md`](architecture/skills-and-composition.md) | **Agent system** — six prompt surfaces (base + Curator overlay + four Steer-panel overlays), skill body injection, composition principles, and testing. |
| [`functional-interaction-spec.md`](architecture/functional-interaction-spec.md) | **Functional interaction design record** — the Division of Responsibilities / four-moves agreement (prompt-side implementation retired 2026-10-31); §9's user–Curator dyad levels remain live. |
| [`compaction-pipeline-spec.md`](architecture/compaction-pipeline-spec.md) | **Compaction pipeline specification** — ratified 2026-09-29: the three entry points and the always-succeed, deterministic-stage-first pipeline contract. |
| [`longitudinal-agent-harness-bindings.md`](architecture/longitudinal-agent-harness-bindings.md) | **Longitudinal agent harness bindings** — maps zed-kask's live runtime authority, memory legibility, and non-delegable human PI closure seams onto Adoption Bar Conditions 2, 3, and 6; separates the out-of-scope ACN protocol from the implemented WoN micro-NIP. |
| [`core/PRINCIPLES.md`](architecture/core/PRINCIPLES.md) | Architecture principles P1–P12. |
| [`core/magna-carta.md`](architecture/core/magna-carta.md) | The Magna Carta — four sovereignty principles and their `principle-constraints.yaml` enforcement ledger. |
| [`core/magnifica-humanitas.md`](architecture/core/magnifica-humanitas.md) | Magnifica Humanitas — the values charter grounding P1–P12 in human dignity (source: Leo XIV, 2026). |
| [`core/co-research-environment.md`](architecture/core/co-research-environment.md) | The Co-Research Environment — the thesis charter: what zed-kask is (identity, anatomy, lineage, collaboration test); completes the charter triad with the Magna Carta (liberties) and Magnifica Humanitas (values). |
| [`core/MDS.md`](architecture/core/MDS.md) | Minimal Domain Specification — five-category taxonomy, library/composition crates, and 11 MCP servers. |
| [`DOCUMENTATION_STANDARDS.md`](architecture/DOCUMENTATION_STANDARDS.md) | Metadata, lifecycle, Mermaid alignment, citation, and writing standards, including operator-retained Proposed plans. |

## Reference

| Document | Description |
| --- | --- |
| [`reference/testing-protocol.md`](reference/testing-protocol.md) | User expectation contracts, test-layer assignment, bounded proofs, WoN/rubric verification, and test-evidence validation. |
| [WoN protocol and schemas](../crates/hkask-won/schemas/README.md) | WoN v1 implementation-facing micro-NIP specification — six event kinds, the three-part work/assessment flow, graduated rubric execution, signed DM return, exact settlement rows, verification surface, and reference-model anchors. |
| [Rubric runtime data contracts](../../.agents/skills/elicit-rubric/data-contracts.md) | `elicit-rubric` authoring contracts mapped to the `hkask-rubric` runtime subset, with non-compensatory decision, authority, standard-setting, and rationale anchors. |
| [`reference/verification-ladder.md`](reference/verification-ladder.md) | The five verification rungs (presence, liveness, truth, grounding, binding), their zed-kask homes and clocks, the provenance lattice, and the open rung gaps. |
| [`reference/regulation-spans.md`](reference/regulation-spans.md) | Regulation tracing, persisted records, and actual MCP outcome paths. |
| [`reference/keyring-respawn-runbook.md`](reference/keyring-respawn-runbook.md) | Keyring respawn runbook — restoring keychain reads after a gnome-keyring crash wedges the Secret Service portal (2026-12-06 incident). |
| [`reference/mcp-servers/README.md`](reference/mcp-servers/README.md) | MCP server registry — 11 built-in servers, 240 registered tools fleet-wide (reconciled 2026-12-05 against the `tool_surface_pin!` tests), and the fleet tool surface. |
| [`reference/mcp-servers/corpus.md`](reference/mcp-servers/corpus.md) | Corpus server — process → output pipeline (20 tools). |
| [`reference/mcp-servers/curator.md`](reference/mcp-servers/curator.md) | Curator server — sovereign memory, regulation readback, and the algedonic log (18 tools). |
| [`reference/mcp-servers/experimentation.md`](reference/mcp-servers/experimentation.md) | Experimentation server — experiment registry for the sharded experimentation program (8 tools). |
| [`reference/mcp-servers/kata-kanban.md`](reference/mcp-servers/kata-kanban.md) | Kata-kanban server — Toyota Kata task boards, NIP-100 export/import, and persistent-until-resolved functional goals (28 tools). |
| [`reference/mcp-servers/media.md`](reference/mcp-servers/media.md) | Media server — research-evidence ingestion, gallery, transcription, educt, media layers, voice, and reading-image fetch (81 tools). |
| [`reference/mcp-servers/nostr-blossom.md`](reference/mcp-servers/nostr-blossom.md) | Nostr Blossom server — local content-addressed Blossom media sidecar with reference-counted deletes (3 tools). |
| [`reference/mcp-servers/nostr-client.md`](reference/mcp-servers/nostr-client.md) | Nostr Client server — Nostr reads, editor-signed publish (including NIP-34 Git, NIP-100 Kanban, and WoN work records), and Blossom archive/mirror (27 tools). |
| [`reference/mcp-servers/nostr-relay.md`](reference/mcp-servers/nostr-relay.md) | Nostr Relay server — loopback LMDB event archive for allowlisted authors, NIP-34 admitted (4 tools). |
| [`reference/mcp-servers/research.md`](reference/mcp-servers/research.md) | Research server — web retrieval, evidence scoring, run ledger, and paper identity (11 tools). |
| [`reference/mcp-servers/scenarios.md`](reference/mcp-servers/scenarios.md) | Scenarios server — Schwartz/Tetlock pipeline, equity forecast loop, EQM scoring, and MCDA weighting (29 tools). |
| [`reference/mcp-servers/wallet.md`](reference/mcp-servers/wallet.md) | Wallet server — Cashu e-cash + Lightning NWC with mandatory native GPUI spend approval, including WoN settlement verification and approval (11 tools). |
| [`reference/skills/README.md`](reference/skills/README.md) | Registry of 66 skills, 61 template namespaces, and 245 `.j2` resources. |
| [`loop-register.md`](loop-register.md) | Loop audit register — 25 system loops with audit verdicts, three-layer (A/B/C) classifications, INV1–INV6 alignment verdicts, and the change-log ledger. |
| [`reference/kask-settings.md`](reference/kask-settings.md) | Kask settings and environment reference. |
| [`reference/lisp-eval-dialect.md`](reference/lisp-eval-dialect.md) | Sandboxed `lisp_eval` dialect and `form`/`env` contract. |
| [`reference/ontology-bridge.md`](reference/ontology-bridge.md) | Published-vocabulary bridge, exact term resolver, and `onto_anchor` ladder. |
| [`reference/verification-ladder.md#magic-number--hidden-fixed-point-audit`](reference/verification-ladder.md#magic-number--hidden-fixed-point-audit) | Magic-number / hidden-fixed-point audit method (folded into the verification ladder 2026-12-07), the 2026-12-04 term ruling, and the calibration register. |
| [`reference/native-ontologies.md`](reference/native-ontologies.md) | Native-ontologies inventory — 89 pinned files in `sources/SOURCES.lock`, the 310-ruling derived registry, and the ladder tiers in functional terms; companion to `ontology-bridge.md`. |
| [`reference/upstream-rebase-process.md`](reference/upstream-rebase-process.md) | Upstream rebase process and removal principles for the numbered D-seams. |
| [`reference/agent-trap-history.md`](reference/agent-trap-history.md) | Archived `.rules` technical/protocol trap reference (consulted on demand, not context-injected). |

## Diagrams

| Document | Description |
| --- | --- |
| [`DIAGRAMS_INDEX.md`](DIAGRAMS_INDEX.md) | Registry of 77 current `DIAGRAM_ALIGNMENT` records representing 77 unique IDs; 15 records are in the four consolidated diagram files and 62 are inline. |
| [`diagrams/architecture.md`](diagrams/architecture.md) | Cross-cutting architecture diagrams. |
| [`diagrams/kanban.md`](diagrams/kanban.md) | Kata-kanban state machines: task status, move controller, and the goal lifecycle (create → progress → human closure → assessment → current recall). |
| [`diagrams/ui-widgets.md`](diagrams/ui-widgets.md) | Native UI-widget structures. |
| [`diagrams/mcp-dispatch.md`](diagrams/mcp-dispatch.md) | MCP runtime and tool-dispatch flows. |

## Research

| Document | Description |
| --- | --- |
| [`research/d-seam-audit.md`](research/d-seam-audit.md) | D-seam audit ledger — resumable per-seam worklist over the live `DIVERGENCE.md` surface; identity + counts coverage checked by `kask/scripts/check-d-seam-audit-ledger.sh`. |
| [`research/experimentation-reference-model.md`](research/experimentation-reference-model.md) | The experimentation program's reference model: the vary-locally/select-centrally/retain-durably pattern, generalized experiment protocol, locked operator rulings (Q0–Q7), and `DIAG-ARCH-EUREKA-001`. |
| [`research/goal-reference-models.md`](research/goal-reference-models.md) | The goal system's canonical anchor-model record (six anchor models, schema-evolution contract, boundary pins). |
| [`research/kanban-board-reference-models.md`](research/kanban-board-reference-models.md) | Kanban board reference models (Wekan, Planka, Kan, Kanboard — R1–R8 invariants and gap table). |
| [`research/curator-nostr-client-design-2026-11-11.md`](research/curator-nostr-client-design-2026-11-11.md) | Curator Nostr client design authority and key-isolation threat model (D106). |
| [`research/curator-nostr-relay-design-2026-11-11.md`](research/curator-nostr-relay-design-2026-11-11.md) | Curator Nostr loopback relay design authority and admission perimeter (D105). |
| [`research/fork-exclusion-review-2026-11-30.md`](research/fork-exclusion-review-2026-11-30.md) | Fork-principles review and Zed-side exclusion proposals — the D118–D124 decision register for the 2026-11-30 minimal-cost-divergence ruling; §4 rejections recorded to prevent repeat proposals. |
| [`research/logic-skill-benchmark.md`](research/logic-skill-benchmark.md) | `logic` skill routing and gate benchmark (n=16, locked key, two same-family routers); routing mechanics and gate behavior, not end-to-end quality. |
| [`research/pattern-dynamics-skill-design-2026-12-01.md`](research/pattern-dynamics-skill-design-2026-12-01.md) | `patterns` skill design and 2026-12-01 operator rulings: eight-pattern v1 set, envelope-only PD-1..PD-4 gates, measurement tiers, derived-rung ontology promotions. |
| [`research/pattern-dynamics-skill-design-2026-12-01.md#routing-benchmark-folded-2026-12-03`](research/pattern-dynamics-skill-design-2026-12-01.md#routing-benchmark-folded-2026-12-03) | `patterns` skill routing benchmark (folded into the design doc 2026-12-03): n=12, 12/12 blind agreement incl. the SOC/tuned-criticality tripwire; gate receipts via `check-skill-lisp-forms.sh`. |
| [`research/refactor-audit-2026-12-02.md#appendix-refactor-architecture-follow-up-2026-12-03`](research/refactor-audit-2026-12-02.md#appendix-refactor-architecture-follow-up-2026-12-03) | Refactor-architecture follow-up (folded into the audit): C1–C4 executed (commit `da42344`), per-crate anchor inventory, validation evidence, and the C5/C6 + tool-surface next-steps queue. |
| [`research/dunning-kruger-lens.md`](research/dunning-kruger-lens.md) | Dunning lens — metacognitive expertise asymmetry as one failure operator; LOG-1-labeled abductive synthesis, a lens for hypothesis generation, not settled fact. |
| [`research/temporal-bitemporal-and-tbox-reference-models.md`](research/temporal-bitemporal-and-tbox-reference-models.md) | Temporal, bitemporal and TBox-consistency reference models backing `hkask-bridge-ontology` TBox audit and `hkask-memory` temporal-conflict detection; operator-owned own-words stand-ins for publisher-rights works in `zk-ref-open`. |
| [`research/wallet-cashu-lightning-design.md`](research/wallet-cashu-lightning-design.md) | Cashu e-cash + Lightning NWC wallet design authority, key custody, and mandatory GPUI spend-approval threat model (D110). |

## Verification gate

- [x] Seven-field YAML frontmatter (`title`, `audience`, `last_updated`, `version`, `status`, `domain`, `mds_categories`) with normalized canonical `status` (`Active`, `Draft`, or `Proposed`) is present on every Markdown document (`check-docs-frontmatter.sh` green across all 77 Markdown files, 2026-12-05).
- [x] Current-state Mermaid alignment satisfies `DOCUMENTATION_STANDARDS.md` §4 (`76 fences = 76 records = 76 index rows`, zero `TOMBSTONED` table rows, zero inline HTML); 48 records re-verified or re-dated 2026-12-04 (ontology counts, tool/skill/crate inventories, and re-anchored citations corrected), the remaining 28 retain their prior verification dates.
- [x] Internal links target retained documents — zero broken relative links across all Markdown files (re-swept 2026-12-05 after the WoN/rubric recomposition).
- [x] Diagram metadata has unique-ID/location registry parity (76 records, registry dates re-synced to the 2026-12-04 re-verification).
- [x] Citations use full repository-relative paths with `@symbol` anchors where resolvable (re-checked 2026-12-05 for the recomposed WoN/rubric artifacts; the prior full-corpus sweep recorded `0 rotted`, `0 @sym mismatches`, `0 anchor errors`).
- [x] Document count is 79 in the tracked tree (measured 2026-12-07: 78 Markdown + 1 live `principle-constraints.yaml`; the keyring-respawn runbook added one reference doc), under the fewer-than-80 cap lowered 2026-12-01 (working target 70).

## See also

- [`DIVERGENCE.md`](../../DIVERGENCE.md) — authoritative numbered divergence manifest.
- [`diataxis/INDEX.md`](diataxis/INDEX.md) — retained Diataxis sets.
- [`DIAGRAMS_INDEX.md`](DIAGRAMS_INDEX.md) — Mermaid verification registry.
