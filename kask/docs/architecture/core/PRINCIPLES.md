---
title: "hKask Architecture Principles"
audience: [architects, developers, agents]
last_updated: 2026-12-09
version: "0.45.2"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# hKask Architecture Principles

**Purpose:** Twelve principles governing hKask architecture, grounded in the Principle of Least Action (§0). The first four principles are the Magna Carta principles; all remaining principles flow from them. In the contract system (see `zed-host-architecture-plan.md`), each principle can serve as a **goal principle** (driving the explicit user functional expectation of a contract) or a **constraining principle** (shaping how the goal is delivered without overriding it).

**Related:** [`AGENTS.md`](../../../../AGENTS.md), [`zed-host-architecture-plan.md`](../zed-host-architecture-plan.md)

**Cross-reference:** §1.6 Goal Principle Anchoring — see `zed-host-architecture-plan.md`.

---

## 0. Lazy Grounding: The Principle of Least Action

**hKask is grounded in laziness — the universe's, not ours.**

*Don't just do something, stand there.*

The Principle of Least Action says physical systems evolve through paths that minimize (or make stationary) action. Water, light, orbits, and fields do not "try harder"; they follow the path selected by minimum action.

This is the grounding model for hKask architecture:

1. **Least action is not always the obvious path.** Sometimes the straight line is worse than the cycloid; in architecture, short-term structural work can reduce total long-term complexity.
2. **Stationary action implies robustness.** Good designs tolerate small perturbations without catastrophic behavior.
3. **Global order emerges from local moves.** The system should evolve by disciplined, local, evidence-based changes rather than speculative master-planning.

Everything below is the architectural expression of this lazy-universe grounding.

---

## The primitive and composition registries (machine-checked)

Those principles are restated as enforceable primitives in
[`kask/registry/primitives.yaml`](../../../registry/primitives.yaml) — a
machine-readable inventory naming, for each invariant, its tier
(constitutional / architectural / runtime), its status
(`runtime_enforced` / `ci_enforced` / `test_pinned` / `documented_process` /
`gap`) and the exact check that backs the claim. The junctions between
primitives — goal lifecycle, authority, memory, skills, the fork seams,
the egress boundary — are declared in
[`kask/registry/composition.yaml`](../../../registry/composition.yaml) with
their preconditions, failure semantics and conformance pins, plus the draft
C0 co-research composition charter. Both are validated by
`kask/scripts/check-primitives.sh` (inventory only by default; `--run-checks`
executes each runnable check; CI runs the inventory gate) and wired into
`kask-invariants.yml`. A gap entry is a declared hole with an owner, not an
oversight; promotion from `documented_process` requires a named check in the
same edit.

## 1. The Twelve Principles

### 1.1 Magna Carta Principles (Foundational)

**Values grounding (2026-10-07):** P1–P12 are grounded in the dignity of the human person — the values charter is [`magnifica-humanitas.md`](magnifica-humanitas.md), distilled from *Magnifica Humanitas* (Leo XIV, 2026); the liberties charter is [`magna-carta.md`](magna-carta.md). The charter's eight values: V1 ontological dignity, V2 truth as common good, V3 accountability, V4 subsidiarity, V5 non-neutrality, V6 dignity of work, V7 the limit as positive, V8 universal destination & solidarity. Its discernment test, from the encyclical's own closing question: **does this make human life more human?**

#### P1 — User Sovereignty
Users own their data and delegation boundaries. Data categorization, control, and portability are first-class guarantees.

#### P2 — Affirmative Consent
Default is deny. Access requires explicit, scoped, version-aware, and revocable consent.

#### P3 — Generative Space
Within user-defined boundaries, hKask remains maximally generative. No hidden or engineer-only control plane.

**P3.1 — Social Generativity (v0.31.0):** The Generative Space is socially generative — it operates within the social conventions of the jurisdiction where it is used. Criminal or systemically harmful use is not generative; it is destructive to the Generative Space itself. Provider-side safety and refusal fallbacks remain the active defense. The former controls were aligned with:

- **OWASP Top 10 for LLM Applications** (primary reference): LLM01 (Prompt Injection), LLM02 (Insecure Output Handling), LLM04 (Model DoS), LLM06 (Sensitive Information Disclosure)
- **NIST AI RMF 1.0** (2023): Technical controls for validity, reliability, security, and resiliency
- **ENISA Multilayer Framework** (2024): Security-by-design for AI systems
- **Martin et al. (2025)** arXiv:2603.29878: Few-shot pattern-based detection as primary defense
- **Zaratiana et al. (2026)** arXiv:2605.07982: Schema-conditioned classification for LLM safeguards

They are the floor, not the ceiling — the Generative Space requires a safe container.

#### P4 — Clear Boundaries
P1–P3 are enforced through explicit capability boundaries: capability *separation* — a list of what a caller may reach, written by someone other than that caller. No ambient authority and no admin bypass. Per **Miller's Object Capability model** (Miller, 2006): no ambient authority; authority only attenuates, never amplifies.[^miller-ocap] hKask takes the separation principle and not the unforgeable-reference mechanism: a per-call token check whose value the caller supplies is not a boundary.

**P4.1 — Per-User Data Directory as Capability Enforcement Perimeter (v0.31.1, re-anchored):** The per-user data directory IS the enforcement perimeter. Each user's encrypted SQLCipher file (`{data_dir}/agents/{sanitized_name}/{sanitized_name}.db`) is the isolation boundary — no connection handle to another user's file means no cross-user data access is structurally possible. The `hkask-pods` crate (ActivePods, PodDeployment, PodFactory, PodRegistry, `PerPodToolBinding`, etc.) was **deleted** in the 2026-07-25 cleanup; the per-user data directory replaces the pod abstraction as the enforcement perimeter. Tool dispatch is scoped to the active user's MCP server bindings — cross-user dispatch is an invalid state because no user has a handle to another user's data directory. This structural perimeter is the whole of P4.1: it does not depend on any per-call check.

