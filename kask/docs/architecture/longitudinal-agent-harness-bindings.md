---
title: "Longitudinal Agent Harness Bindings (Adoption Bar Conditions 2, 3, 6)"
audience: [architects, developers, agents]
last_updated: 2026-12-29
version: "0.2.1"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, trust, lifecycle, curation]
---

# Longitudinal Agent Harness Bindings

**Purpose:** Close the explicit open gap documented in *The Adoption Bar for Longitudinal Agents* (Labra & Pfeifer, 2026, p. 5; ingested in `zk-ref-open` as `the-adoption-bar-for-longitudinal-agents.pdf`): *"Legibility of agent memory and runtime authority enforcement belong to the harness. leggy.fish should state which harness bindings it expects to meet those conditions."*

This specification maps `zed-kask`'s live, verified Rust and MCP seams onto the three Adoption Bar conditions that a commitment protocol alone only covers partially — while preserving `zed-kask`'s non-delegable human PI closure boundary (`kask/docs/architecture/core/co-research-environment.md:17,54`).

---

## 1. Condition 2 — Bounded Authority (Runtime Enforcement Outside the Agent)

**Bar Test:** *"Does a forbidden action fail even when the agent tries it?"*

`leggy-fish`'s invariant compiler governs *acceptance* of deliverables, not runtime execution. `zed-kask` enforces runtime authority outside the model across the following concrete boundaries:

| Runtime Perimeter | Mechanism | Live Seam (`file:line`) |
| --- | --- | --- |
| **Per-install storage isolation (P4.1)** | Separate SQLCipher stores live under one install's data directory. Provisioning computes a per-user path, but live startup discards it and opens the shared `curator.db` / `curator-private.db`; no per-user runtime memory isolation is claimed | `crates/zed/src/main.rs:1888-1905`; `kask/docs/architecture/standardized-artifact-storage.md:275-297` |
| **Delegated tool grant intersection (P4.2)** | Parent-minted `delegation_grants` intersected with caller narrowing; missing token or poisoned lock fails closed | `kask/crates/kask_bridge/src/delegation_grants.rs:28,94,108`; `kask/crates/kask_bridge/src/inference_ipc_server.rs:1431-1445` |
| **Per-server credential & env allowlist (P4.2)** | Fail-closed server env allowlist; unknown server id rejected | `kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS`; `kask/crates/kask_bridge/src/mcp_servers/env.rs:295` |
| **Mandatory spend & publish approval (D110 / P2)** | `hkask-mcp-wallet` routes every Cashu spend through `ApprovalPort::request_spend_approval` (native GPUI approval + `per_tx_cap_sats`, `daily_cap_sats`, `allowed_mints`); NWC spending is disabled because NIP-47 cannot enforce the approved fee cap before settlement (`kask/mcp-servers/hkask-mcp-wallet/src/engine/spend.rs:311`); `hkask-mcp-nostr-client` holds no secret key and cannot sign locally | `kask/mcp-servers/hkask-mcp-wallet/src/approval.rs:36-48,99-158`; `kask/mcp-servers/hkask-mcp-wallet/src/config.rs:32-42`; `kask/mcp-servers/hkask-mcp-nostr-client/src/hkask_mcp_nostr_client.rs:11-12,177-182` |
| **WoN canonical signing & role binding** | Editor admission requires the `host/sign_nostr_note` grant, an allowed WoN kind, and the canonical encoding of the validated record; a Rubric Result signer must be its assessor and the assessment DM recipient must be its submitter | `kask/crates/kask_bridge/src/nostr_signing/admission.rs:739-757,795-808`; `kask/crates/kask_bridge/src/nostr_dm.rs:732-749` |

**Honest limit:** Information flow control (taint tracking, Defense Layer 5) is not a production enforcement layer (`PRINCIPLES.md:47`). S1 sensors are observe-only and the prototype sanitizer is default-off (`kask/crates/kask_bridge/src/settings.rs:115-118,1565-1569`); treat tool paths as unenforced.

---

## 2. Condition 3 — Legible State (Inspectable, Correctable, Deletable Memory)

**Bar Test:** *"Can the adopter see what the agent currently holds about them, and change it?"*

