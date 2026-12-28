---
title: "Neuro-Symbolic AI & Curator Master-Loop Recomposition — Reference Model Commentary and Architecture Plan"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-27
version: "0.1.0"
status: "Active"
domain: "Composition"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# Neuro-Symbolic AI & Curator Master-Loop Recomposition — Reference Model Commentary and Architecture Plan

> **Provenance and licensing note (`zk-ref-open` commentary form, D10 `operator_owned`).**
> - **Reference model origin:** Vaishak Belle & Gary Marcus (2026), *"The Future Is Neuro-Symbolic: Where Has It Been, and Where Is It Going?"*, Proceedings of the Fortieth AAAI Conference on Artificial Intelligence (AAAI-26), pp. 40954–40961, Association for the Advancement of Artificial Intelligence (Copyright © 2026 AAAI, All Rights Reserved).
> - **Stands in for:** The AAAI-26 paper is under publisher copyright and cannot be redistributed raw in `zk-ref-open`. This operator-authorized, own-words definitional commentary and architectural plan stands in for the origin work's conceptual taxonomy, failure-mode diagnoses, and neuro-symbolic design considerations as applied to zed-kask's deterministic/probabilistic (`D`/`P`) routing, ontological anchoring, symbolic verification, and Curator regulation loop.
> - **Companion design authority:** SakanaCode Agent-to-Model Loop Composition Reference Model (`kask/docs/research/sakanacode-loop-composition-reference-model.md`, `corpus:zk-ref-open::fine:utf8-73616b616e61636f64652d6c6f6f702d636f6d706f736974696f6e2d7265666572656e63652d6d6f64656c2e6d64:15`).
> - **Ontology anchors (`onto_anchor`, checked 2026-12-27):** `cso:neurosymbolic_ai`, `derived:cybernetics`, `cso:ontology`, `cso:reasoning`, `derived:abductive_inference`, `cso:temporal_logic`, `cso:epistemic_logic`, `derived:reference_model`, `derived:literary_composition` (disambiguated from media-only `omc:Composition`). Unmatched terms (`reasoning shortcut`, `loop composition`) return `resolution: null` and carry no invented URI.

---

## 1. Definitional Summary of Belle & Marcus (AAAI-26)

Belle & Marcus (2026) frame neuro-symbolic AI (`cso:neurosymbolic_ai`) not as a single unified algorithm, but as a **"broad church"** of architectures coupling statistical pattern recognition with explicit symbolic representation and reasoning. The paper rejects the "scaling is all you need" thesis and synthesizes:

1. **Six persistent limitations of purely neural models:** (1) structured/compositional reasoning and causality vs. correlation, (2) high data requirements where expert knowledge already exists, (3) difficulty integrating explicit domain/commonsense knowledge, (4) black-box opacity, (5) inability to provide hard constraint guarantees, and (6) catastrophic degradation under distribution drift.
2. **Seven active neuro-symbolic directions:**
   - *Knowledge graphs and expert knowledge integration* (combining learned representations with structured background knowledge).
   - *Neuro-symbolic programs* (probabilistic logic programs such as DeepProbLog vs. fuzzy/real-valued logics such as Logic Tensor Networks).
   - *Differentiable / inductive program synthesis* (learning explanatory logical rules from noisy data or enforcing programmatic structure).
   - *Training neural networks with logic formulas* (semantic loss, MultiplexNet).
   - *Semantics* (probabilistic vs. fuzzy truth; neuro-symbolic learning framed as **abduction** — Tsamoura, Hospedales, & Michael 2021).
   - *Static vs. dynamic settings* (**temporal/dynamic logic**, reward machines for sequential agents — Icarte et al. 2022).
   - *Leveraging LLMs via decoupled symbolic pipelines* (Logic-LM / Wolfram Alpha symbolic executors, external working memory for multi-step deduction, symbolic world models, and formal proof assistants such as Lean in AlphaProof).
3. **Three load-bearing architectural considerations:**
   - *Diversity of approaches:* Heterogeneous symbolic oracles are expected; forcing every domain into one formalism is premature.
   - *Balancing reasoning and learning:* Choosing the right logic for the domain (propositional, relational, **temporal/dynamic**, and **epistemic logic** — e.g. theory-of-mind / knowledge-state tracking) and deciding what is expert-specified vs. data-derived.
   - *Knowledge vs. correctness:* High-level constraints can be violated after training or satisfied for the wrong reasons (**reasoning shortcuts** — Marconato et al. 2023), and formal approaches cannot capture all **non-quantifiable human harms** (Belle 2023).
4. **Two concrete failure gaps in tool-augmented LLMs** (citing Marcus & Davis 2023):
   - **The Translation Gap:** LLMs lack reliable domain/commonsense grounding to translate informal natural-language problems into faithful formal symbolic inputs.
   - **The Tool-Use Gap:** LLMs do not reliably know *when* or *how* to invoke external symbolic solvers and interpret their outputs.

---

## 2. Mapping onto zed-kask's Neuro-Symbolic Surface (`IS` vs. `OUGHT`)