**P4.2 — Tool authority is separated, not re-checked per call (2026-08-12; topology corrected 2026-10-17; re-grounded after the swarm removal 2026-10-28):** `McpRuntime::invoke` meters and dispatches; it does not authorize. Its `agent: WebID` argument is an accounting identity, and its only pre-dispatch refusal is the runaway-loop call breaker (`EnergyBudgetExceeded`), which is fail-open on an agent the composition root never seeded. Which tools a caller may reach at all is decided at **three** boundaries, of which two are parent-written and one is the caller's own narrowing:

1. **The child's requested narrowing** — the per-request `tool_allowlist` on the inference IPC `create_worktree_thread` dispatch (`kask/crates/kask_bridge/src/inference_ipc_server.rs:954-960`, fail-closed on a missing narrowing). This list is written by the **caller** (`kask/crates/hkask-inference/src/inference_ipc_client.rs:318`), so it can only *narrow*, never grant: it is a requested scope, not an authority. An empty list deliberately creates an inference-only child, never grant-all.
2. **The parent grant** — the authority the narrowing is measured against. `worktree_tools` intersects the requested narrowing with the grant's tool set (`kask/crates/kask_bridge/src/delegation_grants.rs:85`) and requires the grant to carry `host/create_worktree_thread`; a missing token or a poisoned lock yields no ceiling at all. Grants are minted parent-side from `kask.mcp.delegated_tools` (`kask/crates/kask_bridge/src/mcp_servers/env.rs:93-109`, minting at `kask/crates/kask_bridge/src/delegation_grants.rs:19`) and revoked before an operator-requested unload (`kask/crates/kask_bridge/src/delegation_grants.rs:57`). This is the gate a caller cannot write.
3. **The per-server MCP env/credential allowlists** (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:26-443@BUILT_IN_MCP_SERVERS` and `kask/crates/kask_bridge/src/mcp_servers/env.rs:295@build_mcp_server_env`), fail-closed on an unknown server id.

There is no fourth gate. Per P4's object-capability reading, boundary 1 is explicitly *not* a boundary on its own — "a per-call token check whose value the caller supplies is not a boundary" — which is precisely why boundary 2 exists: authority attenuates through the child's narrowing, it never amplifies. Information flow is **not** gated: Defense Layer 5 (information flow control) is **absent by decision** (taint check removed: its inputs were constants), in the same register as Layer 3 (no instruction-hierarchy layer, by decision). Treat every tool path as taint-unaware.

---

### 1.2 Operational Principles (How We Build)

#### P2.1 — Shared vs Public Visibility (v0.31.0)
Shared data is **consent-bound** and must pass `require_sovereignty` + `require_capability` gates (P2/P4) — **both OUGHT, not yet implemented** (zero hits in `kask/crates/` as of 2026-09-04; see magna-carta.md IS vs OUGHT Status). Public data is **unrestricted** and requires no consent gate. Semantic memory defaults to **Shared**; only explicitly public artifacts (e.g., template registry) use **Public**. The live per-artifact classification is the `Visibility` enum (`kask/crates/hkask-types/src/visibility.rs:34-39`).

#### P5 — Essentialism & Minimalism
Remove before adding. Every module must earn existence by reducing total system action.

**P5.1 — Single Source of Truth for Skills (updated 2026-11-26):** Every skill has exactly one canonical source: its `SKILL.md` file in `.agents/skills/`. `SkillTool::run` resolves the current catalog and delegates body loading to the project-aware resolver injected at construction (`crates/agent/src/tools/skill_tool.rs:150-158`, the `with_body_resolver` seam; `run` at `:194`). The resolver is built by `skill_body_resolver_for_project` (`crates/agent/src/agent.rs:5539-5605@skill_body_resolver_for_project`) and registered at session setup (`crates/agent/src/agent.rs:1211@NativeAgent::register_session`). Project-local bodies come through project buffers, including unsaved edits and remote workspaces; global bodies come through the filesystem. Slash activation uses the same resolver (`crates/agent/src/agent.rs:2631-2726@NativeAgent::send_skill_invocation`). The `*.j2` files are companion resources retrieved through `render_template`, not a parallel skill specification. 67 skills are authored in `.agents/skills/` (`find .agents/skills -maxdepth 2 -name SKILL.md | wc -l`), and every one is available to every install and every user; skills and templates are evolving drafts with no release state (operator ruling 2026-09-26). PDCA iteration remains model-coordinated through the resolved body, `lisp_eval`, and `render_template`.

**P5.5 — Done Includes Removal (operator ruling 2026-09-26):** Writing the code is half the task. A code-producing task is done only when the new code is written *and* every excess or obsolete path it supersedes has been removed — the old code, its tests, its settings and its docs — with no compatibility state left behind (there is no backward-compatibility requirement). Without a removal step, a coding task is never done. The definition of done (`onto_anchor` → derived `definition_of_done`) therefore carries three checks: (1) the change names what it replaces, and that code is deleted in the same change; (2) tests of removed behavior are deleted, not kept green; (3) the change is measured — net lines, duplicate paths, surviving references (full-repo sweep of every removed identifier) — and a change that only adds is reported as incomplete. A new instance of an existing pattern is a signal to consolidate the pattern, not copy it (the 2026-09-26 pass replaced four copied process-global recorder hooks with one `RecorderHook`, and two skill-outcome recorders with one). This is P5's "remove before adding" applied to every task, not only to design. Every buildup pass is followed by a cleanup pass over what it touched (operator ruling 2026-09-26): stale citations and comments the buildup moved, test doubles that duplicate existing ones, test-only wrappers that exist only because a seam was missing, and copies that should have been one mechanism. The cleanup pass reports its own net lines; it is part of the work, not optional follow-up.

**P5.2 — 5W1H Ontological Core (v0.31.0):** Essentialism requires an anchor. The 5W1H framework — **Who, What, When, Where, Why, How** — is hKask's drop-dead-simple ontological core. Every artifact, module, representation, and claim in hKask must answer at least one of these six questions. An artifact that answers none is ontological noise and fails the minimalism test.

This is not abstract philosophy — it's an operational filter with teeth:

- **Who** — agent (generic), human user, per-user data directory, role, owner (anchored by P12 authenticated host mandate)
- **What** — entity, artifact, resource, data, input, output, state
- **When** — time, sequence, ordering, duration, schedule, temporal scope
- **Where** — location, per-user data directory boundary, namespace, domain, spatial context
- **Why** — goal, purpose, intent, constraint motivation, principle anchoring (anchored by P1–P4 Magna Carta)
- **How** — method, mechanism, procedure, transformation, execution path

The 5W1H core is grounded in Ontology Design Pattern (ODP) methodology as described by Norouzi et al. (2025, arXiv:2509.23776): instead of navigating entire complex ontologies, hKask extracts compact, requirement-driven patterns. The 6 questions are the universal requirements — the minimal set that distinguishes "understood" from "not understood."

**P5.3 — Minimalist Test (the 5W1H gate):** Before any module, type, or abstraction is added, ask: which of the 5W1H does it answer? If the answer is "none," the addition is a P5 violation. If the answer is "it bridges to a domain ontology that answers one," the bridge itself must justify its existence by the same test. Bridges earn their keep by connecting a 5W1H question to domain-specific depth — they are not free passes.

**P5.4 — Dual-Axis Ontological Framework (v0.31.0):** hKask anchors on two complementary ontological axes — no single source of truth, by design.

| Axis | Master Ontology | Question | Domain |
|---|---|---|---|
| **Process (Flow)** | PKO (Procedural Knowledge Ontology) | How did this come to be? What flow is it part of? | Procedures, steps, executions, actions, transformations — the *verb* dimension |
| **State (Entity)** | Dublin Core + BIBO | What is this? What type, who made it, when? | Entities, resources, types, metadata, relationships — the *noun* dimension |

Every artifact in hKask has both a state identity and a process identity — it is simultaneously a noun AND a verb. This is the Planck constant at the architectural level: you cannot reduce one axis to the other. And per Heisenberg, the more precisely you measure state (DC typing), the less you can know about process position (PKO flow), and vice versa. You are always sampling, never arriving at truth. The bridges are sampling instruments, not truth claims.

**Every MCP server uses BOTH axes.** Domain-specific bridges (SUMO, GOLEM, ML-Schema, OMC, SEPIO) are layered on top where DC+BIBO's state axis isn't specific enough for a domain. They are NOT alternatives to the dual-axis core — they supplement it.

| MCP Server | Process Axis | State Axis | Domain Bridge |
|---|---|---|---|
| **corpus** | PKO | DC+BIBO | GOLEM (narrative structure) |
| **curator** | PKO | DC+BIBO | — (the curator IS the 5W1H core applied as Socratic inquiry) |
| **experimentation** | PKO | DC+BIBO | — (experiment registry and scientific-hypothesis records; dual-axis dispatch at `kask/mcp-servers/hkask-mcp-experimentation/src/ontology.rs`, stamped on every tool response) |
| **kata-kanban** | PKO | DC+BIBO | — |
| **research** | PKO | DC+BIBO | — |
| **scenarios** | PKO | DC+BIBO | — |
| **media** | PKO | DC+BIBO | OMC (MovieLabs Ontology for Media Creation — `hkask-bridge-ontology/src/omc.rs`; added 2026-08-28) |
| **nostr-relay** | PKO | DC+BIBO | — (loopback Nostr relay archive; dual-axis dispatch at `kask/mcp-servers/hkask-mcp-nostr-relay/src/ontology.rs`; added 2026-11-12) |
| **nostr-client** | PKO | DC+BIBO | — (reads the configured Nostr identity and events from the local relay and the seed relays, stages/mirrors Blossom media, and initiates editor-approved note publication; dual-axis dispatch at `kask/mcp-servers/hkask-mcp-nostr-client/src/ontology.rs`; added 2026-11-12) |
| **nostr-blossom** | PKO | DC+BIBO | — (local loopback Blossom `BUD-01`/`BUD-02`/`BUD-06` media sidecar; dual-axis dispatch at `kask/mcp-servers/hkask-mcp-nostr-blossom/src/ontology.rs`; added 2026-11-17) |
| **wallet** | PKO | DC+BIBO | — (Cashu e-cash + NWC Lightning; dual-axis dispatch at `kask/mcp-servers/hkask-mcp-wallet/src/ontology.rs`) |


> **Note (v0.45.1, current 2026-12-04):** The 11 servers above (239 registered tools) are the on-disk set, registered in `BUILT_IN_MCP_SERVERS` (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:26-443@BUILT_IN_MCP_SERVERS`; curator may be unloaded via `kask.mcp.overrides`). The companies server and the FIBO ontology rung were removed on 2026-10-18 (operator ruling: the platform is a general co-researcher, not a financial-research tool) — no FMP/EODHD call path survives and no credential is requested for either. Model training and its LoRA-adapter inference path were removed with the training server on 2026-10-17 because they are outside the co-researcher mandate; the spreadsheet and portfolio servers were removed with their capabilities on 2026-10-15. Skill lifecycle uses the in-process `SkillTool`; memory lives in SQLCipher stores (`curator.db` and `curator-private.db`); `docproc` and `replica` remain folded into `corpus`. The shared ML-Schema vocabulary is retained for classifying research content, not as an executable training domain. The condenser library crate (`kask/crates/hkask-condenser`) remains for in-process thread condensation via `kask_bridge::BridgeThreadCondenser`.