| Memory / State Surface | Inspection & Correction Mechanism | Live Seam (`file:line`) |
| --- | --- | --- |
| **Curator durable memory (`curator.db`)** | `curator_memory_recall` (exact entity or ontology axis), `curator_semantic_search`, `memory_update` (Bayesian confidence + value replacement), `memory_resolve_contradiction` (`forget` deletes row), `curator_memory_prune`, `curator_memory_dedup` | `kask/docs/architecture/memory-system-specification.md:1139-1228`; `.agents/skills/therapy/SKILL.md` |
| **Canonical goals (`kanban:goal`)** | `kanban_goal_get` (full spec; assessor artifact bytes elided unless `include_evidence: true`) / `kanban_goal_list` (compact default; `view: "full"` for the full records) expose the immutable spec, `spec_digest`, assessment attempts, and append-only human corrections (`kanban_goal_correct_outcome`); no silent edits | `kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md:61-107` |
| **Experimentation lineage** | `lineage_read` and `population_query` return sealed eval contracts, rubrics (including `disqualifier` and pinned `authority`), fitness records (including `declared_assumptions`), held-out final evaluations, and selection fossils | `kask/mcp-servers/hkask-mcp-experimentation/src/server.rs:166-316` |
| **WoN work chain & assessment** | `verify_work_chain` binds Condition, Offer, Commit, Submission, and Rubric Result; the embedded `RubricAssessment` exposes frozen criteria, execution assignments, findings, decision, and rationale; the worksheet projects the current stage | `kask/crates/hkask-won/src/commitment.rs:224-367`; `kask/crates/hkask-rubric/src/types.rs:223-255` |
| **Skill & regulation observability** | `curator_status`, `curator_algedonic_log`, `reg_query`, and `Gemba walk` board cards expose every threshold breach and skill outcome | `kask/crates/hkask-regulation/src/metacognition.rs:339-510`; `kask/crates/hkask-regulation/src/runtime.rs:543-545` |

---

## 3. Condition 6 — Recoverability (Staged Actions, Stop, Rollback & Portability)

**Bar Test:** *"When did you last exercise the stop and the rollback?"*

| Recovery Mechanism | Guarantee | Live Seam (`file:line`) |
| --- | --- | --- |
| **Code & artifact rollback** | Git working-tree discipline (`.rules`: pathspec commits, no working-tree-wide destructive commands); `zk-ref-open-sync` mandates `.pre-<revision>-<YYYY-MM-DD>` snapshots before mutating calibration runs | `.rules`; `.agents/skills/zk-ref-open-sync/SKILL.md` Step 3 |
| **Data portability & exit (P1 / P11.1)** | Per-install SQLCipher stores (`agents/curator/curator.db`, `curator-private.db`, and `baseline-snapshots.db`) + visible artifacts under `~/Documents/zk-data/`; backup/export is file copy with no vendor lock-in | `kask/docs/architecture/core/PRINCIPLES.md:108` |
| **Staged financial & public writes** | `hkask-mcp-wallet` requires native editor `ApprovalPort` confirmation + `idempotency_key` before every Cashu spend; NWC spending is disabled (`engine/spend.rs:311`); `hkask-mcp-nostr-client` stages media locally before editor-signed publication | `kask/mcp-servers/hkask-mcp-wallet/src/approval.rs:36-48`; `kask/mcp-servers/hkask-mcp-nostr-client/src/blossom.rs:609-619` |
| **Non-delegable human closure** | `NativeGoalHost` requires an authenticated human `ActionChoice` for goal closure — no automated verdict or escrow release can close a human goal | `kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md:109-120` |
| **WoN settlement & escalation** | Exact satisfied/rejected/timeout rows are verified against the pinned terms and a caller-supplied chain snapshot; every row requires `ApprovalPort`; Escalation is evidence-only and cannot create a second verdict, payout row, or timelock pause | `kask/crates/hkask-won/src/settlement.rs:362-412`; `kask/mcp-servers/hkask-mcp-wallet/src/won_settlement.rs:124-147`; `kask/crates/hkask-won/src/types.rs:322-336` |

---

## 4. Scope Boundary — WoN as ACN Implementation Vehicle or Standalone Alternative

**Operator decision (2026-12-13), superseding 2026-11-30:** WoN is the project's implementation vehicle for ACN where ACN is usable, and the standalone alternative where it is not. The prior "ACN out of scope" boundary is retired. This does **not** make WoN v1 an ACN implementation: v1 remains the ratified six-kind micro-NIP and does not implement ACN's bilateral counter-offers or automated verdict-to-settlement. ACN compatibility is a separate profile/negotiation layer to be specified and versioned; until it exists, WoN stands on its own.

**The non-negotiable boundary is retained:** the human PI holds non-delegable closure and spend approval (`kask/docs/architecture/core/co-research-environment.md`). Any ACN-compatible profile must preserve native human closure and `ApprovalPort`; automated verdict-to-settlement is not admitted.

