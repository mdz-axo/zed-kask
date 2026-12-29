---
title: "zed-kask Documentation"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-29
version: "3.1.4"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# zed-kask Documentation

> **zed-kask** is a **minimal-cost divergence** fork of the
> [Zed editor](https://zed.dev) with the hKask agent platform compiled
> in-process. The agent runtime, skills, Regulation nervous system, and
> sovereign memory are native editor surfaces. Thirteen managed workspace MCP
> servers run as child processes over stdio under the governed `McpRuntime`
> (D3), alongside the external Ardia browser built-in.

## Quick navigation (30-second entry points)

| If you need to… | Start here |
| --- | --- |
| Understand the fork architecture and crate layout | [`architecture/zed-host-architecture-plan.md`](architecture/zed-host-architecture-plan.md) · [`DIVERGENCE.md`](../../DIVERGENCE.md) |
| Author or review docs under project standards | [`architecture/DOCUMENTATION_STANDARDS.md`](architecture/DOCUMENTATION_STANDARDS.md) · [`architecture/core/MDS.md`](architecture/core/MDS.md) |
| Look up an MCP server or tool contract | [`reference/mcp-servers/README.md`](reference/mcp-servers/README.md) |
| Inspect skills, prompts, or `lisp_eval` gates | [`architecture/skills-and-composition.md`](architecture/skills-and-composition.md) · [`reference/lisp-eval-dialect.md`](reference/lisp-eval-dialect.md) |
| Check settings, storage paths, or testing rules | [`reference/kask-settings.md`](reference/kask-settings.md) · [`architecture/standardized-artifact-storage.md`](architecture/standardized-artifact-storage.md) · [`reference/testing-protocol.md`](reference/testing-protocol.md) |

## Current state

| Surface | Current inventory | Authority |
| --- | ---: | --- |
| Documentation corpus | **73 files: 72 Markdown + 1 YAML** | `find kask/docs -type f` |
| MCP fleet | **13 workspace servers / 279 tools + external Ardia** | `kask/scripts/build/mcp-servers.txt`; `BUILT_IN_MCP_SERVERS`; `mcp-servers-external.txt`; `tool_surface_pin!` |
| Embedded browser | **Ardia host + external `ardia mcp`** | `crates/zed_ardia_host/src/lib.rs`; `crates/zed/src/zed/app_menus.rs:61`; `crates/zed/src/zed.rs:418-423,618-636`; `kask/crates/kask_bridge/src/settings.rs:205-213` |
| Skills | **73 skills / 9 core** | `.agents/skills/*/SKILL.md`; `crates/agent_skills/build.rs` |
| Prompt templates | **255 `.j2` / 65 namespaces** | `kask/registry/templates/` |
| Diataxis sets | **12 artifacts / 8 sets** | [Diataxis map](#diataxis-map) |
| Diagram records | **86 current records / 86 unique IDs** | [`DIAGRAMS_INDEX.md`](DIAGRAMS_INDEX.md) |
| Loop register | **21 current records (20 live + L20 retired); 4 historical-only IDs** | [`loop-register.md`](loop-register.md) |
| Derived ontology registry | **335 derived concepts on `HEAD`** | `kask/crates/hkask-bridge-ontology/src/derived.rs` (335 top-level `DerivedConcept` entries) |
| D-seam register | **D1–D148 (97 active + 14 removal records + 3 RETIRED marker rows = 114 live rows; 34 retired numbers; 50 banned upstream crates)** | [`DIVERGENCE.md`](../../DIVERGENCE.md); `check-d-seam-audit-ledger.sh`; `check-banned-crates.sh` |
| `zk-ref-open` alignment | **Sealed run `e433e6fc…` / 311,873 passages (0 post-seal source deltas)** | [`kask/registry/zk-ref-open/bundle.json`](../../kask/registry/zk-ref-open/bundle.json); `accepted_sources` raw-hash census |

**Corpus size (measured 2026-12-29):** 73 files total under `find kask/docs -type f | wc -l` — 72 Markdown documents plus the live [`architecture/principle-constraints.yaml`](architecture/principle-constraints.yaml) inventory, under the fewer-than-80 cap (working target 70). Three operator-retained `Proposed` plans remain under `plans/`; active-document folds reduced the tree without deleting open work.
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
| [`plans/skill-maintenance-audit-plan-2026-12-25.md`](plans/skill-maintenance-audit-plan-2026-12-25.md) | **Proposed audit plan.** Cross-cutting skill, template, Lisp, Lean, and supporting Rust module audit findings and prioritized remediation batches. |

## Architecture

| Document | Description |
| --- | --- |
| [`zed-host-architecture-plan.md`](architecture/zed-host-architecture-plan.md) | **Canonical architecture** — composition root, current crate inventory, 14-built-in load set (13 workspace packages plus external Ardia), and §15 private-inference/memory-privacy contract. |
| [`standardized-artifact-storage.md`](architecture/standardized-artifact-storage.md) | **D28** — canonical path layout for persistent Kask databases (`data_dir`) and visible artifacts (`artifacts_dir`). |
| [`memory-system-specification.md`](architecture/memory-system-specification.md) | Dual-lane `curator.db` + `curator-private.db`, INT8 vector schema, ingestion, recall, consolidation, decay, hygiene, and sovereignty. |
| [`skills-and-composition.md`](architecture/skills-and-composition.md) | **Agent system and skill registry** — prompt surfaces, skill anatomy and injection, composition, the 73-skill registry, 255 templates, and compact-Curator verification. |
| [`core/co-research-environment.md`](architecture/core/co-research-environment.md) | **Thesis charter and functional interaction contract** — identity, anatomy, lineage, the collaboration test, and the user–Curator dyad levels folded from the former functional-interaction specification (§9; four-moves retired 2026-10-31). |
| [`compaction-pipeline-spec.md`](architecture/compaction-pipeline-spec.md) | Three entry points and the always-succeed, deterministic-stage-first compaction contract. |
| [`longitudinal-agent-harness-bindings.md`](architecture/longitudinal-agent-harness-bindings.md) | Runtime authority, memory legibility, and non-delegable human PI closure mapped to Adoption Bar Conditions 2, 3, and 6. |
| [`repair-program.md`](architecture/repair-program.md) | Current repair register and open work; the former mixed plan was recomposed here. |
| [`core/PRINCIPLES.md`](architecture/core/PRINCIPLES.md) | Architecture principles P1–P12. |
| [`core/magna-carta.md`](architecture/core/magna-carta.md) | Four sovereignty principles and their `principle-constraints.yaml` enforcement ledger. |
| [`core/magnifica-humanitas.md`](architecture/core/magnifica-humanitas.md) | Values charter grounding P1–P12 in human dignity. |
| [`core/source-driven-practice.md`](architecture/core/source-driven-practice.md) | Two-stratum pragmatic source-driven development contract (Stratum 1 reference models + Stratum 2 version-pinned APIs, conflict surfacing, retrieval safety). |
| [`core/MDS.md`](architecture/core/MDS.md) | Five-category taxonomy, composition crates, and the 14-built-in registry (13 workspace packages plus external Ardia). |
| [`DOCUMENTATION_STANDARDS.md`](architecture/DOCUMENTATION_STANDARDS.md) | Metadata, lifecycle, Mermaid alignment, citation, condensation, and writing standards. |

## Reference

| Document | Description |
| --- | --- |
| [`reference/testing-protocol.md`](reference/testing-protocol.md) | Expectation contracts, test layers, bounded proofs, WoN/rubric verification, the almost.green CTest adapter, and the consolidated shared test-harness framework/composition rules. |
| [dme-harness README](../crates/dme-harness/README.md) | Rust direct-model-edit instrument: probe, contrast, convert, GGUF edit, rank-one LoRA adapter, and summary modes; optional `dme-capture`; Lisp decision gates. Its process authority is the [`direct-model-edit` skill](../../.agents/skills/direct-model-edit/SKILL.md). |
| [WoN protocol and schemas](../crates/hkask-won/schemas/README.md) | WoN v1 event kinds, work/assessment flow, rubric execution, signed DM return, settlement rows, and verification. |
| [Rubric runtime data contracts](../../.agents/skills/elicit-rubric/data-contracts.md) | `elicit-rubric` authoring contracts mapped to the `hkask-rubric` runtime subset. |
| [`reference/verification-ladder.md`](reference/verification-ladder.md) | Presence, liveness, truth, grounding, and binding rungs; provenance lattice; open gaps; the Dunning lens as a hypothesis generator for independent verification; magic-number audit. |
| [`reference/regulation-spans.md`](reference/regulation-spans.md) | Regulation tracing, persisted records, and actual MCP outcome paths. |
| [`reference/agent-trap-history.md`](reference/agent-trap-history.md) | Retired `.rules` trap reference and the live keyring-respawn runbook. Consult on demand; it is not binding current guidance. |
| Native Zed debugger tools | `debug_inspect`, `debug_breakpoints`, and `debug_session` over Zed's DAP stack (D148), with `diagnose`/`bug-hunt` skill integration and live CodeLLDB verification. |
| [`reference/mcp-servers/README.md`](reference/mcp-servers/README.md) | **MCP registry — 13 servers, 279 tools**, common patterns, per-server pin sites, and the forecasting stack. |
| [`reference/mcp-servers/corpus.md`](reference/mcp-servers/corpus.md) | Corpus server — process → output pipeline (20 tools). |
| [`reference/mcp-servers/curator.md`](reference/mcp-servers/curator.md) | Curator server — sovereign memory, regulation readback, algedonic log (19 tools). |
| [`reference/mcp-servers/experimentation.md`](reference/mcp-servers/experimentation.md) | Experimentation server — registry, continuation, derived stages, review snapshots (10 tools). |
| [`reference/mcp-servers/git-nostr.md`](reference/mcp-servers/git-nostr.md) | Git Nostr server — managed Rust-native NIP-34 lifecycle, write path, receipts, backup/restore (24 tools). |
| [`reference/mcp-servers/kata-kanban.md`](reference/mcp-servers/kata-kanban.md) | Kata-kanban server — boards, NIP-100 import/export, and canonical goals (29 tools). |
| [`reference/mcp-servers/media.md`](reference/mcp-servers/media.md) | Media server — research evidence, gallery, transcription, educt, media layers, voice (81 tools). |
| [`reference/mcp-servers/nostr-blossom.md`](reference/mcp-servers/nostr-blossom.md) | Nostr Blossom sidecar — content-addressed media with reference-counted deletes (3 tools). |
| [`reference/mcp-servers/nostr-client.md`](reference/mcp-servers/nostr-client.md) | Nostr Client — reads, editor-signed publishing, NIP-34/NIP-100/WoN, Blossom archive/mirror (31 tools). |
| [`reference/mcp-servers/nostr-relay.md`](reference/mcp-servers/nostr-relay.md) | Nostr Relay — loopback LMDB archive for allowlisted authors plus a separate Following cache (6 tools). |
| [`reference/mcp-servers/research.md`](reference/mcp-servers/research.md) | Research server — retrieval, evidence scoring, run ledger, paper identity (11 tools). |
| [`reference/mcp-servers/scenarios.md`](reference/mcp-servers/scenarios.md) | Scenarios server — Schwartz/Tetlock pipeline, equity forecasts, EQM, MCDA (28 tools). |
| [`reference/mcp-servers/wallet.md`](reference/mcp-servers/wallet.md) | Wallet server — Cashu e-cash + Lightning NWC with native spend approval and WoN settlement (11 tools). |
| [`reference/mcp-servers/zotero.md`](reference/mcp-servers/zotero.md) | Zotero server — Local/Web API v3 search, PDF annotations, citations, partitioned delta sync, and D10 `zk-ref-open` manifest publishing (6 tools). |
| [`loop-register.md`](loop-register.md) | Current loop index plus historical audit evidence — 25 numbered IDs across the audit history, with 21 current detailed records (L20 retired) and L13/L18/L19/L22 retained only in the historical audit tables. |
| [`reference/kask-settings.md`](reference/kask-settings.md) | Kask settings and environment reference. |
| [`reference/lisp-eval-dialect.md`](reference/lisp-eval-dialect.md) | Sandboxed `lisp_eval` dialect and `form`/`env` contract. |
| [`reference/ontology-bridge.md`](reference/ontology-bridge.md) | Published-vocabulary bridge, exact term resolver, `onto_anchor` ladder, native inventory, 89 pinned source files, and 335 derived concepts on `HEAD`. |
| [`reference/upstream-rebase-process.md`](reference/upstream-rebase-process.md) | Upstream rebase process and removal principles for numbered D-seams. |

## Diagrams

| Document | Description |
| --- | --- |
| [`DIAGRAMS_INDEX.md`](DIAGRAMS_INDEX.md) | Registry of 86 records / 86 unique IDs: 16 in `diagrams/architecture.md` and 70 inline. |
| [`diagrams/architecture.md`](diagrams/architecture.md) | Consolidated cross-cutting architecture, ontology, credential, skill/MCP/Lisp, learning-loop, MCP-dispatch, UI-widget, task/move-controller, and goal-lifecycle diagrams. |

## Research

| Document | Description |
| --- | --- |
| [`research/corpus-storage-reference-models.md`](research/corpus-storage-reference-models.md) | Reference models for corpus chunking, quantization, sealing, and storage classes across vector-search and embedded-DB literature. |
| [`research/distributed-causal-network-reference-models.md`](research/distributed-causal-network-reference-models.md) | Lamport, Demers, Shapiro, Geiger, Olsson, Easley & Kleinberg commentary for distributed causal networks, Nostr web-of-trust listening, and cascade analysis; D10 `operator_owned`. |
| [`research/d-seam-audit.md`](research/d-seam-audit.md) | Resumable per-seam worklist over the live `DIVERGENCE.md` surface; coverage checked by `kask/scripts/check-d-seam-audit-ledger.sh`. |
| [`research/experimentation-reference-model.md`](research/experimentation-reference-model.md) | Vary-locally/select-centrally/retain-durably pattern, locked decisions, CNS map, and P8 execution records. |
| [`research/goal-reference-models.md`](research/goal-reference-models.md) | Goal-system anchor models, schema-evolution contract, and boundary pins. |
| [`research/logging-reference-models.md`](research/logging-reference-models.md) | Published logging/crash-evidence anchors, measured dump evidence, and the proposed targeted recomposition. |
| [`research/kanban-board-reference-models.md`](research/kanban-board-reference-models.md) | Wekan, Planka, Kan, and Kanboard reference models; R1–R8 invariants and gaps. |
| [`research/sakanacode-loop-composition-reference-model.md`](research/sakanacode-loop-composition-reference-model.md) | Operator-elevated design authority for the agent-to-model loop recomposition. |
| [`research/temporal-bitemporal-and-tbox-reference-models.md`](research/temporal-bitemporal-and-tbox-reference-models.md) | Temporal, bitemporal, and TBox-consistency models backing memory and ontology audit. |
| [`research/source-driven-development-reference-models.md`](research/source-driven-development-reference-models.md) | Practitioner origin, homonym disambiguation, and four published engineering lineages behind pragmatic source-driven development. |
| [`research/media-reference-model.md`](research/media-reference-model.md) | Quilted reference model for the Media MCP server (transcript-linked media, OMC/OTIO provenance, time-keyed layers, gallery & biometric consent). |
| [`research/neurosymbolic-master-loop-reference-model.md`](research/neurosymbolic-master-loop-reference-model.md) | Reference model for the neurosymbolic master loop and deterministic/probabilistic region routing. |
| [`research/nostr-reference-model.md`](research/nostr-reference-model.md) | Quilted reference model for the four Nostr MCP servers (key custody, client, local relay, Git-Nostr, Blossom sidecar). |
| [`research/research-reference-model.md`](research/research-reference-model.md) | Quilted reference model for the Research MCP server (RRF search, 3-layer SSRF extraction, scholarly resolution, evidence ledger). |
| [`research/scenarios-reference-model.md`](research/scenarios-reference-model.md) | Quilted reference model for the Scenarios MCP server (Schwartz/Chermack framing, MAIA bridge, Tetlock Bayesian trees, EQMs, MCDA). |
| [`research/wallet-reference-model.md`](research/wallet-reference-model.md) | Quilted reference model for the Wallet MCP server (editor custody, native GPUI approval, Cashu NUTs, NWC, NIP-61 nutzaps, WoN settlement). |
| [`research/rattle-logical-patterns.md`](research/rattle-logical-patterns.md) | Rattle logical verification patterns plus the consolidated ACN/WoN agreed-outcome framing and bounded Lean–Rust source-to-model correspondence lessons (research record, not adoption). |
| [`.agents/skills/patterns/SKILL.md`](../../.agents/skills/patterns/SKILL.md) | `patterns` skill — eight-pattern set, PD gates, measurement tiers, and routing benchmark. |

## Diataxis map

The retained set is **12 artifacts across 8 cross-cutting sets**. Per-crate
how-to procedures live in each set's reference under `Procedures` (and folded
design rationales live under `Design rationale`); one tutorial remains at
`hkask-mcp-server/tutorial.md`.

| Quadrant | Purpose | MDS category | Typical diagram |
| --- | --- | --- | --- |
| Tutorial | Learn a concept | lifecycle | step flow |
| How-to | Accomplish a task | composition | procedure flow |
| Reference | Look up a fact | domain | class or data model |
| Explanation | Understand why | trust and curation | state or sequence |

| Set | Tutorial | How-to | Reference | Explanation |
| --- | --- | --- | --- | --- |
| `hkask-types` | folded | folded | [Reference](diataxis/hkask-types/reference.md) | folded |
| `hkask-storage` | folded | folded | [Reference](diataxis/hkask-storage/reference.md) | folded |
| `hkask-regulation` | folded | folded | [Reference](diataxis/hkask-regulation/reference.md) | [Explanation](diataxis/hkask-regulation/explanation.md) |
| `hkask-inference` | folded | folded | [Reference](diataxis/hkask-inference/reference.md) | folded |
| `hkask-condenser` | folded | folded | [Reference](diataxis/hkask-condenser/reference.md) | [Explanation](diataxis/hkask-condenser/explanation.md) |
| `hkask-mcp-server` | [Tutorial](diataxis/hkask-mcp-server/tutorial.md) | folded | [Reference](diataxis/hkask-mcp-server/reference.md) | folded |
| `kask_bridge` | folded | folded | [Reference](diataxis/kask_bridge/reference.md) | [Explanation](diataxis/kask_bridge/explanation.md) |
| `media_panel` | — | — | [Reference](diataxis/media_panel/reference.md) | — |

The 13 workspace MCP server crates are documented cross-cuttingly in the
[server registry](reference/mcp-servers/README.md), not duplicated as 13 more
Diataxis sets. The `kask/crates/` inventory has **30 top-level entries**: 29
platform crates plus `wa-read`. Seven
have retained crate-named sets above; `hkask-bridge-ontology` is covered by
[`ontology-bridge.md`](reference/ontology-bridge.md). Small support crates are
covered by cross-cutting docs and crate-local implementation context.

Zed-side crates are documented only where a zed-kask capability or D-seam
requires it. `DIVERGENCE.md` remains the authoritative numbered and retired
seam register.

## Verification gate

**Current pass:** full 73-file realignment on 2026-12-29 (72 Markdown + live `principle-constraints.yaml`, including 12 Diataxis artifacts). All 12 required scripts ran through a captured-exit runner; the final decoupled scope/exemplar re-check is recorded separately below. Required checks:

- [x] `bash kask/scripts/check-docs-count-gate.sh` — Document count is 73 (72 Markdown + 1 live `principle-constraints.yaml`), under the fewer-than-80 cap (working target 70); README measurement current
- [x] `bash kask/scripts/check-docs-frontmatter.sh` — 72 Markdown files carry the seven-field header, 0 violations
- [x] `bash kask/scripts/check-docs-citations.sh` — 1,791 resolved, 0 rotted failures, 0 line-drift warnings, 54 ambiguous-name warnings
- [x] `bash kask/scripts/check-docs-citation-drift.sh` — 0 `@sym` mismatches, 0 shifted-region warnings, 0 orphaned continuation forms
- [x] `bash kask/scripts/check-code-docs-citations.sh` — 191 resolved, 0 rotted code→docs failures, 3 historical-record warnings
- [x] `bash kask/scripts/check-diagram-registry-parity.sh` — 86 implementation fences (88 total − 2 conceptual) = 86 records = 86 index rows, IDs & dates aligned
- [x] `bash kask/scripts/check-diagram-git-churn.sh` — 86 diagrams checked, 0 stale, 0 missing paths
- [x] `bash kask/scripts/check-mcp-readme-counts.sh`, `check-mcp-servers.sh`, and `check-mcp-registration.sh` — 13 workspace servers / 279 tools plus external Ardia, 0 failed
- [x] `bash kask/scripts/check-d-seam-audit-ledger.sh` and its eight-case selftest — 114 rows = 97 active + 14 removal records + 3 RETIRED marker rows; 34 retired numbers; gate and selftest both rc 0
- [x] `bash kask/scripts/check-template-contracts.sh` — 255 templates, 0 flagged; 6 have no contract
- [x] relative-link, no-deleted-surfaces, and README portal-coverage sweeps — 0 broken links, 0 deleted-surface hits, 0 unlisted files
- [x] `cargo test -p hkask-zotero` and `cargo test -p hkask-mcp-zotero` — rc 0, including embedded-credential URL rejection and sanitized error assertions
- [x] Phase 3.5 decoupled scope/exemplar verdict — `exemplar_ok: true` from independent examiner session `2a69bb2a-b899-455d-9a91-6504b09f4675`; full 73-file scope, every recomposed document ≥3/4, no blocking contradiction
- [x] Phase 6 `lisp_eval` convergence — `true` via `env_path: "/tmp/doc-update-phase6-env.json"` (73/73 scope files, 12/12 Diataxis files, 12/12 scripts, 0 skipped, 0 failed, 0 stale diagrams, 0 broken links, 0 deleted-surface hits, 0 unlisted files, `exemplar_ok: true`)
- [ ] full workspace Rust validation (`bash kask/scripts/test`, `check-clippy.sh`, `cargo check -p zed`) — **not re-run in this documentation pass**; it remains a Stage 7 release gate

This section is updated only from observed command results.

## See also

- [`DIVERGENCE.md`](../../DIVERGENCE.md) — authoritative numbered divergence manifest.
- [`DIAGRAMS_INDEX.md`](DIAGRAMS_INDEX.md) — Mermaid verification registry.
- [`AGENTS.md`](../../AGENTS.md) — build, validation, and contributor workflow.

## Consolidated server references

The two single-reference server documents below are folded into this registry (successor: this section). Their per-server entries remain addressable by anchor.


### Git Nostr MCP Server Reference

**Crate:** `kask/mcp-servers/hkask-mcp-git-nostr`
**Tools:** 24 — `git_nostr_operation_list`, `git_nostr_operation_status`, `git_nostr_operation_cancel`, `git_nostr_operation_retry`, `git_nostr_operation_receipt`, `git_nostr_repository_status`, `git_nostr_clone`, `git_nostr_fetch`, `git_nostr_pull`, `git_nostr_push`, `git_nostr_login`, `git_nostr_init`, `git_nostr_create`, `git_nostr_announce`, `git_nostr_fork`, `git_nostr_set_push_url`, `git_nostr_pr_open`, `git_nostr_pr_update`, `git_nostr_pr_checkout`, `git_nostr_send_patch`, `git_nostr_am`, `git_nostr_backup`, `git_nostr_backup_status`, `git_nostr_restore` (pinned by `tool_surface_is_exactly_24_registered_tools`).

**Auto-start:** Yes by default with the built-in fleet (`id: "git-nostr"`, `binary: "hkask-mcp-git-nostr"`). Disabled by default on privacy-marked threads via `DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS`.

#### Boundary

The server is the managed operation owner for Rust-native NIP-34 Git. It holds
no Nostr key and passes none to Git children. NIP-34 signing stays in the
editor over the existing `SignNostrGitNip34` IPC; relay I/O, verified
repository reduction, and private/public routing stay in
`hkask-mcp-nostr-client`. Git object transport is ordinary Git against the
object store advertised by a verified `30617` announcement, using
repository-local `url.<base>.insteadOf` / `pushInsteadOf` entries so the
`nostr://` URL remains the identity. No Go toolchain, external helper, or
`GIT_NOSTR_SIGNER_SOCKET` is involved.

#### Write path and receipt contract

A panel action or MCP caller invokes a `git_nostr_*` tool with an optional
idempotency key. `hkask-mcp-git-nostr` persists a queued operation, serializes
it per repository, and returns its id. The runner then:

1. resolves the verified announcement through `nostr-client`;
2. runs ordinary Git against the advertised object store with signing secrets
   removed, prompts disabled, and an explicit protocol allowlist;
3. publishes NIP-34 events through `nostr-client`, which crosses to the editor
   over `SignNostrGitNip34` for the existing approval and privacy gates;
4. records object push, ref-state, PR revision, announcement, and patch stages
   independently; and
5. stores signed event ids, per-relay outcomes, read-back evidence, and a
   redacted result.

The Nostr key never enters the MCP server or a Git child. A stage failure
after a successful object push leaves the operation `reconciling`, never a
generic success. Retry is permitted only for `failed`, `cancelled`, or
`reconciling` operations and creates a linked operation after re-checking
remote state. A future Rust `git-remote-nostr` binary may reuse the same
library for terminal-level `git clone nostr://`; it is not on the current
product path.

`mcp/git-nostr/operations/operations.json` stores one record per operation:

| Field | Meaning |
| --- | --- |
| `id`, `kind`, `state` | Identity and `queued` / `running` / `succeeded` / `failed` / `cancelled` / `reconciling` |
| `repo_key`, `repo_path`, `repository`, `object_store` | Serialization key, local path, Nostr coordinate, and backing object store |
| `idempotency_key`, `retry_of`, `attempts` | Replay identity and retry lineage |
| `request` | Redacted request; URL userinfo and credential fields are removed before persistence |
| `progress`, `stages` | Timestamped progress and per-stage `pending` / `running` / `succeeded` / `failed` / `skipped` outcomes |
| `event_ids`, `relay_outcomes`, `read_back` | Signed event ids, per-relay accept/refusal, and read-back evidence |
| `result`, `error` | Redacted structured result or failure text |
| `created_at`, `started_at`, `finished_at` | Lifecycle timestamps |

Restart marks any `queued` or `running` record `reconciling` and never replays
it automatically. Replaceable events (`30617`, `30618`) are safe to republish;
PR and patch operations additionally deduplicate against existing author/repo
events before publishing.

#### Durable lifecycle

Operations persist at `mcp/git-nostr/operations/operations.json` under the
resolved data directory. Each record carries `queued`, `running`,
`succeeded`, `failed`, `cancelled`, or `reconciling` state, per-stage outcomes
(`object_push`, `ref_state`, `pr_revision`, `announcement`, `patch`,
`object_mirror`, `verification`), event ids, per-relay outcomes, read-back,
and redacted request/result data. Per-repository semaphores serialize work;
idempotency keys return the existing operation; cancellation kills the
supervised Git child; restart marks interrupted work `reconciling` rather than
replaying a side effect. Retries create a linked operation and re-check remote
state first.

Progress, stage, and terminal-state writes go through `update_logged`, which
logs a failed update instead of discarding it; a failed persist rolls the
in-memory record back so a caller cannot read a state the disk never saw
(`kask/mcp-servers/hkask-mcp-git-nostr/src/store.rs:286-327`). URL userinfo
redaction fails closed: a URL the parser rejects keeps its scheme/host with
`[redacted]@` in place of userinfo, and a parsed URL whose credentials cannot
be stripped becomes `[redacted-url]` — neither persists the secret
(`kask/mcp-servers/hkask-mcp-git-nostr/src/store.rs:415-461`).

#### Hosting

`kask.nostr.git.default_backing_host` selects `github`, `gitlab`, or `custom`.
GitHub and GitLab use their HTTP APIs with tokens stored in the user's Git
credential helpers (`git credential approve`), never in settings or operation
records. GitHub's API base defaults to `https://api.github.com`; the operator
override `HKASK_GIT_NOSTR_GITHUB_API_URL` (forwarded through the catalog's
`config_env`, not a `kask.nostr.git` setting) points the same code path at a
GitHub Enterprise instance or a verification fake. Custom provisioning creates
a real bare repository over SSH (`custom_ssh_target` + `custom_repo_root`) or
on the local filesystem, with `custom_clone_base_url` /
`custom_push_base_url` as the advertised endpoints.

`tests/hosting_api.rs` verifies both providers' login, plan, and provision
paths against a loopback fake REST server: URL construction, `Bearer` and
`PRIVATE-TOKEN` auth headers, user/org repository creation, namespace
resolution, form encoding, and API error mapping. Live GitHub/GitLab calls
remain unexecuted pending credentials and explicit authorization.

#### Backup and restore

`git_nostr_backup_status` compares the independent mirror's branch/tag tips and
HEAD against the source and reports missing, stale, and extra refs with a
verification timestamp, so mirror freshness is observable without a restore.

`git_nostr_backup` mirrors the actual Git object database (`git clone
--mirror`), all refs and HEAD, copies Git-LFS objects when `git-lfs` is
available, records submodule endpoints as independent object stores, retains
Nostr announcement/ref-state/PR/patch metadata, and verifies with `git fsck
--full`. `git_nostr_restore` clones from the independent mirror into a fresh
directory, verifies refs/HEAD/connectivity, restores LFS objects, and reapplies
branch/PR associations. Neither operation contacts GitHub.

#### Validation

- `cargo test -p hkask-mcp-git-nostr` — tool contracts, real-Git
  backup/restore and freshness, loopback-relay clone/init/push/PR/patch
  workflows, partial publication `reconciling`, retry recovery, and custom
  provisioning.
- `cargo test -p git_ui nostr_remote_ui::tests` — local `insteadOf` /
  `pushInsteadOf` transport and secret scrubbing.
- `cargo test -p fs git_clone_scrubs_signing_secrets` and
  `cargo test -p git test_remote_command_scrubs_nostr_signing_env` — hostile
  environment coverage.
- `kask/scripts/check-mcp-registration.sh`,
  `check-mcp-config-env.sh`, `check-mcp-readme-counts.sh`,
  `check-mcp-tool-tests.sh`, `check-string-errors.sh`,
  `check-docs-frontmatter.sh`, `check-docs-count-gate.sh`, and
  `check-diagram-registry-parity.sh`.


### Nostr Blossom MCP Server Reference

**Crate:** `kask/mcp-servers/hkask-mcp-nostr-blossom`
**Tools:** 3 — `nostr_blossom_status`, `nostr_blossom_list`, `nostr_blossom_log` (pinned by `tool_surface_is_exactly_3_registered_tools` at `kask/mcp-servers/hkask-mcp-nostr-blossom/src/hkask_mcp_nostr_blossom.rs:101-131@tool_surface_tests` and wire-matched to `hkask_types::nostr_wire::BLOSSOM_TOOL_NAMES`).
**Auto-start:** Yes by default with the built-in fleet (`id: "nostr-blossom"`, `binary: "hkask-mcp-nostr-blossom"`, `kask/crates/kask_bridge/src/mcp_servers/catalog.rs:475-488@BUILT_IN_MCP_SERVERS`). Disabled by default on privacy-marked threads via `DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS` (`crates/settings_content/src/settings_content.rs:2565-2574`, pinned by `nostr_blossom_is_disabled_on_private_threads_by_default` at `kask/crates/kask_bridge/src/mcp_servers/tests.rs:179`).

The Nostr Blossom server (D109) is a local content-addressed media sidecar implementing Blossom `BUD-01` (`GET`/`HEAD /<sha256>[.<ext>]` with HTTP `Range`, `Cache-Control: public, max-age=31536000, immutable`, `ETag` / `If-None-Match` `304 Not Modified`, and CORS including `Range`), `BUD-02` (`PUT /upload`), `BUD-06` (`HEAD /upload` preflight), `BUD-11` (`kind: 24242` Schnorr-signed Nostr authorization events with `CLOCK_SKEW_SECS = 60` at `kask/mcp-servers/hkask-mcp-nostr-blossom/src/auth.rs:12@CLOCK_SKEW_SECS`), `BUD-12` (`DELETE /<sha256>`, `GET /list/<pubkey>` with `since`/`until` bounds), and `BUD-13` (`PUT /<sha256>` returning `201 Created` / `200 OK` / `409 Conflict`, `OPTIONS /<sha256>` `Allow` discovery, and `POST /<sha256>` `405 Method Not Allowed`).[^blossom-spec] Its MCP tool surface is strictly read-only; blob ingestion and mirroring are driven over HTTP by `hkask-mcp-nostr-client` (`nostr_blossom_archive`, `nostr_blossom_mirror`, `nostr_publish_note`) and the Nostr panel.

#### Storage, HTTP perimeter & announcement

1. **Content-addressed store (`BlobStore`):** Stores verified blobs under `{data_dir}/mcp/nostr-blossom/blobs/<aa>/<sha256>` alongside a SQLite metadata index at `{data_dir}/mcp/nostr-blossom/index.db` (`kask/mcp-servers/hkask-mcp-nostr-blossom/src/storage.rs:90@BlobStore`, `kask/mcp-servers/hkask-mcp-nostr-blossom/src/config.rs:51-59@default_store_dir`). Uploads stream to disk while hashing so digests are verified before commit; `DELETE /<sha256>` is reference-counted per owning author (`DeleteOutcome` removes bytes from disk only when the last owner deletes the blob).
2. **Loopback HTTP listener & `Host` check (`http.rs`):** Binds `127.0.0.1:<port>` (`kask/mcp-servers/hkask-mcp-nostr-blossom/src/hkask_mcp_nostr_blossom.rs:42`, via `hkask_mcp_server::loopback::bind_loopback`; `kask/mcp-servers/hkask-mcp-nostr-blossom/src/http.rs:1167@serve`), enforces browser/DNS-rebinding `Host` header checks (accepting loopback or the configured `public_host`), and requires allowlisted `kind: 24242` Nostr signatures for uploads and deletes.
3. **Listener announcement (`AnnouncementGuard`):** Writes `mcp/nostr-blossom/listener.json` under `HKASK_DATA_DIR` on bind so `hkask-mcp-nostr-client` discovers the active loopback endpoint (`kask/mcp-servers/hkask-mcp-nostr-blossom/src/hkask_mcp_nostr_blossom.rs:30-66@start_with`, `kask/crates/hkask-mcp-server/src/loopback_announcement.rs:54@AnnouncementGuard`).
4. **Zero credentials:** Receives `credentials: &[]` — verifies `kind: 24242` signatures and holds no secret key or SQLCipher passphrase (`index.db` indexes public Nostr blobs only).
5. **Blocking work stays off the async runtime:** upload commits run through `tokio::task::spawn_blocking`, so the cross-process `flock` never parks an async worker (`kask/mcp-servers/hkask-mcp-nostr-blossom/src/http.rs:40-55`). A listener-announcement write failure is logged rather than silently swallowed (`kask/mcp-servers/hkask-mcp-nostr-blossom/src/hkask_mcp_nostr_blossom.rs:52-58`).

#### Configuration

Startup reads five environment variables via `Config::from_env` (`kask/mcp-servers/hkask-mcp-nostr-blossom/src/config.rs:22-35@Config`, `:115-183`), emitted by `emit_nostr_blossom_env` (`kask/crates/kask_bridge/src/mcp_env.rs:274@emit_nostr_blossom_env`):

| Env var | Source setting | Default / validation |
|---------|----------------|----------------------|
| `HKASK_DATA_DIR` | `kask.data_dir` | Resolves `mcp/nostr-blossom/{index.db,blobs,listener.json}` |
| `HKASK_NOSTR_BLOSSOM_PORT` | `kask.nostr.blossom.port` | `0` (OS-assigned loopback port) |
| `HKASK_NOSTR_BLOSSOM_MAX_BYTES` | `kask.nostr.blossom.max_bytes` | `10,737,418,240` (`DEFAULT_BLOSSOM_MAX_BYTES` = 10 GiB; `0` disables quota, `kask/mcp-servers/hkask-mcp-nostr-blossom/src/config.rs:10@DEFAULT_BLOSSOM_MAX_BYTES`) |
| `HKASK_NOSTR_BLOSSOM_PUBLIC_URL` | `kask.nostr.blossom.public_base_url` | `""` (when set, `validate_public_base_url` requires `https://` on a non-loopback host with no credentials, query, or fragment, `kask/mcp-servers/hkask-mcp-nostr-blossom/src/config.rs:75-112@validate_public_base_url`) |
| `HKASK_NOSTR_BLOSSOM_AUTHORS` | `kask.nostr.relay.allowed_authors` (+ `kask.nostr.npub`) | Comma-joined `npub` or 64-hex public keys permitted to upload/delete; malformed entries are recorded in `refused` without echoing raw text |

#### Tool catalog (3 tools)

All tool handlers live on `NostrBlossomServer` in `kask/mcp-servers/hkask-mcp-nostr-blossom/src/server.rs`:

| Tool | Handler | PKO / DC-BIBO | Contract |
|------|---------|---------------|----------|
| `nostr_blossom_status` | `kask/mcp-servers/hkask-mcp-nostr-blossom/src/server.rs:192@NostrBlossomServer::nostr_blossom_status` | `pko:ProcedureExecution` / `bibo:Report` | Reports HTTP listener state/URL, blob count, disk usage vs `max_bytes` quota, optional `public_base_url`, allowlisted author count, refused config entries, and `ACCESS_LIMITS`. |
| `nostr_blossom_list` | `kask/mcp-servers/hkask-mcp-nostr-blossom/src/server.rs:245@NostrBlossomServer::nostr_blossom_list` | `pko:ProcedureExecution` / `dcterms:Dataset` | Lists stored blobs newest-first (`DEFAULT_LIST_BLOBS = 50`, `MAX_LIST_BLOBS = 200`), optionally filtered by owning author (`npub` or 64-hex). |
| `nostr_blossom_log` | `kask/mcp-servers/hkask-mcp-nostr-blossom/src/server.rs:288@NostrBlossomServer::nostr_blossom_log` | `pko:ProcedureExecution` / `bibo:Report` | Reads recent in-memory HTTP admission, upload, and delete decisions newest-first (`DEFAULT_LOG_DECISIONS = 50`, `DECISION_LOG_CAPACITY = 200`). |

Dual-axis P5.4 ontology annotation is wired in `kask/mcp-servers/hkask-mcp-nostr-blossom/src/ontology.rs:10-35`.

#### Cross-links

- [MCP Server Registry](reference/mcp-servers/README.md) — fleet catalog
- [Nostr Client MCP Server Reference](reference/mcp-servers/nostr-client.md) — `nostr_blossom_archive`, `nostr_blossom_mirror`, and `nostr_publish_note` (`media_paths`)
- [Nostr Relay MCP Server Reference](reference/mcp-servers/nostr-relay.md) — companion loopback event relay sharing `allowed_authors`
- [Kask Settings Reference](reference/kask-settings.md#nostr-kasknostrsettings) — `kask.nostr.blossom` settings

#### Footnotes

[^blossom-spec]: Hzrd149. *Blossom Specifications (BUD-01, BUD-02, BUD-06, BUD-11, BUD-12, BUD-13)*. https://github.com/hzrd149/blossom