zed-kask already instantiates the **decoupled LLM + symbolic executor + external working memory** branch of Belle & Marcus's taxonomy (`kask/docs/architecture/core/co-research-environment.md`), keeping verification out of model weights and inside inspectable harness tools:

- **Deterministic / Symbolic Oracles (`D`):**
  - `onto_anchor` (`crates/agent/src/tools/onto_anchor_tool.rs`): 5-rung deterministic ontology ladder (domain supplements → derived concepts → SUMO → schema.org → DC/BIBO/CiTO; null on unmatched).
  - `lisp_eval` (`crates/agent/src/tools/lisp_eval_tool.rs`): sandboxed, bounded S-expression evaluator executing skill structural gates (`RR-1..4`, `PS-1..3`, `CC-1..5`, `CP-1..4`, `KI-1..3`, `ESS-1`, `PC-1`, `ZRS-1`).
  - `lean_check` (`crates/agent/src/tools/lean_check_tool.rs`): Lake-backed dependent-type proof checker with `#print axioms` auditing.
  - `render_template`: deterministic Jinja2 prompt scaffolding feeding `P`.
  - `zk-ref-open`: sealed, hash-bound external reference-model corpus.
- **Probabilistic / Generative Layer (`P`):** LLM proposals routed via `region-routing` (`SD`, `SP`, `Sem-D`, `Sem-P`) and `pragmatic-semantics` (P8.4 entropy-matched computation).
- **Cybernetic Regulation & Human Seat:** `crates/agent/src/turn_loop.rs` (concrete 8-leg host driver), `kask/crates/hkask-regulation/src/cybernetics_loop.rs` (Loop 6), `kask/crates/hkask-regulation/src/metacognition.rs` (30s governance loop with variety deficit and label-validity divergence), and the Human Principal Investigator holding judgment and veto.

### Five Gaps Identified by Applying Belle & Marcus to zed-kask

1. **Unmeasured `P→D` Translation & Tool-Use Failures:** `turn_loop.rs` executes tools without emitting typed neuro-symbolic receipts (`region`, `oracle`, `passed`, `translation_gap`) into `RegulationLedger`. S1 (fast turns) and S4 (`MetacognitionLoop`) are decoupled with excessive delay.
2. **Reasoning Shortcuts Behind Structural Gates:** `lisp_eval` gates verify structural shape and membership (e.g. `CP-1` checks cited source IDs exist), not semantic faithfulness. Pairing structural gate pass rates with `metacognition.rs`'s label-validity divergence (automated pass ≥ 0.85 vs. operator acceptance ≤ 0.50) turns an existing sensor into a live shortcut detector.
3. **Missing Generalized Epistemic & Temporal Invariants:** Fiction co-composition has `CC-1` (epistemic-leak check: was fact $f$ known before reference?), but code/research work lacks an equivalent deterministic observation-before-claim check and cross-turn phase automaton outside per-skill JSONL logs.
4. **Unstructured Abductive Repair:** When `lisp_eval`, `lean_check`, or `cargo test` fails, the revision step is an **abductive repair** (`derived:abductive_inference` — finding a minimal hypothesis change consistent with the symbolic constraint), yet failures currently surface as opaque retries rather than tracked abductive steps.
5. **No Shared Composition Surface for Ideas, Proofs, and Code:** `crates/composition_panel` already provides a read-only, human-editable dual-layer graph (`graph.yaml` + `decisions.md`) with `origin: ai | human` preservation, but it is currently scoped solely to GOLEM narrative fiction.

### Explicitly Pruned Non-Fits (Essentialist & Grill-Me Filter)

