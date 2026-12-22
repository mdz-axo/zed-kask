---
title: "hKask Architecture Principles"
audience: [architects, developers, agents]
last_updated: 2026-12-16
version: "1.0.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# hKask Architecture Principles

**Purpose:** Twelve durable principles governing hKask architecture, grounded in the dignity of the human person and the liberties of the Magna Carta. The first four principles are the Magna Carta principles; the remaining principles flow from them. In the contract system, each principle can serve as a **goal principle** driving the user's functional expectation or a **constraining principle** shaping delivery without overriding that goal.

This file states commitments, not the current implementation inventory. Current topology, enforcement status, and operating procedures live in the referenced documents and machine-checked registries.

**Related:** [`AGENTS.md`](../../../../AGENTS.md), [`co-research-environment.md`](co-research-environment.md), [`magna-carta.md`](magna-carta.md), [`magnifica-humanitas.md`](magnifica-humanitas.md), [`zed-host-architecture-plan.md`](../zed-host-architecture-plan.md)

**Contract cross-reference:** Goal Principle Anchoring — see `zed-host-architecture-plan.md`.

---

## 1. The Twelve Principles

### 1.1 Magna Carta Principles (Foundational)

**Values grounding:** P1–P12 are grounded in the dignity of the human person. [`magnifica-humanitas.md`](magnifica-humanitas.md) supplies the eight values and the discernment test — **does this make human life more human?** — while [`magna-carta.md`](magna-carta.md) supplies the liberties limiting system power over the user. The values charter is interpretive grounding, not an additional enforcement surface.

#### P1 — User Sovereignty
Users own their data and delegation boundaries. Data categorization, control, and portability are first-class guarantees.

#### P2 — Affirmative Consent
Default is deny. Access requires explicit, scoped, version-aware, and revocable consent.

