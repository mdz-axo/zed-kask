---
title: "hKask Diagram Index — Mermaid Verification Registry"
audience: [architects, developers, agents]
last_updated: 2026-12-29
version: "2.21.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [curation, composition]
---

# hKask Diagram Index — Mermaid Verification Registry

This registry is generated from the surviving `DIAGRAM_ALIGNMENT` metadata under `kask/docs/`. As of 2026-12-29 the corpus contains **86 implementation Mermaid fences, 86 active alignment records, and 86 registry table rows** (`check-diagram-registry-parity.sh` 1:1:1 implementation parity): 16 records in the consolidated `diagrams/architecture.md` and 70 inline records. The former standalone UI-widget collection and WoN/Rattle correspondence were folded into surviving documents without retiring their diagram IDs. The 2026-12-17 release-alignment pass registered `DIAG-ARCH-GPUI-ARDIA-001` for the Ardia GPUI baseline in `architecture/zed-host-architecture-plan.md` §2.4; the 2026-12-18 D144 pass extended that same record to the Ardia browser host and ABI in §2.5, removed one unregistered Mermaid fence (its owning document was deleted) and folded the two single-reference server documents into `README.md`; no registered diagram was retired. The 2026-12-09 release-prep pass re-verified the 75 pre-existing records against current structure (regulation/alert/sensor surfaces, the D129 native-only agent surface, skill/template/MCP counts, and the derived-ontology registry), and registered the experimentation read-model diagram now that its plan is implemented. The 2026-12-13 Git-Nostr pass added the relay/editor/Git transport boundary and the pinned dependency lifecycle. The 2026-12-21 source-alignment pass registered `DIAG-RATTLE-LOGICAL-001` and `DIAG-RATTLE-WON-LEAN-001` after correcting their source maps; no registered diagram was retired. The 2026-12-21 logging pass registered `DIAG-LOG-001` for the implemented crash-evidence association path.

Retired diagram records are retained in git history rather than as table rows (including `DIAG-WALLET-001` and `DIAG-WALLET-002` retired 2026-12-09 with the archived Cashu/Lightning wallet design proposal — the live wallet surface is `reference/mcp-servers/wallet.md` + D110 — `DIAG-RF-PM` and `DIAG-RF-PM-PIPELINE-001` retired with `hkask-mcp-prediction-markets` on 2026-11-28, the 8 former tombstoned IDs purged from the active table on 2026-11-18 — `DIAG-ARCH-SPEAKER-IDENT-001`, `DIAG-CAP-004` through `006`, `DIAG-RES-CHUNK-001` through `002`, and `DIAG-RES-CNS-001` through `002` — plus earlier retired diagrams removed with `hkask-event-store`, companies, portfolio, spreadsheet, and swarm surfaces). `architecture/DOCUMENTATION_STANDARDS.md` §3's own lifecycle diagram retains its record `DIAG-STD-001`.

## Consolidated files

| File | Alignment records |
| --- | ---: |
| [`diagrams/architecture.md`](./diagrams/architecture.md) | 16 |
| **Total** | **16** |

## Current metadata registry

Every row below is an actual `(id, location)` metadata pair. Dates and statuses are read from the owning `DIAGRAM_ALIGNMENT` block; no blanket verification date is implied.