- **Differentiable neuro-symbolic training** (DeepProbLog, LTN, Semantic Loss, MultiplexNet): wrong substrate for API-hosted runtime LLMs; in-weights verification violates `co-research-environment.md`.
- **Single unified meta-logic** wrapping `onto_anchor`, `lisp_eval`, and `lean_check`: violates the "broad church" insight and Ousterhout module depth (creates a shallow pass-through wrapper).
- **Autonomous Curator turn-hijacking orchestrator**: violates SakanaCode host-side policy authority and the collaboration test (*deepen the human's seat at the bench, never automate the human out of it*).
- **Forcing GOLEM narrative classes (`gc:G1_Character`) onto code/ideas**: violates P8.1 (*never force a term into an ontology that has no place for it*).

---

## 3. Architectural Decision: `GraphFile` Sibling `work` Layer vs. Polymorphic `domain`

**Decision:** Add `#[serde(default)] pub work: WorkGraph` as a **sibling field** on `GraphFile` (`version: 1`) in `crates/composition_panel/src/graph.rs`, paired with `GraphLayer::Work` in `crates/composition_panel/src/graph_widget/model.rs`, sharing the single `process: ProcessGraph` axis.

**Rationale grounded in zed-kask principles and local constraints:**
1. **P5.4 (Dual-Axis Ontological Framework):** One process axis (`ProcessGraph` / `decisions.md`, PKO-aligned) paired with domain-appropriate state supplements (`story` for GOLEM v1.1 narrative; `work` for neuro-symbolic code/ideas/proofs).
2. **P8.1 / P8.3 (Ontological Honesty):** Keeps `StoryGraph` strictly GOLEM-aligned (`character`, `chapter_index`, `planted | advanced | paid_off`) while giving `WorkGraph` honest neuro-symbolic types (`Claim`, `Spec`, `CodeSeam`, `Proof`, `Anchor`, `Obstacle`; edges `supports | falsifies | implements | anchored_by | depends_on`; `EpistemicObservation` generalizing `CC-1`; `GateReceipt` for `onto_anchor`/`lisp_eval`/`lean_check`/`cargo`; `WorkDebt` with `open | resolved | waived`).
3. **P7 (Evolutionary Architecture) & P5.5 (No Compatibility Bloat):** `#[serde(default)]` preserves 100% compatibility with existing `version: 1` `composition/graph.yaml` files without bumping the schema version or introducing tagged-enum YAML boilerplate.
4. **Ousterhout Deep Module:** `composition_panel::graph_widget` (folded from `hkask-composition-graph-widget` in `a4ed1f8172`) is already decoupled from YAML parsing (`GraphNode`, `GraphEdge`, `GraphLayer`). Adding `GraphLayer::Work` keeps the widget minimal while letting one panel serve fiction, research, and software architecture.

---

## 4. Curator Master-Loop Recomposition Plan (Option A → Option B Strangler-Fig)

The Curator master loop **regulates**, **operates**, and **communicates** neuro-symbolic coordination without replacing `turn_loop.rs` or removing the Human Principal Investigator:

1. **Sense:** Read `RegulationLedger` (including neuro-symbolic receipts), `WorkGraph`, and `zk-ref-open`.
2. **Route:** Classify steps into `SD | SP | Sem-D | Sem-P` (`region-routing`, P8.4) and bind deterministic oracles (`onto_anchor`, `lisp_eval`, `lean_check`, `cargo`).
3. **Compose:** Execute bounded generation/revision using closed assist forms (`nudge | options | draft | revise | review | graph`) with strict stage separation (never mix drafting, state extraction, and critique in one pass).
4. **Verify & Abduce:** Run deterministic oracles; on pass, record `GateReceipt` and update `WorkGraph` (preserving `origin != "ai"` human nodes verbatim); on failure, perform bounded abductive repair citing the oracle failure.
5. **Regulate & Communicate:** Feed `NeurosymbolicReceipt` spans into `RegulationLedger` (closing S1→S4 variety & shortcut sensing) and project `WorkGraph` + `decisions.md` through the read-only `CompositionPanel` so the Human PI holds visibility, judgment, and veto at every boundary.

### Staged Implementation Slices
- **Slice 1 (Telemetry Seam):** Add `NeurosymbolicReceipt` recording to `kask/crates/hkask-regulation` and emit receipts from `onto_anchor`, `lisp_eval`, and `lean_check` tool boundaries.
- **Slice 2 (Generalized `WorkGraph`):** Add `WorkGraph` + validation (including generalized `CC-1` observation-before-claim check) and `GraphLayer::Work` to `crates/composition_panel` (`graph.rs` and `graph_widget/`).
- **Slice 3 (Opt-in Curator Conductor Protocol):** Document and wire the composable Curator session loop over `region-routing`, `composition-partner`, and `WorkGraph` with explicit PI checkpoints.

---

## 5. Opt-In Curator Conductor Protocol (Slice 3)

For multi-step architecture, proof, or research sessions, the Curator composes existing skills without introducing a new shadow orchestrator:

1. **Sense (`D`):** Call `curator_status` (inspect `neurosymbolic_summary` for `translation_gaps` / `shortcut_risks` and `loop_reading`) and read `composition/graph.yaml` (`work:` layer) + `composition/decisions.md`.
2. **Route (`P` + `D`):** Invoke `region-routing` (`RR-1` structural gate; optionally `decomp_controller` with `RR-3`/`RR-4`) to assign every step a region (`SD | SP | Sem-D | Sem-P`), named oracle, and human checkpoint.
3. **Compose (`P`):** Execute one bounded step in a closed `composition-partner` assist form (`nudge | options | draft | revise | review | graph`), keeping drafting strictly separated from extraction and critique (`co-composition`).
4. **Verify & Abduce (`D` → `P`):** Run the bound deterministic oracle (`onto_anchor`, `lisp_eval`, `lean_check`, `cargo`); each call automatically emits a `NeurosymbolicReceipt` to `RegulationLedger`. On failure, run at most one bounded abductive repair citing the oracle diagnostic before surfacing to the PI.
5. **Communicate & Checkpoint (`D` + `P`):** Stage `WorkGraph` updates via `composition-graph-build --work <work.json> --existing composition/graph.yaml --dry-run` (preserving all human-owned nodes and enforcing generalized `CC-1` observation-before-claim order), show the diff in `CompositionPanel`, and wait for explicit Human PI acceptance before writing.