**P2.1 — Shared vs Public Visibility:** Shared data is consent-bound under P1, P2, and P4. Public data requires no consent gate but must be explicitly designated as public. The `Visibility` classification and the live versus intended gates are tracked in [`magna-carta.md`](magna-carta.md#is-vs-ought-status).

#### P3 — Generative Space
Within user-defined boundaries, hKask remains maximally generative. No hidden or engineer-only control plane.

**P3.1 — Social Generativity:** The Generative Space also operates within the social conventions of its jurisdiction. Criminal or systemically harmful use is destructive to the space itself, not generative. Provider-side safety and refusal fallbacks are implementation defenses, not the source of this boundary; the value grounding is V5 non-neutrality in [`magnifica-humanitas.md`](magnifica-humanitas.md).

#### P4 — Clear Boundaries
P1–P3 are enforced through explicit capability boundaries: capability *separation* — a list of what a caller may reach, written by someone other than that caller. No ambient authority and no admin bypass. Authority only attenuates, never amplifies.[^miller-ocap] hKask takes the separation principle, not the unforgeable-reference mechanism: a per-call token check whose value the caller supplies is not a boundary.

**P4.1 — Per-User Data Directory as Capability Enforcement Perimeter:** The per-user data directory is the structural isolation perimeter. A caller without a connection handle to another user's store cannot reach that user's data through the per-user dispatch path.

**P4.2 — Separated Tool Authority:** A child's requested narrowing may only attenuate its parent-held grant; an empty narrowing creates an inference-only child, never grant-all. Per-server environment and credential allowlists fail closed on an unknown server id. `McpRuntime::invoke` meters and dispatches; it does not authorize. Instruction-hierarchy and information-flow **enforcement** are absent by operator decision. Observe-only S1 sensors record tainted dispatches (`kask/crates/hkask-mcp/src/runtime.rs:1951`, `crates/agent/src/tools/tool_permissions.rs:25`), and an independent default-off prototype can sanitize memory passages (`kask/crates/kask_bridge/src/settings.rs:115-118,1565-1569`), but neither is a production boundary; that accepted risk is owned in [`primitives.yaml`](../../../registry/primitives.yaml) and [`composition.yaml`](../../../registry/composition.yaml). Current enforcement surfaces and their limits are tracked in [`magna-carta.md`](magna-carta.md#is-vs-ought-status).

### 1.2 Operational Principles (How We Build)

#### P5 — Essentialism & Minimalism
Remove before adding. Every module must earn existence by reducing total system action.

**P5.1 — Single Source of Truth for Skills:** Every skill has exactly one canonical process source: its `SKILL.md`. Companion `.j2` files are resources retrieved through `render_template`, not parallel skill specifications. Skills and templates are evolving drafts with no release state (operator ruling 2026-09-26). The resolver and operating contract live in [`skills-and-composition.md`](../skills-and-composition.md); the availability and no-release ruling lives in [`skills-and-composition.md`](../skills-and-composition.md) Part III.

**P5.3 — Minimalist Test:** Before adding a module, type, or abstraction, name the user-visible capability it provides and the total system action it removes or reduces. If it does neither, the addition is a P5 violation. A bridge to a domain ontology must resolve terms from published sources and justify every derived concept by its recorded identity and authority.

**P5.4 — Dual-Axis Ontological Framework:** Artifacts carry a process identity through PKO and a state identity through Dublin Core + BIBO.[^pko][^dublin-core][^bibo] **Every MCP server uses both axes.** Domain vocabularies supplement these axes rather than replacing them. The canonical vocabulary and dispatch contract live in [`ontology-bridge.md`](../../reference/ontology-bridge.md) and [`native-ontologies.md`](../../reference/native-ontologies.md).

**P5.5 — Done Includes Removal (operator ruling 2026-09-26):** A code-producing task is done only when the paths it supersedes — code, tests, settings, and docs — are removed in the same change and the net effect is measured. No compatibility state is left behind. Every buildup pass also requires a cleanup pass over what it touched — stale citations and comments, duplicate test doubles, test-only wrappers, and copied mechanisms — with its own net-line report; cleanup is part of the work, not optional follow-up. The binding operational rule lives in [`.rules`](../../../../.rules).

#### P6 — Space for Per-User Data Directories
hKask exists as a generative container for **human user agency** and **AI tools**, coordinated by the Curator under sovereignty and capability constraints.

**P6.1 — Per-User Data Directory Model:** Each user inhabits exactly one persistent per-user data directory. It owns the user's SQLCipher stores, Regulation runtime, and MCP server bindings; cross-user dispatch is outside that boundary. Current layout and wiring live in [`standardized-artifact-storage.md`](../standardized-artifact-storage.md) and [`zed-host-architecture-plan.md`](../zed-host-architecture-plan.md).

#### P7 — Evolutionary Architecture
Types and seams should emerge from real usage, not speculative abstraction. Prefer disciplined, local, evidence-based change and remove superseded paths under P5.5.

### 1.3 Regulatory Principles (How We Sustain)

#### P8 — Semantic Grounding
System claims must be grounded in traceable, provenance-aware representations.

**P8.1 — Ontological Bridging:** PKO and DC+BIBO provide the process and state axes. Published vocabularies resolve from pinned sources through the shared bridge crate, with supplied definitions preserved and missing definitions never fabricated. Blank and unmatched terms return no resolution; unmatched load-bearing terms are surfaced as unmatched with an operator-ruling path, never a private definition or no-match concept. Bridges are vocabulary layers, not ontology reasoners or graph databases. See [`ontology-bridge.md`](../../reference/ontology-bridge.md).

**P8.2 — Agent Output Grounding:** Each invocation's field → tool contract declares which output fields must come from successful tool calls and which may be inferred. The intended enforcement nulls unsourced fields before persistence and scans narrative for leaked removed values. The provenance vocabulary distinguishes Sourced, Inferred, Derived, UncommissionedInference, Narrative, and Unsourced. **Status: OUGHT as the named per-invocation runtime contract** — a repository-wide Rust search on 2026-12-13 found no `UncommissionedInference` implementation. The review-time narrative-leak procedure lives in [`grounding-verify`](../../../../.agents/skills/grounding-verify/SKILL.md).

**P8.3 — The Fallback Ladder:** Resolution walks from pinned domain supplements → derived concepts → full SUMO → schema.org → published DC/BIBO/CiTO senses. The first actual fit is primary and other senses remain visible. `resolve_term(term) -> Option<TermResolution>` returns `None` for blank and unmatched terms; `canonicalize_terms` preserves raw unmatched candidates but emits no ontology tag or concept for them. Unmatched load-bearing terms carry an explicit operator-ruling path. Legitimate SUMO concepts remain valid and traversable; unresolved endpoints have no graph identity. The authoritative ladder and its limits live in [`ontology-bridge.md`](../../reference/ontology-bridge.md#the-fallback-ladder-p83).

**P8.4 — Entropy-Matched Computation (D/P Routing) (operator-ratified 2026-09-27):** Route a pinned, cheaply verifiable answer to a deterministic oracle; route knowledge exhibited only in data to a learned model with an explicit collapse path — propose-verify, probabilistic compute, or calibrated forecast. The verification-cost frontier moves, and each step's regime is part of its provenance. Operational labelling and audit floors live in [`skills-and-composition.md`](../skills-and-composition.md) and [`verification-ladder.md`](../../reference/verification-ladder.md).

#### P9 — Homeostatic Self-Regulation
The system must remain observable and self-correcting through cybernetic feedback loops.

Its stable operating commitments are:

- **§9.1 — Regulation Span Coverage:** Security-, resource-, and correctness-sensitive operations use canonical registered `reg.*` surfaces; performative telemetry uses `hkask.*`.
- **§9.2 — Skill Outcome Measurement:** Skill activation outcomes are always recorded at runtime for every agent, including delegated invokers; active-skill tool failures are captured as unclassified evidence. Execution outcomes and operator feedback are separate signals: `record_skill_feedback` is Curator-only, and an executing session never rates a skill or accepts its own change. The producer contract lives in [`skills-and-composition.md`](../skills-and-composition.md#regulation-feedback-records) and [`DIAG-ARCH-LEARNING-LOOP-001`](../../diagrams/architecture.md#skill-learning-loop), pinned by `skill_outcome_recorder_records_and_is_replaceable` and `test_skill_tool_records_outcome`.
- **§9.3 — Board-Backed Gemba walk:** An alert creates or updates a condition card. Recovery supplies evidence and moves the card to Review, never Done; the operator, or the Curator under a recorded grant, verifies closure.
- **§9.4 — Persistent-Condition Coalescing:** Changed conditions and clearing emit immediately; unchanged persistent conditions are coalesced and idle heartbeats remain bounded.
- **§9.5 — Operational Algedonic Recency:** The bounded operational view is newest-first; chronological replay remains oldest-first.
- **§9.6 — Emission and Retry Discipline:** Live emission occurs once per condition transition, board delivery retries at a bounded cadence while unconfirmed, and archive fallback persists once per condition. Emission is deduplicated; alert loss is signaled per occurrence.
- **§9.7 — Event Emission Pattern:** Tracing events and typed persisted records are distinct substrates; documentation must name which one carries an event.

Current telemetry and record contracts live in [`regulation-spans.md`](../../reference/regulation-spans.md) and [`hkask-regulation/explanation.md`](../../diataxis/hkask-regulation/explanation.md); the review procedure lives in [`gemba-walk/SKILL.md`](../../../../.agents/skills/gemba-walk/SKILL.md).

### 1.4 Agent Principles (Nature of Agency)

#### P10 — User Agency
Users act as agents in the AI world through their per-user data directory. The generic agent concept survives only as an ontology reference anchor (`derived:a2a` / A2A in the derived registry), not as a runtime interoperability surface. D33 removed the swarm/A2A runtime and D129 removed the external-agent transports and registries. User agency is bounded by sovereignty (P1) and capability (P4).

#### P11 — Digital Public/Private Sphere
Users, via their per-user data directory, explicitly control what is private versus shared; visibility is consent-governed.

**P11.1 — SQLCipher File as Private Sphere Boundary:** The private-sphere boundary combines structural per-user isolation with keychain-held passphrase custody; the database file alone is not the confidentiality boundary. Backup copies the SQLCipher file, so copied-file confidentiality depends on the passphrase and its custody. Provisioning and rotation are specified in [`memory-system-specification.md`](../memory-system-specification.md#12-passphrases-and-provisioning).

#### P12 — Authenticated Host Mandate
Every action should have an accountable host identity. A startup or child-process fallback is degraded attribution and must be surfaced; it is never a claim of authenticated agency.

**P12.1 — Surface-Host Mapping:** The editor hosts the agent surfaces, Curator, shared Regulation graph, and managed MCP runtime; MCP servers are child processes over stdio. The user's Zed agent and the Curator are distinct agent identities and sessions on one shared native engine (operator ruling 2026-12-07). WoN editor admission requires the `host/sign_nostr_note` grant, an allowed WoN kind, and canonical encoding of the validated record; the signer revalidates it before release. A Rubric Result signer must be its assessor and the assessment DM recipient its submitter. A signature proves neither the verdict's truth nor legal personhood. Current host wiring lives in [`zed-host-architecture-plan.md`](../zed-host-architecture-plan.md), the [`WoN protocol`](../../../crates/hkask-won/schemas/README.md), and [`longitudinal-agent-harness-bindings.md`](../longitudinal-agent-harness-bindings.md).

---

## 2. Design Heuristic: Least Action

*Don't just do something, stand there.*

The Principle of Least Action is a physical metaphor for P5 and P7, not the normative source of P1–P12. Its architectural guidance is:

1. **Prefer lower total action over the obvious shortcut.** Short-term structural work can reduce long-term complexity.
2. **Prefer robust stationary points.** Good designs tolerate small perturbations without catastrophic behavior.
3. **Prefer local, evidence-based moves.** Global order should emerge from disciplined change rather than speculative master-planning.

This is the physical-register expression of V7, the limit as positive, in [`magnifica-humanitas.md`](magnifica-humanitas.md).

---

## 3. Conformance and Current Status

The principles are tracked as primitives with explicit status — `runtime_enforced`, `ci_enforced`, `test_pinned`, `documented_process`, or `gap` — in [`primitives.yaml`](../../../registry/primitives.yaml); their junctions and failure semantics are tracked in [`composition.yaml`](../../../registry/composition.yaml). They are not all enforceable merely because they are registered. A gap is a declared hole with an owner, and promotion from `documented_process` requires a named check in the same edit. `kask/scripts/check-primitives.sh` validates the inventory, `--run-checks` executes its runnable checks, and `.github/workflows/kask-invariants.yml` carries the CI wiring.

The Magna Carta's [IS vs OUGHT Status](magna-carta.md#is-vs-ought-status) distinguishes live enforcement from intended design. Current crate, server, tool, and skill inventories belong to [`MDS.md`](MDS.md), [`reference/mcp-servers/README.md`](../../reference/mcp-servers/README.md), and [`skills-and-composition.md`](../skills-and-composition.md), not this charter.

[^miller-ocap]: Miller, M. S. (2006). *Robust Composition: Towards a Unified Approach to Access Control and Concurrency Control*. Johns Hopkins University.

[^dublin-core]: Dublin Core Metadata Initiative. *DCMI Metadata Terms*. ISO 15836. <https://www.dublincore.org/specifications/dublin-core/dcmi-terms/>.
[^bibo]: D'Arcus, B. & Giasson, F. *Bibliographic Ontology (BIBO)*. <https://bibliontology.com/>.
[^pko]: Carriero, V. A. et al. (2024). "The Procedural Knowledge Ontology (PKO)." ISWC 2024 / PERKS Project. <https://w3id.org/pko>.