**WoN is the implemented commitment protocol, not a renamed ACN.** Work on Nostr implements the ratified six-kind micro-NIP: Condition `39101`, Offer `39102`, Commit `4601`, Submission `39103`, Rubric Result `4602`, and Escalation `4603` (`kask/crates/hkask-nostr-core/src/kinds.rs:40-53`). Its protocol authority is the operator-ratified `won-micro-nip.md` (2026-12-05, `~/Documents/zk-data/skills/won-escrow-design/2026-12-05/`); the crate-local implementation specification is `kask/crates/hkask-won/schemas/README.md`.

The ACN relationship is a mapping to be proved, not asserted:

| ACN phase | WoN v1 carrier | Gap to an ACN-compatible profile |
|---|---|---|
| Ask | Condition + Offer | No bilateral counter-offer loop in v1 |
| Agree | Submitter/evaluator countersignatures over the Condition event id | Negotiation/versioning semantics are not specified |
| Commit | Commit with funding proof, roles, pinned/archival terms, and pre-signed rows | None at the commitment layer; custody remains external |
| Do | Submission pinning the exact repository commit | None for the `git-nostr-v1` delivery profile |
| Check | Rubric Result with the shared `RubricAssessment` | ACN verdict-record interoperability is not specified |
| Pay | Exact satisfied/rejected/timeout rows verified against `ChainState`, then native approval | Automated verdict-to-settlement is deliberately not admitted |

| WoN part | Current capability | Live seam |
|---|---|---|
| Specification | Condition + Offer freeze the four categories: `git-nostr-v1` delivery, evidence-bearing methodologies, typed rubrics, and commission/settlement terms | `kask/crates/hkask-won/src/types.rs:173-181`; `kask/crates/hkask-won/src/validate.rs:116-234` |
| Work | Commit binds countersignatures, roles, funding, and pinned/archival terms; Submission pins the exact repository commit | `kask/crates/hkask-won/src/commitment.rs:107-214`; `kask/crates/hkask-won/src/types.rs:240-259` |
| Assessment | Rubric Result embeds the shared `RubricAssessment`; graduated execution, non-compensatory decision, evidence-linked rationale, and stage-aware worksheet are validated; the signed result returns to the submitter by NIP-17 DM | `kask/crates/hkask-won/src/types.rs:298-320`; `kask/crates/hkask-rubric/src/validate.rs:605-643`; `kask/crates/kask_bridge/src/nostr_dm.rs:606-652` |
| Remedy | Escalation is evidence-only; exact satisfied/rejected/timeout rows settle only after verification and native approval | `kask/crates/hkask-won/src/settlement.rs:362-412`; `kask/mcp-servers/hkask-mcp-wallet/src/won_settlement.rs:124-147` |
| Interop | Two independent clients, optional relay admission policy, wallet settlement tool, and an opt-in private regtest harness | `kask/scripts/check-won-interop.sh:15-46`; `kask/mcp-servers/hkask-mcp-nostr-relay/src/won_policy.rs:1-8`; `kask/crates/hkask-won/interop/regtest/tests/regtest.rs:1-16` |

The `satisfied` settlement row accepts both authorized completion paths from
the ratified profile: submitter+evaluator and the offeror+submitter cooperative
path; any other pair, including offeror+evaluator, is rejected
(`kask/crates/hkask-won/src/settlement.rs:303-320`). The pre-signed satisfied
PSBT carries the evaluator and offeror partials, so either completion path is
backed by the ratified set (`kask/crates/hkask-won/src/settlement.rs:375-412`).

The four `A7` tests (`40d4b59`: `acn_ask_publish_loopback`, `acn_commit_escrow_approval_gate`, `acn_verdict_human_closure_boundary`, `acn_disqualifier_void_refusal`) remain regression guards for `zed-kask`'s own Nostr/wallet/goal/experimentation refusal boundaries — they do **not** implement ACN or imply ACN protocol readiness. ACN compatibility requires its own profile, conformance vectors, and interoperability evidence; the WoN v1 suite is not that evidence.

---

## 5. Verification Status

Every `file:line` reference above was re-checked against the local working tree on 2026-12-05. Runtime enforcement tests live in `hkask-won`, `hkask-rubric`, `kask_bridge`, `hkask-mcp-wallet`, `hkask-mcp-nostr-client`, `hkask-mcp-nostr-relay`, `hkask-mcp-kata-kanban`, and `hkask-mcp-experimentation`. The WoN interop gate is `kask/scripts/check-won-interop.sh`; the private regtest suite is opt-in (`WON_REGTEST=1`) and no public-network settlement is claimed.