**Bridge locations (v0.33.0 — single shared crate):**
- Universal axes (DC+BIBO+CiTO state, PKO process) and published domain vocabularies (SEPIO, GOLEM, ML-Schema, OMC, W3C RDF Data Cube, SUMO, schema.org) live in the shared crate `kask/crates/hkask-bridge-ontology/`. The domain-selection logic (`OntologyAxis`, `OntologyNamespace`, `OntologyAnchor`, `select_ontology_anchor`) lives in the same crate.
- Architectural invariant (user directive 2026-08-05): ontologies are domain maps; MCP servers are functional-area maps; these are orthogonal. No ontology vocabulary lives inside an MCP server. Every server that does tagging depends on `hkask-bridge-ontology`.
- Server-local ontology modules (`kask/crates/hkask-media/src/omc.rs`, `kask/mcp-servers/hkask-mcp-experimentation/src/ontology.rs`, `kask/mcp-servers/hkask-mcp-nostr-relay/src/ontology.rs`, `kask/mcp-servers/hkask-mcp-nostr-client/src/ontology.rs`, `kask/mcp-servers/hkask-mcp-nostr-blossom/src/ontology.rs`) are dispatch-only — they re-export the shared crate's verified terms and define zero local ontology constants.
- The former condenser-local `OntologyNamespace`/`OntologyAxis`/`OntologyAnchor`/`derive_ontology_anchor` moved to the shared crate's `axis` module; the condenser re-exports them. `derive_ontology_anchor`'s substring-on-tool-names classifier was replaced by `select_ontology_anchor(domain)`, which centralizes the domain-selection logic in one place.