| DIAGRAM_ID | Location | Verified date | Status |
| --- | --- | --- | --- |
| `DIAG-ARCH-COMPACTION-001` | [`architecture/compaction-pipeline-spec.md`](./architecture/compaction-pipeline-spec.md) | 2026-12-28 | VERIFIED |
| `DIAG-ARCH-EUREKA-001` | [`research/experimentation-reference-model.md`](./research/experimentation-reference-model.md) | 2026-12-28 | VERIFIED |
| `DIAG-ARCH-GPUI-ARDIA-001` | [`architecture/zed-host-architecture-plan.md`](./architecture/zed-host-architecture-plan.md) | 2026-12-28 | VERIFIED |
| `DIAG-ARCH-LEARNING-LOOP-001` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-ARCH-SKILL-MCP-LISP-001` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-ARTIFACT-001` | [`architecture/standardized-artifact-storage.md`](./architecture/standardized-artifact-storage.md) | 2026-12-28 | VERIFIED |
| `DIAG-BRIDGE-002` | [`diataxis/kask_bridge/reference.md`](./diataxis/kask_bridge/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-BRIDGE-003` | [`diataxis/kask_bridge/reference.md`](./diataxis/kask_bridge/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-BRIDGE-004` | [`diataxis/kask_bridge/reference.md`](./diataxis/kask_bridge/reference.md) | 2026-12-29 | VERIFIED |
| `DIAG-BRIDGE-006` | [`diataxis/kask_bridge/explanation.md`](./diataxis/kask_bridge/explanation.md) | 2026-12-28 | VERIFIED |
| `DIAG-BRIDGE-007` | [`diataxis/kask_bridge/explanation.md`](./diataxis/kask_bridge/explanation.md) | 2026-12-28 | VERIFIED |
| `DIAG-BRIDGE-008` | [`diataxis/kask_bridge/explanation.md`](./diataxis/kask_bridge/explanation.md) | 2026-12-28 | VERIFIED |
| `DIAG-CAP-001` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-CAP-002` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-COND-002` | [`diataxis/hkask-condenser/reference.md`](./diataxis/hkask-condenser/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-COND-003` | [`diataxis/hkask-condenser/reference.md`](./diataxis/hkask-condenser/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-COND-004` | [`diataxis/hkask-condenser/explanation.md`](./diataxis/hkask-condenser/explanation.md) | 2026-12-28 | VERIFIED |
| `DIAG-ERD-CREDENTIAL-RESOLUTION-001` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-FUNCTIONAL-001` | [`architecture/core/co-research-environment.md`](./architecture/core/co-research-environment.md) | 2026-12-29 | VERIFIED |
| `DIAG-IC-017` | [`reference/mcp-servers/README.md`](./reference/mcp-servers/README.md) | 2026-12-28 | VERIFIED |
| `DIAG-INF-004` | [`diataxis/hkask-inference/reference.md`](./diataxis/hkask-inference/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-INF-005` | [`diataxis/hkask-inference/reference.md`](./diataxis/hkask-inference/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-INF-PROVIDER` | [`diataxis/hkask-inference/reference.md`](./diataxis/hkask-inference/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-INF-REF` | [`diataxis/hkask-inference/reference.md`](./diataxis/hkask-inference/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-INF-WIRE` | [`diataxis/hkask-inference/reference.md`](./diataxis/hkask-inference/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-LOG-001` | [`research/logging-reference-models.md`](./research/logging-reference-models.md) | 2026-12-28 | VERIFIED |
| `DIAG-MCPSRV-001` | [`diataxis/hkask-mcp-server/tutorial.md`](./diataxis/hkask-mcp-server/tutorial.md) | 2026-12-28 | VERIFIED |
| `DIAG-MCPSRV-010` | [`diataxis/hkask-mcp-server/reference.md`](./diataxis/hkask-mcp-server/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-MCPSRV-020` | [`diataxis/hkask-mcp-server/reference.md`](./diataxis/hkask-mcp-server/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-MCPSRV-030` | [`diataxis/hkask-mcp-server/reference.md`](./diataxis/hkask-mcp-server/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-MDS-001` | [`architecture/core/MDS.md`](./architecture/core/MDS.md) | 2026-12-29 | VERIFIED |
| `DIAG-MEDIA-PANEL-001` | [`diataxis/media_panel/reference.md`](./diataxis/media_panel/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-MEDIA-PANEL-002` | [`diataxis/media_panel/reference.md`](./diataxis/media_panel/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-MEM-ARCH` | [`architecture/memory-system-specification.md`](./architecture/memory-system-specification.md) | 2026-12-28 | VERIFIED |
| `DIAG-MEM-THERAPY-TOOLS` | [`architecture/memory-system-specification.md`](./architecture/memory-system-specification.md) | 2026-12-26 | VERIFIED |
| `DIAG-MEM-WHO` | [`architecture/memory-system-specification.md`](./architecture/memory-system-specification.md) | 2026-12-28 | VERIFIED |
| `DIAG-NOSTR-GIT-001` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-ONT-001` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-29 | VERIFIED |
| `DIAG-ONT-002` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-26 | VERIFIED |
| `DIAG-PLAN-EXPERIMENTATION-READMODEL-001` | [`reference/mcp-servers/experimentation.md`](./reference/mcp-servers/experimentation.md) | 2026-12-27 | VERIFIED |
| `DIAG-PLAN-NIP100-001` | [`reference/mcp-servers/kata-kanban.md`](./reference/mcp-servers/kata-kanban.md) | 2026-12-28 | VERIFIED |

| `DIAG-PL-MEMORY-ERD` | [`architecture/memory-system-specification.md`](./architecture/memory-system-specification.md) | 2026-12-26 | VERIFIED |
| `DIAG-PL-MEMORY-INGEST` | [`architecture/memory-system-specification.md`](./architecture/memory-system-specification.md) | 2026-12-28 | VERIFIED |
| `DIAG-PL-MEMORY-RECALL` | [`architecture/memory-system-specification.md`](./architecture/memory-system-specification.md) | 2026-12-28 | VERIFIED |
| `DIAG-PROMPT-001` | [`architecture/skills-and-composition.md`](./architecture/skills-and-composition.md) | 2026-12-28 | VERIFIED |
| `DIAG-RATTLE-LOGICAL-001` | [`research/rattle-logical-patterns.md`](./research/rattle-logical-patterns.md) | 2026-12-28 | VERIFIED |
| `DIAG-RATTLE-WON-LEAN-001` | [`research/rattle-logical-patterns.md`](./research/rattle-logical-patterns.md) | 2026-12-28 | VERIFIED |
| `DIAG-REG-002` | [`diataxis/hkask-regulation/reference.md`](./diataxis/hkask-regulation/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-REF-MEDIA-001` | [`research/media-reference-model.md`](./research/media-reference-model.md) | 2026-12-27 | VERIFIED |
| `DIAG-REF-NOSTR-001` | [`research/nostr-reference-model.md`](./research/nostr-reference-model.md) | 2026-12-28 | VERIFIED |
| `DIAG-REF-RESEARCH-001` | [`research/research-reference-model.md`](./research/research-reference-model.md) | 2026-12-28 | VERIFIED |
| `DIAG-REF-SCENARIOS-001` | [`research/scenarios-reference-model.md`](./research/scenarios-reference-model.md) | 2026-12-27 | VERIFIED |
| `DIAG-REF-WALLET-001` | [`research/wallet-reference-model.md`](./research/wallet-reference-model.md) | 2026-12-28 | VERIFIED |
| `DIAG-REG-003` | [`diataxis/hkask-regulation/reference.md`](./diataxis/hkask-regulation/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-REG-004` | [`diataxis/hkask-regulation/reference.md`](./diataxis/hkask-regulation/reference.md) | 2026-12-26 | VERIFIED |
| `DIAG-REG-005` | [`diataxis/hkask-regulation/explanation.md`](./diataxis/hkask-regulation/explanation.md) | 2026-12-28 | VERIFIED |
| `DIAG-REG-006` | [`diataxis/hkask-regulation/explanation.md`](./diataxis/hkask-regulation/explanation.md) | 2026-12-28 | VERIFIED |
| `DIAG-REG-007` | [`diataxis/hkask-regulation/explanation.md`](./diataxis/hkask-regulation/explanation.md) | 2026-12-28 | VERIFIED |
| `DIAG-RF-003` | [`reference/mcp-servers/README.md`](./reference/mcp-servers/README.md) | 2026-12-28 | VERIFIED |
| `DIAG-RF-005` | [`reference/mcp-servers/scenarios.md`](./reference/mcp-servers/scenarios.md) | 2026-12-28 | VERIFIED |
| `DIAG-RF-006` | [`reference/mcp-servers/media.md`](./reference/mcp-servers/media.md) | 2026-12-28 | VERIFIED |
| `DIAG-RF-007` | [`reference/mcp-servers/media.md`](./reference/mcp-servers/media.md) | 2026-12-28 | VERIFIED |
| `DIAG-RF-008` | [`reference/mcp-servers/media.md`](./reference/mcp-servers/media.md) | 2026-12-28 | VERIFIED |
| `DIAG-SEQ-MCP-TOOL-CALL-001` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-SKILL-COMPOSITION-001` | [`architecture/skills-and-composition.md`](./architecture/skills-and-composition.md) | 2026-12-29 | VERIFIED |
| `DIAG-STATE-GOAL-LIFECYCLE` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-STATE-KANBAN-MOVE` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-STATE-TASK-STATUS` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-STD-001` | [`architecture/DOCUMENTATION_STANDARDS.md`](./architecture/DOCUMENTATION_STANDARDS.md) | 2026-12-28 | VERIFIED |
| `DIAG-STOR-002` | [`diataxis/hkask-storage/reference.md`](./diataxis/hkask-storage/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-STOR-003` | [`diataxis/hkask-storage/reference.md`](./diataxis/hkask-storage/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-STOR-005` | [`diataxis/hkask-storage/reference.md`](./diataxis/hkask-storage/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-STOR-007` | [`diataxis/hkask-storage/reference.md`](./diataxis/hkask-storage/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-STOR-008` | [`diataxis/hkask-storage/reference.md`](./diataxis/hkask-storage/reference.md) | 2026-12-26 | VERIFIED |
| `DIAG-TYPES-002` | [`diataxis/hkask-types/reference.md`](./diataxis/hkask-types/reference.md) | 2026-12-09 | VERIFIED |
| `DIAG-TYPES-003` | [`diataxis/hkask-types/reference.md`](./diataxis/hkask-types/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-TYPES-004` | [`diataxis/hkask-types/reference.md`](./diataxis/hkask-types/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-TYPES-005` | [`diataxis/hkask-types/reference.md`](./diataxis/hkask-types/reference.md) | 2026-12-09 | VERIFIED |
| `DIAG-TYPES-006` | [`diataxis/hkask-types/reference.md`](./diataxis/hkask-types/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-TYPES-008` | [`diataxis/hkask-types/reference.md`](./diataxis/hkask-types/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-TYPES-009` | [`diataxis/hkask-types/reference.md`](./diataxis/hkask-types/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-TYPES-010` | [`diataxis/hkask-types/reference.md`](./diataxis/hkask-types/reference.md) | 2026-12-28 | VERIFIED |
| `DIAG-VIZ-CORE` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-VIZ-GRAPH` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-VIZ-KANBAN` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-28 | VERIFIED |
| `DIAG-VIZ-SCENARIOS` | [`diagrams/architecture.md`](./diagrams/architecture.md) | 2026-12-27 | VERIFIED |


Metadata-date distribution: 86 active records, each carrying its own `verified_date`. All 86 active records carry `status: VERIFIED`.

## Preserved memory diagrams

The former standalone memory diagrams remain inline in [`architecture/memory-system-specification.md`](./architecture/memory-system-specification.md) under IDs `DIAG-PL-MEMORY-ERD`, `DIAG-PL-MEMORY-INGEST`, and `DIAG-PL-MEMORY-RECALL`.

## Registry rules

- Active IDs are globally unique; each active Mermaid block has exactly one immediately adjacent `DIAGRAM_ALIGNMENT` record.
- A current-state alignment record carries its own `verified_date`, `verified_against`, and `status`; this registry never substitutes a blanket date.
- The example placeholder `DIAG-<AREA>-<NNN>` in the standards is not a registry ID.
- Operator-retained `status: "Proposed"` documents under `plans/` may contain explicitly conceptual future-state Mermaid without implementation alignment until implementation begins. The parity gate excludes such a fence only when the document states `This is a plan only` and `Implementation is not yet authorized` before its first Mermaid block; the block's conceptual content remains a review judgment.

The governing requirements are in [`architecture/DOCUMENTATION_STANDARDS.md`](./architecture/DOCUMENTATION_STANDARDS.md) §4.

## Reference-model key

Entity refs are resolvable in the sealed `zk-ref-open` corpus (`fine` index);
the `corpus:zk-ref-open::fine:` prefix is elided below. The sealed run is
`e433e6fc6a82ab76303ea318b40145649bc54573a5796238f850e1ec747426b6`
(311,873 passages, recorded in `kask/registry/zk-ref-open/bundle.json`).
The derived-concept registry is code, not a corpus passage count:
`DERIVED_CONCEPTS` has 335 top-level entries on `HEAD`. Citations
marked `commentary` are operator-authorized own-words definitional records that
stand in for their named origin works; the origin works themselves are cited
where resolvable.

| Key | Published reference model and exact citation | `zk-ref-open` entity ref | Treatment |
| --- | --- | --- | --- |
| DIATAXIS | Procida, D. (n.d.). *Diátaxis — a systematic approach to technical documentation*. https://diataxis.fr/ | `utf8-64696174617869732d6672616d65776f726b2e6d64:0` | commentary |
| ASHBY | Ashby, W. R. (1956). *An Introduction to Cybernetics*. Chapman & Hall. | `utf8-61736862792d313935362d69612d7363616e2e706466:0` | registered scan |
| VSM_REVIEW | Aguilar Fernández, M., Patiño Ortiz, J., García Jarquín, B., Fortanell Estrada, P., & Álvarez Cedillo, J. A. (2021). The Viable Systems Model: A Literature Review. | `utf8-626565722d313937322d636172726965722d696a6c7273742d76736d2d7265766965772d323032312e706466:0` | review of Beer's VSM |
| GOOD_REG | Conant, R. C., & Ashby, W. R. (1970). Every good regulator of a system must be a model of that system. *International Journal of Systems Science, 1*(2), 89–97. https://doi.org/10.1080/00207727008920220 | `utf8-636f6e616e742d61736862792d313937302d636172726965722d61727869762d323530382e30363332362e706466:0` | registered carrier is Virgo et al.'s embodied-agent restatement (arXiv:2508.06326) |
| PKO | *Procedural Knowledge Ontology (PKO)*. https://w3id.org/pko | `utf8-706b6f2d706b6f2e74746c:0` | registered vocabulary |
| DATACUBE | W3C (2014). *RDF Data Cube Vocabulary*. https://www.w3.org/TR/vocab-data-cube/ | `utf8-7264662d646174612d637562652d637562652e74746c:0` | registered vocabulary |
| MCP_SPEC | Model Context Protocol contributors (2025). *Model Context Protocol — Tools*. https://modelcontextprotocol.io/ | `utf8-6d63702d737065632e68746d6c:0` | registered specification snapshot |
| MERMAID | Mermaid contributors. *Mermaid diagram syntax*. https://mermaid.js.org/ | `utf8-6d65726d6169642e68746d6c:0` | registered documentation snapshot |
| KANBAN_GUIDE | *Open Guide to Kanban*, Edition 2025.7 (adaptation of The Kanban Guide, May 2025, CC BY-SA 4.0). https://kanbanguides.org/ | `utf8-6b616e62616e2d6f70656e2d67756964652d323032352e706466:0` | registered guide |
| TOYOTA_KATA | Rother, M. (2010). *Toyota Kata: Managing People for Improvement, Adaptiveness and Superior Results*. McGraw-Hill. | `utf8-746f796f74612d6b6174612e68746d6c:0` | registered carrier page |
| NIP100 | Kanbanstr contributors. *NIP-100: Kanban Boards* (`draft`, `optional`). https://github.com/vivganes/kanbanstr/blob/main/NIP-100.md | `utf8-6b616e62616e7374722d6e69702d3130302e6d64:0` | registered draft |
| GOAL_MODELS | zed-kask reference record: `kask/docs/research/goal-reference-models.md`; underlying published anchor: Locke, E. A., & Latham, G. P. (2002). Building a practically useful theory of goal setting and task motivation. *American Psychologist, 57*(9), 705–717. https://doi.org/10.1037/0003-066x.57.9.705 | `utf8-676f616c2d7265666572656e63652d6d6f64656c732e6d64:0` | operator record + resolved DOI |
| LOGGING_MODELS | OpenTelemetry. (n.d.). *Logs Data Model*. https://opentelemetry.io/docs/specs/otel/logs/data-model/; Gerhards, R. (2009). *The Syslog Protocol (RFC 5424)*. https://www.rfc-editor.org/rfc/rfc5424.html; The Crashpad Authors. (n.d.). *Crashpad Overview Design*. https://chromium.googlesource.com/crashpad/crashpad/+/HEAD/doc/overview_design.md; OWASP Cheat Sheet Series. (n.d.). *Logging Cheat Sheet*. https://cheatsheetseries.owasp.org/cheatsheets/Logging_Cheat_Sheet.html | not registered in `zk-ref-open`; research run `30a3c1b4677bf73e` | external primary sources; corpus-sync/operator ruling requested |
| SCENARIO_PLANNING | *Scenario planning* (carrier article for Chermack's method). https://en.wikipedia.org/wiki/Scenario_planning | `utf8-636865726d61636b2d323031312d636172726965722d77696b6970656469612e68746d6c:0` | carrier article |
| SUPERFORECASTING | *The Good Judgment Project* (carrier article) https://en.wikipedia.org/wiki/The_Good_Judgment_Project; Tetlock, P. E., & Gardner, D. (2015). *Superforecasting*. Crown. | `utf8-7465746c6f636b2d676172646e65722d323031352d636172726965722d77696b6970656469612e68746d6c:0` | carrier article |
| BRIER | Brier, G. W. (1950). Verification of forecasts expressed in terms of probability. *Monthly Weather Review, 78*(1), 1–3. https://doi.org/10.1175/1520-0493(1950)078<0001:vofeit>2.0.co;2 | `utf8-62726965722d313935302e706466:0` | registered scan |
| SQLCIPHER | Zetetic LLC. *SQLCipher*. https://github.com/sqlcipher/sqlcipher | `utf8-73716c6369706865722d636172726965722d7265706f2d726561646d652e6d64:0` | registered repository readme |
| SQLITE_VEC | Garcia, A. *sqlite-vec*. https://github.com/asg017/sqlite-vec | `utf8-73716c6974652d7665632e747874:0` | registered documentation |
| RUSQLITE | *rusqlite 0.40.2 documentation*. https://docs.rs/rusqlite/0.40.2/rusqlite/ | `utf8-727573716c6974652d646f63732e68746d6c:0` | registered documentation snapshot |
| DEEP_MODULES | Ousterhout, J. (2018). *A Philosophy of Software Design*. Yaknyam Press; building on Parnas, D. L. (1972). On the criteria to be used in decomposing systems into modules. *Communications of the ACM, 15*(12), 1053–1058. | `utf8-6f7573746572686f75742d706f73642d646565702d6d6f64756c65732e6d64:0` | commentary |
| DATA_SYSTEMS | Kleppmann, M. (2017). *Designing Data-Intensive Applications*. O'Reilly (https://dataintensive.net/); Berenson et al. (1995), *A Critique of ANSI SQL Isolation Levels*; Adya, A. (1999), *Weak Consistency*. | `utf8-646174612d73797374656d732d636f72726563746e6573732d7265666572656e63652d6d6f64656c732e6d64:0` | commentary |
| TEMPORAL | Allen, J. F. (1983). Maintaining knowledge about temporal intervals. *Communications of the ACM, 26*(11), 832–843. https://doi.org/10.1145/182.358434; Snodgrass, R. T., *Developing Time-Oriented Database Applications in SQL*. | `utf8-74656d706f72616c2d626974656d706f72616c2d616e642d74626f782d7265666572656e63652d6d6f64656c732e6d64:0` | commentary |
| WOZNIAK_MEMORY | Woźniak, P. A., Gorzelańczyk, E. J., & Murakowski, J. A. (1995). Two components of long-term memory. *Acta Neurobiologiae Experimentalis, 55*(4). https://doi.org/10.55782/ane-1995-1090 | `utf8-776f7a6e69616b2d676f727a656c616e637a796b2d313939352d74776f2d636f6d706f6e656e74732e706466:0` | CC BY 4.0; registered 2026-12-09 |
| NEIL_ANALYTIC_RUBRIC | Neil, Battaglia & De Vincenzi Zemborain (2022). *Marco metodológico para el diseño de rúbricas analíticas*, EDUTEC 80. https://doi.org/10.21556/edutec.2022.80.2425 | `utf8-6e65696c2d6261747461676c69612d646576696e63656e7a692d323032322d72756272696361732d616e616c6974696361732e6d64:0` | commentary; origin requires attribution/no alteration; no diagram segment |
| MESSIER_RUBRICS | Messier (2022). *Rubrics*. UIC CATE. | `utf8-6d6573736965722d323032322d727562726963732e6d64:0` | commentary; origin CC BY-NC 4.0; no diagram segment |

## Source-to-model map

One row per diagram. `code-only` means no published reference model is cited
for that segment (never fabricated); `gap: operator ruling required` marks a
segment that needs a model the corpus does not register. Relationship
vocabulary: `implements`, `constrained-by`, `derived-from`.

| Diagram | Segment | Code (`file:line`) | Reference model(s) | Relationship |
| --- | --- | --- | --- | --- |
| DIAG-ARCH-COMPACTION-001 | budget → pre-shrink → segment/merge pipeline | `crates/agent/src/thread.rs:3955@Thread::compact` | DEEP_MODULES | constrained-by |
| DIAG-ARCH-EUREKA-001 | orient → route → fund → execute → resolve cycle | `kask/mcp-servers/hkask-mcp-experimentation/src/hkask_mcp_experimentation.rs:35` | GOAL_MODELS, SCENARIO_PLANNING | derived-from |
| DIAG-ARCH-GPUI-ARDIA-001 | Ardia replacement baseline, identity bindings, browser host, and app ABI | `Cargo.toml:1231`; `crates/ardia_browser/src/ardia_browser.rs:28-64`; `crates/zed_ardia_host/src/lib.rs:77-109` | code-only — no published reference model cited | — |
| DIAG-ARCH-LEARNING-LOOP-001 | observe → review → propose → verify feedback | `crates/agent/src/tools/skill_tool.rs:194` | GOOD_REG, TOYOTA_KATA | derived-from |
| DIAG-ARCH-SKILL-MCP-LISP-001 | skill body ↔ MCP tools ↔ Lisp instruments | `crates/agent/src/tools/skill_tool.rs:194` | PKO, MCP_SPEC | constrained-by |
| DIAG-ARTIFACT-001 | data-root vs artifact-root layout | `kask/crates/hkask-types/src/agent_paths.rs:63-75` | code-only — no published reference model cited | — |
| DIAG-BRIDGE-002 | 14-entry server registry | `kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534` | MCP_SPEC, DEEP_MODULES | constrained-by |
| DIAG-BRIDGE-003 | Kask settings composition | `kask/crates/kask_bridge/src/settings.rs:37-99` | code-only — no published reference model cited | — |
| DIAG-BRIDGE-004 | BuiltinMcpServer allowlists | `kask/crates/kask_bridge/src/mcp_servers/catalog.rs:5-21` | MCP_SPEC | constrained-by |
| DIAG-BRIDGE-006 | deferred composition and fallback identity | `crates/zed/src/main.rs:1436-1451` | code-only — no published reference model cited | — |
| DIAG-BRIDGE-007 | shared store/hook installation | `crates/zed/src/main.rs:1684-1800` | SQLCIPHER, DATA_SYSTEMS | constrained-by |
| DIAG-BRIDGE-008 | NIP-34 signing/relay metadata ↔ Git object transport | `crates/util/src/command.rs`; `crates/git/src/repository.rs`; `kask/crates/kask_bridge/src/nostr_signing.rs`; `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs` | code-only — no published reference model cited | — |
| DIAG-CAP-001 | tool-port types and runaway cap | `kask/crates/hkask-mcp/src/tool_port.rs:26-65` | GOOD_REG | constrained-by |
| DIAG-CAP-002 | metering/dispatch flow | `kask/crates/hkask-mcp/src/runtime.rs:1946,1989,2157` | GOOD_REG, MCP_SPEC | constrained-by |
| DIAG-COND-002 | condenser types/profile routing | `kask/crates/hkask-condenser/src/types.rs:27-82` | DEEP_MODULES | constrained-by |
| DIAG-COND-003 | engine/algorithm trait and vault | `kask/crates/hkask-condenser/src/engine.rs:22` | DEEP_MODULES | constrained-by |
| DIAG-COND-004 | compression + spillover bridge | `kask/crates/kask_bridge/src/condenser_bridge.rs:42-125` | code-only — no published reference model cited | — |
| DIAG-ERD-CREDENTIAL-RESOLUTION-001 | credential requirement → context resolution | `kask/crates/hkask-mcp-server/src/server/credentials.rs:1-80` | code-only — no published reference model cited | — |
| DIAG-FUNCTIONAL-001 | ask-trigger, on-demand skills, and D58 goal lifecycle | `crates/agent/src/templates/system_prompt.hbs`; `kask/mcp-servers/hkask-mcp-kata-kanban/src/hkask_mcp_kata_kanban.rs:451,499,540` | code-only — no published reference model cited | — |
| DIAG-IC-017 | kanban server/service/store/goal model | `kask/mcp-servers/hkask-mcp-kata-kanban/src/hkask_mcp_kata_kanban.rs:21-45` | KANBAN_GUIDE, GOAL_MODELS | constrained-by |
| DIAG-INF-004 | child → IPC → registry inference | `kask/crates/hkask-inference/src/hkask_inference.rs:219-291` | MCP_SPEC | constrained-by |
| DIAG-INF-005 | capability routing and media provider selection | `kask/crates/hkask-inference/src/hkask_inference.rs:179-417` | GOOD_REG | constrained-by |
| DIAG-INF-PROVIDER | provider/config descriptors | `kask/crates/hkask-inference/src/config.rs:38-158` | code-only — no published reference model cited | — |
| DIAG-INF-REF | inference client/port surface | `kask/crates/hkask-inference/src/config.rs:38-158` | MCP_SPEC | constrained-by |
| DIAG-INF-WIRE | newline-delimited inference request/response | `kask/crates/hkask-inference/src/hkask_inference.rs:101-110` | MCP_SPEC | constrained-by |
| DIAG-LOG-001 | text logs + panic hook + hang journal + Ardia pending dumps → shared JSONL evidence | `crates/zlog/src/jsonl.rs:21`; `crates/zlog/src/crash_evidence.rs:68`; `crates/zed/src/reliability/crash_evidence.rs:10`; `crates/zed/src/main.rs:357`; `crates/zed/src/reliability/hang_detection/incident_log.rs:31` | LOGGING_MODELS | derived-from |
| DIAG-MCPSRV-001 | server scaffold → typed tool → run | `kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:38-50` | MCP_SPEC | constrained-by |
| DIAG-MCPSRV-010 | server context and credential requirements | `kask/crates/hkask-mcp-server/src/server/context.rs:1-80` | MCP_SPEC | constrained-by |
| DIAG-MCPSRV-020 | crate-root execution and result envelope | `kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:367-467` | MCP_SPEC | constrained-by |
| DIAG-MCPSRV-030 | stdio bootstrap and credential resolution | `kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:44-57` | MCP_SPEC | constrained-by |
| DIAG-MDS-001 | editor process vs 14 built-in MCP child processes (13 workspace + external Ardia) | `crates/zed/src/main.rs:571-572` | MCP_SPEC, VSM_REVIEW | derived-from |
| DIAG-MEDIA-PANEL-001 | panel/viewer/request-lifecycle structure | `crates/media_panel/src/media_panel.rs:97-118` | code-only — no published reference model cited | — |
| DIAG-MEDIA-PANEL-002 | request epoch state machine | `crates/media_panel/src/media_viewer/gallery.rs:16-120` | code-only — no published reference model cited | — |
| DIAG-MEM-ARCH | editor/bridge/memory/storage lanes | `kask/crates/kask_bridge/src/memory.rs:86-119` | SQLCIPHER, SQLITE_VEC, DATA_SYSTEMS, WOZNIAK_MEMORY | constrained-by |
| DIAG-MEM-THERAPY-TOOLS | therapy tools → curator.db | `kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:941` | PKO | constrained-by |
| DIAG-MEM-WHO | public/private memory access boundaries | `kask/crates/kask_bridge/src/memory/ingest.rs:211-555` | SQLCIPHER | constrained-by |
| DIAG-NOSTR-GIT-001 | Rust-native nostr:// resolution → verified clone URLs → Git object store | `kask/crates/hkask-git-nostr/src/hkask_git_nostr.rs`; `kask/mcp-servers/hkask-mcp-nostr-client/src/server/repository.rs`; `crates/util/src/command.rs` | code-only — no published reference model cited | — |
| DIAG-ONT-001 | bridge crate and dependent set | `kask/crates/hkask-bridge-ontology/src/hkask_bridge_ontology.rs:91-110` | DATACUBE, PKO | constrained-by |
| DIAG-ONT-002 | dual-axis/domain-supplement dispatch | `kask/crates/hkask-bridge-ontology/src/axis.rs:150-293` | DATACUBE, PKO | constrained-by |
| DIAG-PLAN-EXPERIMENTATION-READMODEL-001 | store/read model/review and selection invariants | `kask/crates/hkask-experimentation/src/read_model.rs:79` | DEEP_MODULES, DATA_SYSTEMS | constrained-by |
| DIAG-PLAN-NIP100-001 | NIP-100 export/publish topology (implemented) and Proposed Phase 2 boundary | `kask/crates/hkask-kanban-nostr/Cargo.toml:1-40` | NIP100, KANBAN_GUIDE | constrained-by |

| DIAG-PL-MEMORY-ERD | hmems/embeddings/links schema | `kask/crates/hkask-storage/src/core/sql/schema.sql:1-29` | SQLCIPHER, DATA_SYSTEMS | constrained-by |
| DIAG-PL-MEMORY-INGEST | turn ingestion phases | `kask/crates/kask_bridge/src/memory/ingest.rs:211-555` | SQLCIPHER, SQLITE_VEC | constrained-by |
| DIAG-PL-MEMORY-RECALL | semantic + keyword recall fusion | `kask/crates/kask_bridge/src/context_injector.rs:275-560` | SQLITE_VEC | constrained-by |
| DIAG-PROMPT-001 | base/Curator/Steer prompt surfaces | `crates/agent/src/templates.rs:42-100` | code-only — no published reference model cited | — |
| DIAG-RATTLE-LOGICAL-001 | source-supported obligation/check/evidence map (static research trace) | `https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#L7-L10`; `https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L4-L15`; `https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L342-L372`; `https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/backend/refinement/README.md#L3-L38` | code-only — no published reference model cited | — |
| DIAG-RATTLE-WON-LEAN-001 | contract/proof/artifact/recheck source trace with carried-part limits | `https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L3-L5`; `https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/programs/separate/a/proofs/Lib.antt#L21-L22`; `https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L18-L52`; `https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L13-L16` | code-only — no published reference model cited | — |
| DIAG-REG-002 | signal declaration and sensor registration | `kask/crates/hkask-regulation/src/sensor_provider.rs:63-107` | ASHBY, GOOD_REG | constrained-by |
| DIAG-REG-003 | cybernetics loop composition | `kask/crates/hkask-regulation/src/cybernetics_loop.rs:737,540,596` | ASHBY, GOOD_REG | constrained-by |
| DIAG-REG-004 | typed dispositions and escalation data | `kask/crates/hkask-regulation/src/loops/actions.rs:14-129` | VSM_REVIEW, GOOD_REG | derived-from |
| DIAG-REG-005 | sense → compare → compute → act | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:387-677` | ASHBY, VSM_REVIEW | derived-from |
| DIAG-REG-006 | board/live/archive delivery and cadence | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:693-900` | ASHBY, GOOD_REG | constrained-by |
| DIAG-REG-007 | inference resilience observation and gaps | `kask/crates/hkask-regulation/src/inference_resilience.rs:49-79` | GOOD_REG | constrained-by |
| DIAG-RF-003 | forecast math primitives | `kask/crates/hkask-forecast/src/hkask_forecast.rs:69-192` | SUPERFORECASTING, BRIER | constrained-by |
| DIAG-RF-005 | scenario tool pipeline | `kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs:1-80` | SCENARIO_PLANNING, SUPERFORECASTING, BRIER | derived-from |
| DIAG-RF-006 | media server registration/dispatch | `kask/mcp-servers/hkask-mcp-media/src/hkask_mcp_media.rs:297,554,635` | SQLCIPHER | constrained-by |
| DIAG-RF-007 | gallery scan/asset lifecycle | `kask/mcp-servers/hkask-mcp-media/src/gallery/store.rs:151-180` | DATA_SYSTEMS | constrained-by |
| DIAG-RF-008 | asset presence/analysis state machine | `kask/mcp-servers/hkask-mcp-media/src/gallery/store.rs:788-903` | DATA_SYSTEMS | constrained-by |
| DIAG-SEQ-MCP-TOOL-CALL-001 | enabled tools → runtime → envelope | `crates/agent/src/thread.rs:6250@Thread::run_tool` | MCP_SPEC, GOOD_REG | constrained-by |
| DIAG-SKILL-COMPOSITION-001 | 73-skill dependency composition, including `code-simplifier`, `tech-debt-audit`, `zotero`, and `listening` coverage | `crates/agent_skills/build.rs:61-125`; `.agents/skills/code-simplifier/SKILL.md`; `.agents/skills/tech-debt-audit/SKILL.md` | PKO, DIATAXIS | derived-from |
| DIAG-STATE-GOAL-LIFECYCLE | create → closure → assessment → recall | `kask/crates/hkask-kata-kanban/src/kanban/types/goal.rs:26` | GOAL_MODELS | constrained-by |
| DIAG-STATE-KANBAN-MOVE | optimistic move/controller states | `crates/hkask-kanban-widget/src/move_controller.rs:124-260` | KANBAN_GUIDE | constrained-by |
| DIAG-STATE-TASK-STATUS | Backlog→Ready→InProgress→Review→Done | `kask/crates/hkask-types/src/kanban_status.rs:24` | KANBAN_GUIDE | constrained-by |
| DIAG-STD-001 | documentation lifecycle states | `kask/docs/architecture/DOCUMENTATION_STANDARDS.md:51-182` | DIATAXIS | constrained-by |
| DIAG-STOR-002 | driver-store macro and typed CRUD | `kask/crates/hkask-storage/src/core/store_macros.rs:44-86` | DATA_SYSTEMS, RUSQLITE | constrained-by |
| DIAG-STOR-003 | open/registry/lease/pool flow | `kask/crates/hkask-storage/src/core/connection.rs:361-411` | SQLCIPHER, DATA_SYSTEMS | constrained-by |
| DIAG-STOR-005 | passphrase/pool verification sequence | `kask/crates/hkask-storage/src/core/connection.rs:701-726` | SQLCIPHER | constrained-by |
| DIAG-STOR-007 | inventory preview/confirm maintenance | `kask/crates/hkask-storage/src/maintenance_inventory.rs:57-101` | DATA_SYSTEMS | constrained-by |
| DIAG-STOR-008 | core schema | `kask/crates/hkask-storage/src/core/sql/schema.sql:1-29` | DATA_SYSTEMS | constrained-by |
| DIAG-TYPES-002 | agent path composition | `kask/crates/hkask-types/src/agent_paths.rs:12-26` | code-only — no published reference model cited | — |
| DIAG-TYPES-003 | port traits and re-exports | `kask/crates/hkask-types/src/ports.rs:7-23` | PKO | constrained-by |
| DIAG-TYPES-004 | crate module inventory | `kask/crates/hkask-types/src/hkask_types.rs:7-53` | code-only — no published reference model cited | — |
| DIAG-TYPES-005 | artifact-root resolution | `kask/crates/hkask-types/src/agent_paths.rs:42-46` | code-only — no published reference model cited | — |
| DIAG-TYPES-006 | inference/memory/regulation ports | `kask/crates/hkask-types/src/ports/inference_port.rs:115-183` | PKO, MCP_SPEC | constrained-by |
| DIAG-TYPES-008 | OCR health snapshot → regulation | `kask/crates/hkask-types/src/ocr_health.rs:1-71` | GOOD_REG | constrained-by |
| DIAG-TYPES-009 | span/record/category event flow | `kask/crates/hkask-types/src/event.rs:15-28` | TEMPORAL | derived-from |
| DIAG-TYPES-010 | inference IPC wire shapes | `kask/crates/hkask-ipc-wire/src/inference_ipc.rs:1-47` | MCP_SPEC | constrained-by |
| DIAG-VIZ-CORE | viz-core block renderers | `crates/hkask-viz-core/src/hkask_viz_core.rs:355` | MERMAID | constrained-by |
| DIAG-VIZ-GRAPH | graph widget structure | `crates/hkask-graph-widget/src/block.rs:1-80` | SCENARIO_PLANNING, MERMAID | constrained-by |
| DIAG-VIZ-KANBAN | kanban widget structure | `crates/hkask-kanban-widget/src/block.rs:22-154` | KANBAN_GUIDE, MERMAID | constrained-by |
| DIAG-VIZ-SCENARIOS | scenarios widget structure | `crates/hkask-viz-core/src/scenarios/block.rs:28-110` | SCENARIO_PLANNING, SUPERFORECASTING | constrained-by |