#### P6 — Space for Per-User Data Directories
hKask exists as a generative container for **human user agency** (each user via their own per-user data directory) and **AI tools** (skills + MCP servers), coordinated by the Curator — a native in-process agent (D2) running inside zed-kask, not a daemon — under sovereignty and capability constraints.

**P6.1 — Per-User Data Directory Model (v0.31.1, re-anchored from v0.29.0 Per-UserPod):** Each user inhabits exactly one persistent per-user data directory (1:1; multi-persona removed). The data directory IS the deployment unit — not a cache entry in a shared manager — and persists for the life of the account. A user's data directory owns its SQLCipher file (`{data_dir}/agents/{sanitized_name}/{sanitized_name}.db`), its Regulation runtime (per-user variety counters), and its MCP server bindings (no cross-user dispatch). The per-user data directory makes shared state structurally impossible. The `hkask-pods` crate (ActivePods, PodDeployment, PodFactory, PodRegistry, PodContext, PerPodLedger, LoopScheduler, AgentPod, PodKind, PodLifecycleState) was **deleted** in the 2026-07-25 cleanup; the per-user data directory replaces the pod abstraction. See `zed-host-architecture-plan.md` §13.3 for the composition-root wiring.

#### P7 — Evolutionary Architecture
Types and seams should emerge from real usage, not speculative abstraction.

---

### 1.3 Regulatory Principles (How We Sustain)

#### P8 — Semantic Grounding
System claims must be grounded in traceable, provenance-aware representations.

**P8.1 — Ontological Bridging (v0.31.0):** The 5W1H core (P5.2) is the default grounding level. Anchored beneath it are two complementary ontological axes — no single source of truth, by design.

**Dual-axis grounding:** Every artifact carries both a state identity (DC+BIBO — the noun) and a process identity (PKO — the verb). You cannot reduce one axis to the other, and per Heisenberg, the more precisely you sample one, the less you can know about the other. Bridging is always sampling, never arriving at truth. The bridges are sampling instruments calibrated to universal anchors (PKO namespace, DC namespace) but deployed from domain-specific perspectives.

**Every bridge follows the `sumo.rs` pattern (v0.33.0 — shared-crate variant):**

1. **Concept URI constants** — `pub const CONCEPT_NAME: OntologyConcept = "namespace:LocalName"` — in the shared `hkask-bridge-ontology` crate's domain submodule.
2. **Field-to-concept mapping functions** — `pub fn internal_field_to_ontology(field: &str) -> Option<OntologyConcept>` — server-specific dispatch stays in the server; the vocabulary it references lives in the shared crate.
3. **Pinned-source build** — `sha2` verifies each vendored source; `oxrdf`/`oxrdfio` parse RDF during the build. The resolver does not fetch sources at runtime.
4. **No reasoners, no graph databases** — bridges are vocabulary layers, not ontology engines. The full vocabularies are read from pinned sources for their terms, labels, direct parents and published definitions; axioms are never evaluated.

**Bridge hierarchy (v0.33.0 — single shared crate):**
- **Universal anchors + domain supplements:** `crates/hkask-bridge-ontology/` — the single shared vocabulary crate. Owns DC+BIBO+CiTO (state axis), PKO (process axis), published domain vocabularies (RDF Data Cube, SEPIO, GOLEM/CIDOC-CRM/LRMoo, OMC, ML-Schema, P-Plan, PROV, RDF/RDFS), full SUMO and schema.org. Also owns the domain-selection logic (`axis` module: `OntologyAxis`, `OntologyNamespace`, `OntologyAnchor`, `select_ontology_anchor`). Every server that does tagging depends on this crate.
- **Server-specific dispatch:** Servers keep only their own dispatch helpers (mapping their tool names or provider field names to the shared vocabulary) — e.g. `tool_to_omc` in media. These are the server's business, not the ontology's.

The bridge's named constants are small consumer-facing selections, not the limit of term resolution. The sourced index reads published terms, direct relations and definitions when supplied; it does not run an ontology reasoner.

The architectural invariant (revised 2026-09-27, operator directive "all of the ontologies — not fragments"): **published vocabularies resolve from pinned source distributions, not hand-picked term fixtures**. Current pinned coverage: SUMO, schema.org, DCMI/BIBO/CiTO, PKO/P-Plan/PROV, SEPIO, GOLEM/CIDOC-CRM/LRMoo, OMC, ML-Schema, RDF/RDFS and W3C RDF Data Cube. The local `sdmx:` Information Model aliases and five unlicensed `dlp:` constants were removed; unmatched concepts are not rebranded as `qb:` terms. A source may omit a definition; do not fabricate one. Servers still interact through the bridge's thin API (named constants, `resolve_term`, `canonicalize_terms`); the dual-axis core (PKO + DC+BIBO) remains the artifact anchoring baseline (`kask/crates/hkask-bridge-ontology/sources/SOURCES.lock`, `src/term_resolution.rs`).

**P8.2 — Agent Output Grounding (v0.38.0):** LLM-produced agent output is grounded against a field → tool contract per invocation. The contract declares which output fields must be sourced from successful tool calls vs. inferred by the LLM. Unsourced fields are nulled before the response persists; narrative is scanned for leaked removed values. The six-valued provenance vocabulary (Sourced / Inferred / Derived / UncommissionedInference / Narrative / Unsourced) distinguishes commissioned judgment from uncommissioned inference and platform derivations — do not collapse the latter into Unsourced.

**P8.3 — The Fallback Ladder (v0.39.0):** Ontology anchoring is a scope-broadening walk, never a single pick. When a concept has no fit in the narrowest applicable ontology, the anchor falls to progressively broader scopes until one fits:

1. **Domain supplement** — a pinned published domain term (W3C RDF Data Cube, OMC, PKO/P-Plan/PROV, SEPIO, GOLEM/CIDOC-CRM/LRMoo, ML-Schema, RDF/RDFS). Never force a concept into an ontology that has no place for it.
2. **Derived concepts** — authority-cited compositions and operator rulings recorded in the derived registry.
3. **Upper ontology** — full pinned SUMO: formal categorization when no domain or derived concept fits.
4. **General vocabulary** — full pinned schema.org, after SUMO so a formal category is preferred.
5. **State-axis published senses** — Dublin Core, BIBO and CiTO after schema.org; these remain visible as alternatives without outranking a formal category. PKO participates in domain term resolution; `select_ontology_anchor` separately selects PKO process and DC state identities for artifacts.
6. **Interrogative ground** — the 5W1H core (P5.2): the guaranteed final rung.

When several rungs publish the same word, the first is the resolution and every other sense is returned alongside it — the ambiguity stays visible, never silently resolved.

The invariant: **nothing is ever untagged.** SUMO and the 5W1H core exist precisely so the ladder always terminates on a real anchor. Skipping rungs to force a fit, or stopping above a rung that fits (emitting no tag), both violate the ladder.

**P8.4 — Entropy-Matched Computation (D/P Routing) (v0.42.0, operator-ratified 2026-09-27):** Every computation step routes to the machine whose conditional entropy matches the task's. Where the answer is pinned and verification is cheap, the step is **D** (deterministic oracle — `lisp_eval`, `lean_check`, `cargo`, server-side oracles such as the `scenario_*` tools). Where knowledge is exhibited only in data, the step is **P** (learned model), split by its collapse path: propose-verify (P step, D gate), explicit probabilistic compute (D server over P inputs), or calibrated forecast (P judgment scored against external ground truth). The boundary is the verification-cost frontier, and it moves: a P step that could be D is a precision-improvement candidate; a D step where the answer has genuine multiplicity is false certainty. A step's regime is part of its provenance — the ex-ante routing face of P8.2's ex-post lattice (`tool_verified > model_inference`). The ruling vocabulary lives in the derived registry (`entropy`, `deterministic_computation`, `probabilistic_computation`, `verification_oracle`, `calibrated_forecast`); the frontier itself (which oracles exist, at what price) lives in prose here and drifts acceptably — the vocabulary must not freeze it.

**Enforcement status (honest, per the advertised-invariants rule):** the D/P labelling convention is adopted forward-looking — every computation-prescribing SKILL.md authored or materially revised carries a D/P labelling section naming each step's regime and oracle. Baseline at adoption (audited 2026-09-27 by filesystem walk): 12 of 55 computation-prescribing skills carried a D/P section; the convergence was completed 2026-09-28 through operator-directed measured batches (12 → 55 of 55 — skills that already carried the substance as Step-types tables were relabelled rather than duplicated; the detector's oracle vocabulary was widened 2026-10-08 to admit benchmark-prescribing skills — 61 of 61), and the forward-looking rule remains for new and materially revised skills. The presence floor is mechanically enforced: check 5 of `kask/scripts/audit/skill-corpus-prescreen.sh` (codified 2026-09-28 from the repeatedly hand-run filesystem walk) flags every computation-prescribing SKILL.md that carries no D/P labelling section. Structural presence is the audit floor, not the ceiling: a section that labels a `lisp_eval`-calling skill "all P" is checkably wrong — and since 2026-10-08 it is checked: check 6 of the same prescreen flags a computation-prescribing SKILL.md that names a D oracle but asserts no D regime anywhere in the file (the conservative whole-file floor — a file whose Instructions carry inline (D) markers passes even if its section mislabels). The routing correctness of any given label is P — critiqued by the operator and by the oracle it names. Since 2026-10-18, check 7 of the same prescreen also flags every SKILL.md body that does not state both an initial and a target condition; its selftest pins canonical and compact positive forms plus initial-only, target-only and frontmatter-only negative controls. Check 7 is only S13's syntax floor: the named Check signal, threshold, iteration bound and Act re-entry still require read-triage.

#### P9 — Homeostatic Self-Regulation
The system must remain observable and self-correcting through cybernetic feedback loops.

**§9.1 — Regulation Span Coverage (v0.31.0)**

Regulation (Cybernetic Nervous System) spans are the primary observability primitive. Every subsystem must emit canonical `reg.*` spans for every security-sensitive, resource-sensitive, and correctness-sensitive operation. Essential domains carry typed `RegulationSpan` enum variants (P8 — Semantic Grounding), are registered in `CANONICAL_NAMESPACES`, mapped to a `SpanCategory`, and connected to a cybernetic loop via ν-events. The `reg.*` prefix is reserved for these canonical spans — every `reg.*` tracing target MUST be registered. Performative telemetry (CLI, API middleware, and other observability logs) uses `hkask.*` tracing targets, NOT `reg.*`; those are deliberately NOT registered, NOT categorized, and NOT loop-connected — they are observability logs, not regulated variables. The two are distinguished by registry presence: `SpanNamespace::new` accepts only canonical spans.

**§9.2 — Skill Outcome Measurement (supersedes the v0.31.0 six-span convention, 2026-09-08)**

Skills are measured by execution outcome, recorded at runtime: `SkillTool::run` fires `agent::record_skill_outcome(skill_id, invoker, success, error)` at its outcome points (`invoker` is the session agent id — `Curator` or `Zed Agent` — or `delegated` for inference-IPC `host/skill`; operator ruling 2026-09-26: capture covers every agent) (rendered envelope → success; missing dependencies or unreadable body → failure). Not-found and authorization-denial are request errors, not skill outcomes — neither is recorded. The composition root (`crates/zed/src/main.rs`) wires the hook to `RegulationLedger::record_skill_span(skill_id, "outcome", payload)`, stored in the bounded `SkillSpanStore` (`kask/crates/hkask-regulation/src/runtime.rs`); the metacognition loop's `sense_feedback_drift` reads the store for per-skill success-rate decline and escalates drift. Pinned by `skill_outcome_recorder_records_and_is_replaceable` + `test_skill_tool_records_outcome` (agent crate).

Skill outcomes and operator feedback both have live writers. `SkillTool::run` records activation outcomes in the bounded `RegulationLedger` working view (`crates/zed/src/main.rs:978-1015@main`). The Curator-only `record_skill_feedback` tool is the one writer to the operator-feedback recorder (applying curator advice records no skill verdict), whose composition-root implementation first persists a `reg.skill.<id>.operator_feedback` sense record synchronously to `RegulationArchive` and reports failure to the caller; only after persistence does it enqueue the live ledger update (`crates/zed/src/main.rs:3360-3378@upgrade_regulation_archive`; `kask/crates/kask_bridge/src/memory/curator_stores.rs:33-82`). Startup reloads valid archived observations chronologically into the bounded working view while malformed records remain archived but excluded from drift sensing (`kask/crates/kask_bridge/src/memory/curator_stores.rs:85-130`). The loop measures activation reliability and operator acceptance; it does not infer downstream work quality from activation alone. Skill evaluation is logically separated from skill execution (operator ruling 2026-09-24; Goodhart's law): the operator evaluates skills in the algedonic review with the Curator, so `record_skill_feedback` is registered only in Curator sessions and an executing session can record outcomes and propose changes but never rate a skill or accept its own change (repair plan P6). Tool failures that occur while a skill is active in a thread are captured mechanically as `reg.skill.<id>.tool_failure` (invoker, tool, error; `Thread::run_tool` → `agent::record_skill_tool_failure` → `kask_bridge::persist_skill_tool_failure`), unclassified evidence for the gemba walk. The whole loop — observe, algedonic-review evaluation, proposal, delegated execution, verification — is diagrammed as `DIAG-ARCH-LEARNING-LOOP-001` in [`../../diagrams/architecture.md`](../../diagrams/architecture.md#skill-learning-loop).

| Event surface | Actual emission | Regulation consumption |
|---|---|---|
| MCP tool body | `execute_tool` scopes inference usage, stamps optional ontology metadata, and returns a success envelope with `duration_ms` and `usage`; typed failures remain native errors (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:71-89`) | None directly: the child wrapper emits no duplicate outcome record |
| Governed MCP dispatch | `McpRuntime::invoke` charges the per-agent call cap and emits cap diagnostics at `reg.mcp.cap` (`kask/crates/hkask-mcp/src/runtime.rs`) | It persists one `RegulationRecord` with `SpanKind::ToolCompleted`; `reg.mcp` is the warning target if persistence fails (`kask/crates/hkask-mcp/src/runtime.rs`) |
| Agent-path MCP outcome | Process-global recorder forwards server/tool success and error kind into the shared ledger (`crates/zed/src/main.rs:943-975@main`) | `ToolReliabilitySensor` reads the ledger outcome breakdown |
| Skill activation | Process-global skill outcome recorder writes `reg.skill.<id>.outcome` payloads (`crates/zed/src/main.rs:978-1015@main`) | Metacognition senses per-skill activation reliability |
| Operator skill feedback | The Curator-only `record_skill_feedback` rating uses the process-global feedback recorder; its production implementation persists to `RegulationArchive` before acknowledging the write (`crates/zed/src/main.rs:3360-3378@upgrade_regulation_archive`; `kask/crates/kask_bridge/src/memory/curator_stores.rs:33-82`) | Startup hydration rebuilds the bounded ledger view from valid chronological archive records; metacognition trends operator acceptance (`kask/crates/kask_bridge/src/memory/curator_stores.rs:85-130`) |

**§9.3 — Board-backed algedonic review (2026-09-26)**

An alert delivered to the Algedonic review board creates a card, or adds a
repeat observation to the existing open condition card. Fresh self-recovery is
recorded as evidence and moves the card to Review, never Done. The operator, or
the Curator under a grant recorded on the card, verifies through
`kanban_task_verify`. The seven-day post-advice observation belongs in that
verification evidence, not in a separate queue, receipt or progress score.
The rollout `ImpactReport` channel was removed 2026-10-31 with the
swarm-era event store.

**§9.4 — Persistent-condition telemetry coalescing (2026-09-17)**

`LoopMetricsTelemetry` is transition-oriented. A timestamp-free semantic fingerprint covers deviation metric, value, set-point, magnitude, direction, and computed advisories. The first condition and every changed fingerprint emit immediately. Semantically identical scheduled cycles are coalesced; the existing 360-tick hourly boundary emits one `steady_state_heartbeat` carrying `suppressed_steady_state_cycles`. Clearing emits immediately with `condition_cleared`. Rollout impact reports force emission even when the condition fingerprint is unchanged.

The same transition discipline governs the log surface (2026-10-31; updated 2026-11-17): the degradation warn arm in `build_regulation_action` (`reg.tool` tool-reliability) warns on entry and on a changed `(value, set-point)` reading, coalesces an unchanged persistent condition (its steady state is carried by the board's open condition card and the telemetry heartbeat), and emits one clearing line while re-arming the warn (`native_first_rate` alerting was retired on 2026-11-17 in `d5b02f4691` and remains report-only in `RegulationLedger::native_first_rate` for `curator_status` and session-start readouts). Observed motive: a frozen reading re-warned byte-identically on every 10-second scheduled tick.

This does not change board condition matching, archive retention, or the in-memory alert-log cap. `RegulationArchive` remains time-bounded by maintenance. Coalescing prevents unchanged loop-quality records from consuming the operational read budget. Idle heartbeats remain hourly and continue reporting the alert-log fill state.

**§9.5 — Operational algedonic recency (2026-09-17)**

`curator_algedonic_log` is an incident-response view: within its requested time window and 500-row bound, it returns newest events first and declares `ordering: "newest_first"`. The storage layer keeps this operation separate from chronological `query_algedonic`, so weighted replay and historical processing remain oldest-first. Ordering does not alter category selection, act-phase filtering, archive retention, or the ledger alert-log cap.

**§9.6 — Algedonic emission and board-retry discipline (updated 2026-12-07)**

A persistent escalation condition emits to the live Curator channel once per transition; recurrences advance `RuntimeAlert::occurrence_count` and do not re-emit. A per-condition pending-alert ledger tracks emission and retention separately: archive fallback persists once per condition (failed persistence retries), board delivery is retried while unconfirmed at a bounded cadence (five regulation cycles), and any board confirmation clears the pending retry. A confirmed board card keeps receiving repeat observations as comments (`Confirmed(None)`) without replaying live/archive events. Clearing the disposition clears the ledger entry, so a recurrence is a new transition. The honest-failure contract is unchanged: when no board, no archive, and no live channel ever accepted a condition, `CRITICAL: Algedonic alert LOST` is emitted per occurrence — emission is deduped, loss never is. Call-cap exhaustion is not coalesced: each alert requires a new transition into exhaustion. A cap that stays empty across ticks does not re-alert on repeated refused calls; a later credit or refill followed by a fresh exhaustion is a new observation.

> **Deleted rows (v0.31.0, in-process pivot; recount 2026-11-18):** The `reg.cli` (CLI command dispatch), `reg.api` (API middleware), `reg.deploy` deployment-sessions row, and `reg.deploy` backup-export-lifecycle row are removed. The standalone `kask` CLI is gone entirely — no `kask` binary ships (the only bin targets in `kask/` are the 11 MCP server executables plus the tooling binaries — the feature-gated `mcp-test-fixture` test fixture, the `hkask-lisp` form checker `check-skill-lisp-forms`, the two `hkask-regulation` checkers `check_principle_constraints` and `check_test_evidence` (`kask/crates/hkask-regulation/src/bin/`), the two `hkask-storage` maintenance binaries, and the `dme-harness` harness); the HTTP API (`hkask-api`) is deleted; cloud deployment and backup-export lifecycle are deleted.

**§9.7 — Event emission pattern**

There is no universal tracing-message contract across the process boundary.
Server tool wrappers emit message `REG` at target `reg.tool`; managed runtime
completion persists a typed `RegulationRecord`; cap and persistence diagnostics
use `reg.mcp.cap` and `reg.mcp`. Documentation must name which substrate carries
an event rather than treating every `reg.*` target as a ledger span. Typed
records carry WebID identity; tracing events carry the fields shown in the table
above.

---

### 1.4 Agent Principles (Nature of Agency)

#### P10 — User Agency
Users act as agents in the AI world through their per-user data directory. User agents present in A2A as agents (the generic "agent" concept is preserved); the hKask-specific bot/userpod role taxonomy is removed. User agency is bounded by sovereignty (P1) and capability (P4) — the per-user data directory is the unit of agency, not a separate "userpod" or "bot" role.

#### P11 — Digital Public/Private Sphere
Users, via their per-user data directory, can explicitly control what is private versus shared; visibility is consent-governed. (The generic "agent" concept remains for A2A interop.)

**P11.1 — SQLCipher File as Private Sphere Boundary (v0.29.0; confidentiality claim corrected 2026-10-18, decision B.3 Option A):** The private-sphere boundary is (i) structural isolation of the per-user data directory and (ii) the keychain-held passphrase (`HKASK_DB_PASSPHRASE` / the stored secret) — NOT the database file itself. Each user owns their own encrypted file at `{data_dir}/agents/{sanitized_name}/{sanitized_name}.db`. No cross-user data access is structurally possible — a user cannot accidentally query another user's data because it has no connection handle to that file. Backup IS copying the SQLCipher file; the file remains recoverable by design (first-run provisioning defaults to a source-public passphrase, changeable via the settings UI or `HKASK_DB_PASSPHRASE`) — so a copied file that still uses the default is NOT confidential against an attacker who holds the source. A confidentiality claim against copied-file disclosure requires the user to have changed the passphrase.

#### P12 — Authenticated Host Mandate
Every action should have an accountable host identity. The current system surfaces,
rather than hides, the two startup fallbacks: the editor proceeds immediately with
agent identity `kask` when the Zed account has not resolved
(`crates/zed/src/main.rs:1436-1451@main`), while an MCP child with missing or invalid
`HKASK_WEBID` warns and uses the anonymous WebID
(`kask/crates/hkask-mcp-server/src/server/transport.rs:95-107`). The latter is a
degraded attribution state, not a claim of authenticated agency.

**P12.1 — Surface-Host Mapping (v0.31.0, in-process pivot):**

The editor process hosts the Agent panel, Curator, shared Regulation graph, and managed MCP runtime. The 11 MCP servers are child processes over stdio, not a second in-process surface. Inline D18 widgets and the four Steer panels (`kanban_panel`, `media_panel`, `nostr_panel`, `scenarios_panel`) are the live interaction surfaces.

| Surface | Host | WebID Source | Storage | Keychain |
|---------|------|-------------|---------|----------|
| **Agent panel and Steer panels** | Human user plus native Curator | Current Zed username when available; nonblocking `kask` fallback at startup (`crates/zed/src/main.rs:1436-1451@main`) | Internal data root plus visible artifact root by artifact class | `hkask-keystore` uses `oo7` for sovereignty entries |
| **Managed MCP children** | Per-child `ServerContext` | `HKASK_WEBID`, with warning + anonymous fallback when absent/invalid (`kask/crates/hkask-mcp-server/src/server/transport.rs:95-107`) | Per-server/agent DBs and allowlisted artifact routes | Credentials are injected as filtered child env; inference config reads env only |

**Two-agent pattern (operator ruling 2026-12-07):** The agent panel hosts the user's Zed agent and the Curator as **distinct agent identities on one shared native engine**. They are separate sessions/threads, not two participants in one conversation. The user speaks to the selected agent; the Curator's regulation loop and memory are shared infrastructure, and Curator turns are ingested into curator memory. The former "dual-presence" description (one conversation, two participants) was a design aspiration, not the implemented model; it is retired. The old `kask curator chat` REPL command is deleted.

**WoN accountable-host binding:** A WoN event is signed by the participant the record names. The editor admission path requires the `host/sign_nostr_note` grant, an allowed WoN kind, and the canonical encoding of the validated record (`kask/crates/kask_bridge/src/nostr_signing.rs:698-709,756-769,883-889`); the signer re-validates the signed event before it leaves the editor (`kask/crates/kask_bridge/src/won.rs:29-33`). A Rubric Result signer must be its assessor (`kask/crates/hkask-won/src/codec.rs:298-315`), and the assessment DM recipient must be its submitter (`kask/crates/kask_bridge/src/nostr_dm.rs:606-626`). This is accountable host identity at the protocol boundary — not a claim that a signature proves the verdict true or that a key holder is a legal person.

[^dublin-core]: Dublin Core Metadata Initiative. *DCMI Metadata Terms*. ISO 15836. <https://www.dublincore.org/specifications/dublin-core/dcmi-terms/>.
[^bibo]: D'Arcus, B. & Giasson, F. *Bibliographic Ontology (BIBO)*. <https://bibliontology.com/>.
[^pko]: Carriero, V. A. et al. (2024). "The Procedural Knowledge Ontology (PKO)." ISWC 2024 / PERKS Project. <https://w3id.org/pko>.
[^miller-ocap]: Miller, M. S. (2006). *Robust Composition: Towards a Unified Approach to Access Control and Concurrency Control*. Johns Hopkins University.
[^onto4mat]: Hepworth, A. J., Baxter, D. P., & Abbass, H. A. (2022). Onto4MAT: A Swarm Shepherding Ontology for Generalized Multiagent Teaming. *IEEE Access*, 10, 59843–59861. https://doi.org/10.1109/ACCESS.2022.3180032 — prior art for multi-agent teaming concepts.

---
