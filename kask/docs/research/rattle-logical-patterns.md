---
title: "Rattle logical patterns — verification evidence and zed-kask reinterpretation"
audience: [architects, developers, agents, researchers]
last_updated: 2026-12-29
version: "1.1.1"
status: "Active"
domain: "Verification / research"
mds_categories: [domain, trust, lifecycle]
---

# Rattle logical patterns — verification evidence and zed-kask reinterpretation

**Status:** initial static source reconstruction and zed-kask pattern mapping completed; follow-up review, Ardia diagnosis, and the two-mode probe are recorded in §8. Research run `2436a35733e7f2aa` is marked `completed`. This is a research record, not design authority, human acceptance, or implementation approval. **Initial research executed no Rattle or zed-kask build, proof, test, Miri run, or recheck. Follow-up executed one targeted zed-kask `cargo check` (§8.3), which passed; no Rattle build/test/proof/Miri/recheck, zed-kask test suite, Lean proof, or experiment was executed by this author. Peer-reported executions remain peer-reported (§8.1). Rattle was not adopted, copied, or implemented.**

**Persistence provenance:** the analysis was recovered from Curator thread `f74427d9-0c3d-4a5a-bb75-86ccee07e8d3` after compaction. Representative load-bearing Rattle passages and local analogues were re-read during report persistence on 2026-12-19; the four required ontology resolutions were freshly repeated. Recovery from memory is not itself evidence for a Rattle claim—the pinned citations below are the evidence.

## Bottom line

Rattle is best understood as an integration of:

- explicit proof obligations and staged checking;
- separate specification, proof, and evidence artifacts;
- content- and dependency-identity mechanisms;
- negative controls and non-vacuity checks;
- explicit trusted-base and guarantee boundaries.

It is **not** evidence for the unlimited claim “the source code is proved correct on real hardware.” Its own sources repeatedly narrow that claim.

zed-kask already has substantial analogues: frozen criteria, exact evidence digests, deterministic unknown states, worker/independent/human separation, Lean negative controls, and experiment seals. The useful reinterpretation is therefore **not Rattle adoption or a new proof assistant**. It is a scoped design hypothesis: make each verification claim’s **obligation, evidence identity, relevant dependency context, trusted base, exclusions, unknowns, and deciding authority** explicit. That remains a **proposed interpretation**, not a measured improvement or completed capability.

---

## 1. Source and terminology header

### Repository identity and pin

| Item | Evidence |
|---|---|
| Repository | Public `anthropics/rattle`, owned by the GitHub organization `anthropics`; default branch `main`; Apache-2.0 metadata ([repository API](https://api.github.com/repos/anthropics/rattle), **mutable discovery metadata**, retrieved 2026-12-19). Used for identity only, not content behavior. |
| Commit | `3237c1496bb7566637d2bacf51c67d8c984d4e56`, “Initial release” ([commit-scoped commit](https://github.com/anthropics/rattle/commit/3237c1496bb7566637d2bacf51c67d8c984d4e56); [mutable `main`-ref discovery](https://api.github.com/repos/anthropics/rattle/git/refs/heads/main)). The ref resolved the pin at retrieval; neither link is presented as pinned content evidence. |
| Commit metadata | Author/committer `Sujay Jayakar` / `antsujay`; root commit; GitHub reports `verified: false`, `reason: unsigned`. This is metadata, not an independent signature-validity assessment. |
| Retrieval | Initial research clock: `2026-12-19T03:44:37Z`. Persistence Git recheck: `2026-12-19T04:14:52Z`; read-only citation spot-checks followed on the same UTC date. |
| Project self-description | The pinned root README says “Research preview. Not maintained and not accepting contributions” and warns that Rattle is not security audited [S1]. |
| Copyright notice | `Copyright 2026 Anthropic PBC` [S2]. |
| Attribution caveat | **Ivan Labra / Leggy Fish attribution to Rattle is unverified.** An exact-name web search returned no results; a delegated pinned-archive search reported no matches. Those are scoped negative searches, not proof of absence, and no attribution is inferred. |

Every load-bearing Rattle **content** citation below uses the recorded SHA. The repository/API and `main`-ref links in the identity table are explicitly **mutable discovery metadata**, not pinned content evidence.

### Directly inspected source set

The principal citations were read with line-numbered raw source:

- `README.md`, `NOTICE`, `rattle/README.md`;
- `rattle/docs/GUIDE.md`, `rattle/docs/THREAT_MODEL.md`;
- `rattle/compiler/proving/prover/src/lib.rt`;
- `rattle/bootstrap/recheck/README.md`;
- `antt/docs/core-checker.md`;
- `antt/crates/antt-elab/src/artifact.rs`;
- `antt/crates/antt-elab/src/carried.rs`;
- `antt/crates/antt-core/src/lib.rs`;
- `antt/crates/antt-core/tests/core/mixed.rs`;
- `antt/crates/antt-appendvec/miri-checked`;
- `antt/devloop.sh`.

Delegated inspection covered a broader compiler/prover/backend/cache surface. Those reports were used as leads; the load-bearing claims below were directly checked rather than accepted from the reports.

**Unavailable or limited evidence:** the full recursive tree response was truncated, so this is not a complete inventory or call-site audit. No generated MIR, theorem, verdict, `.oantt`, or cache output was produced or inspected. No comparative literature corpus established novelty or genericity. Every load-bearing cited file was available at the pinned SHA.

### Evidence labels

- **D** — documented in documentation or source comments.
- **I** — implemented in source/configuration/tests inspected, **but not executed**.
- **Inf** — agent inference or synthesis.
- **P** — proposed reinterpretation or validation, not performed.
- **U** — unverified or unavailable.

### Ontology-anchor receipts and limits

Resolved-term `onto_anchor` receipts were obtained during report persistence on
2026-12-19. Unmatched-term rows below were aligned to the v4 source contract on
2026-12-21; they are not new live calls.

| Term | Fresh result | Use and limit in this report |
|---|---|---|
| `verification` | **Domain supplement**, `dpv:Verification`, DPV 2.3 at `cbcd21567808812677eeb3bb0f05b2ff2c2211a5`; definition: “Purposes association with verification e.g. information, identity, integrity.” Alternative: `cso:verification`, CSO 3.5. | Not treated as a software-specific definition. The relation query toward `conditions_of_satisfaction` returned `no_supported_path` within two hops; that is **not** proof the relation is false. |
| `conditions of satisfaction` | **Derived zed-kask concept**, `conditions_of_satisfaction`: deterministic gates + explicit disqualifiers + visible expert rubric declared before execution. Authority returned: operator ruling 2026-11-25, Winograd & Flores (1986), and Labra & Pfeifer (2026). | Used only as a working question: is an explicit, checkable definition of done stated before execution? **Not attributed to Rattle.** The reverse query returned `path_found` with `conditions_of_satisfaction —has_constituent→ dpv:Verification`, three visited nodes, maximum two hops. |
| `code graph` | **Current v4 source contract:** `resolution: null`; no `TermResolution`, ontology concept, or graph identity. A relation query returns `no_supported_path` with an explanatory note and no edges. | “Typed source map” is a working descriptive label, not a formal ontology claim; the null resolution remains a reported limitation. |
| `proof of work` | **Current v4 source contract:** `resolution: null`; no `TermResolution`, ontology concept, or graph identity. A relation query returns `no_supported_path` with an explanatory note and no edges. | Not used as a formal category. Kept distinct from verification, proof terms, evidence records, and conditions of satisfaction; no substitute concept is assigned. |

The graph edges below are **software-source relationships with file:line citations**, not inferred ontology relationships.

### zed-kask revision and moving tree state

**Recovered research snapshot (`2026-12-19T04:03:03Z`):** HEAD `2d50a217fe2cd880b85c93b0fb061424d9267b3b`; committed tree `5d56413359649c1df53e5172c3237f001f8ee554`; branch `ardia-gpui-migration`; 12 modified files, 444 insertions and 52 deletions; staged diff empty.

**Report-persistence recheck (`2026-12-19T04:14:52Z`):** the same HEAD and committed tree; **13 modified files, 588 insertions and 58 deletions**; staged diff empty. The working tree moved during and after research. This is therefore a **moving working-tree comparison**, not a clean-tree claim. The persistence recheck preceded creation of this report; later drift is not analyzed here.

---

## 2. Expectation versus observation

Initially, Rattle’s internal structure was treated as **unknown**. The scoping probe established a layered obligation/check/evidence architecture rather than a single proof loop.

For the zed-kask mapping, the expectation was that useful patterns would make obligations, evidence, and uncertainty explicit **without displacing human acceptance**. That expectation **partially held**:

- Rattle makes obligations and trust boundaries explicit.
- zed-kask already has many corresponding mechanisms.
- Neither system makes every claim uniformly explicit or independently established. Ordinary zed-kask task completion still accepts nonblank owner-supplied evidence, and Rattle has mode-dependent evidence checking and explicit guarantee exclusions.

A separate source-only examiner subsequently rated:

- **C1 architecture:** solid after clarifying that contracts are colocated with code in `src/`;
- **C2 trust/checker scope:** solid;
- **C3 evidence binding:** solid only when narrowed to artifact integrity, recorded-verdict trust, and mode-specific dependency/read binding;
- **C4 self-reported evidence:** solid;
- **M1 zed-kask analogues:** solid for existence, not equivalence;
- **M2 claim-envelope reinterpretation:** partial—a scoped design hypothesis only;
- **genericity/novelty:** unresolved; no comparative corpus was studied.

These are review judgments, not machine validation or efficacy evidence. No detour was taken into performance benchmarks or novelty claims because they would not change the active mapping goal.

---

## 3. Semantic map and code graph

The earlier broad map mixed documented, inferred, and unsupported relations. This revision keeps only directly supported relations from the pinned external passages; detailed claims and limitations remain in §4. Alignment covers **this diagram only**—not execution, runtime behavior, or the whole report. The unsupported author, frontend-selection, carried-check-to-stage, verdict-MIR, combined axiom/cache, and mixed-control-to-production-kernel relations are omitted rather than replaced by inference. `D` below means documented and unexecuted.

```mermaid
flowchart TD
    SRC["Source and contracts in src"]
    GOALS["Compiler-generated goals and needs"]
    BORROW["Routine borrow-checker discharge"]
    PROOFS["Authored and tactic-assisted proofs"]
    ANTT["AnTT checking"]
    STAGES["Contracts / theorem / typing / verdict"]
    CACHE_CHECK["Cache-using AnTT checks"]
    CACHE_ART["Cache artifacts"]
    RECHECK["Recheck with AnTT and trusted base"]
    BACKEND["Backend refinement theorem"]
    EXEC_MIR["Executable / MIR correspondence"]
    HUMAN["Human reviewer"]
    SRC -->|E1 generates| GOALS
    GOALS -->|E2 routine discharge by| BORROW
    GOALS -->|E3 remaining answers from| PROOFS
    BORROW -->|E4 output checked by| ANTT
    PROOFS -->|E5 proofs checked by| ANTT
    ANTT -->|E6 crate-by-crate stages| STAGES
    ANTT -->|E7 cache option| CACHE_CHECK
    CACHE_ART -->|E8 admitted on trust by| CACHE_CHECK
    CACHE_ART -->|E9 caches supplied to| RECHECK
    RECHECK -->|E10 exclusions for review| HUMAN
    BACKEND -->|E11 scoped correspondence| EXEC_MIR
    BACKEND -->|E12 limits for review| HUMAN
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-RATTLE-LOGICAL-001
verified_date: 2026-12-28
verified_against: kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs; kask/crates/hkask-kata-kanban/src/kanban/types/goal.rs; kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md; kask/crates/hkask-experimentation/src/store.rs; kask/scripts/check-lean-spec-pins.sh; kask/lean/kanban_transitions.lean; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L9-L17; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L145-L165; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#L7-L10; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L4-L15; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L3-L29; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L342-L372; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L4900-L4923; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L3-L15; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L25; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L42-L56; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/backend/refinement/README.md#L3-L38
reference_sources: S3, S5, S6, S7, S11, S12, S20, S21
status: VERIFIED
-->

**Validation scope:** source alignment is `VERIFIED` for this revised map only. DD-2 passed on the exact fenced source. `mmdc` was unavailable on 2026-12-21, so Mermaid parsing/rendering is **parse unverified**.

### Code-graph nodes

| ID | Node label | Kind / static role | Pinned external evidence |
|---|---|---|---|
| SRC | Source and contracts in src | **D:** code and contracts are colocated in `src/`. | [GUIDE L9-L17](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L9-L17) |
| GOALS | Compiler-generated goals and needs | **D:** the compiler generates a `needs` record type with one field per goal. | [Rattle README L7](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#L7); [GUIDE L145-L165](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L145-L165) |
| BORROW | Routine borrow-checker discharge | **D:** routine obligations are discharged from the borrow checker. | [Rattle README L7](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#L7) |
| PROOFS | Authored and tactic-assisted proofs | **D:** remaining goals go to a tactic or handwritten proof; a proof is a value of the generated needs type. | [Rattle README L7](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#L7); [GUIDE L160-L165](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L160-L165) |
| ANTT | AnTT checking | **D:** AnTT checks a program crate by crate; borrow-checker and proof-generator output is checked. | [prover L4-L15](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L4-L15); [threat model L29](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L29) |
| STAGES | Contracts / theorem / typing / verdict | **D:** the prover documents Contracts → Theorem → Typing → Verdict stages. | [prover L4-L15](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L4-L15) |
| CACHE_CHECK | Cache-using AnTT checks | **D:** a check either uses the cache or does not; a cache-using check believes a valid artifact whole. | [artifact L342-L372](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L342-L372); [artifact L4900-L4905](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L4900-L4905) |
| CACHE_ART | Cache artifacts | **D:** valid artifacts are admitted on recorded verdicts with no kernel check this run; checksum detects damage, not authorship. | [artifact L356-L372](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L356-L372); [artifact L4900-L4923](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L4900-L4923) |
| RECHECK | Recheck with AnTT and trusted base | **D:** recheck uses only AnTT before the small backend; its declared trusted base and default kernel scope remain explicit. | [recheck L3-L15](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L3-L15); [recheck L42-L48](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L42-L48) |
| BACKEND | Backend refinement theorem | **D:** `IsCompiledFrom` carries contracts to a process on the declared x86-64/Linux model, within stated exclusions. | [refinement L3-L9](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/backend/refinement/README.md#L3-L9) |
| EXEC_MIR | Executable / MIR correspondence | **D:** every fair executable run corresponds to a fair MIR run unless killed; MIR must not fault and foreign code is excluded. | [refinement L3-L9](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/backend/refinement/README.md#L3-L9) |
| HUMAN | Human reviewer | **D:** the reader reviews contracts/specifications, recheck exclusions, and theorem limits/assumptions; no human action is observed here. | [threat model L3-L17](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L3-L17); [recheck L50-L56](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L50-L56); [refinement L11-L38](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/backend/refinement/README.md#L11-L38) |

### Typed and sourced edges

| Edge | Source → target | Directly supported relation | Pinned external evidence |
|---|---|---|---|
| E1 | SRC → GOALS | The compiler **generates proof obligations/goals** from functions and contracts. | [Rattle README L7](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#L7); [GUIDE L147-L160](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L147-L160) |
| E2 | GOALS → BORROW | Routine obligations **are discharged from the borrow checker**. | [Rattle README L7](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#L7) |
| E3 | GOALS → PROOFS | Remaining goals **are answered by tactic or handwritten proofs**; a proof is a value of the needs type. | [Rattle README L7](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#L7); [GUIDE L160-L165](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L160-L165) |
| E4 | BORROW → ANTT | Borrow-checker and proof-generator **output is checked by AnTT**. | [threat model L29](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L29) |
| E5 | PROOFS → ANTT | The Theorem step **reads proofs and checks that each function meets its contract**. | [prover L4-L11](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L4-L11) |
| E6 | ANTT → STAGES | `antt check` **runs the crate-by-crate Contracts/Theorem/Typing/Verdict steps**. | [prover L4-L15](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L4-L15) |
| E7 | ANTT → CACHE_CHECK | A check **either uses the cache or does not**; cache use is an explicit option. | [artifact L342-L343](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L342-L343); [artifact L4900-L4905](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L4900-L4905) |
| E8 | CACHE_ART → CACHE_CHECK | Valid artifact items **are admitted on the writing run's recorded verdicts, with no kernel check this run**. | [artifact L356-L357](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L356-L357); [artifact L4900-L4902](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L4900-L4902) |
| E9 | CACHE_ART → RECHECK | The documented recheck procedure **accepts compiler caches through `caches.sh`**; this is scoped to that procedure, not a universal artifact-flow or current-source claim. | [recheck L3](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L3); [recheck L25](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L25) |
| E10 | RECHECK → HUMAN | Claim exclusions **remain explicit for the reader to check**. | [recheck L50-L56](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L50-L56) |
| E11 | BACKEND → EXEC_MIR | `IsCompiledFrom` **establishes scoped fair-run executable/MIR correspondence**. | [refinement L3-L9](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/backend/refinement/README.md#L3-L9) |
| E12 | BACKEND → HUMAN | Theorem **limits, assumptions, and trusted statement remain review inputs**. | [refinement L11-L38](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/backend/refinement/README.md#L11-L38); [threat model L3-L17](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L3-L17) |

---

## 4. Claims-and-evidence matrix

| Claim and exact citation | Label | Supporting observation | Limitations | Rival explanation / falsifier |
|---|---|---|---|---|
| Contracts are colocated with code in `src/`; `specs/`, `proofs/`, and `lemmas/` are separate. The compiler turns functions into proof obligations [S3, S5]. | **D** | GUIDE folder table and Rattle README obligation pipeline | Does not establish that every obligation is discharged or that builds pass | “Four fully separate folders” is falsified by `src/` containing code **and contracts** |
| Normal builds verify proofs except listed unproved modules; unproved builds have no guarantees [S3]. | **D** | Explicit build and escape-path documentation | Unproved modules, axioms, FFI, and known holes are different categories | “Every build has the same guarantee” is falsified by the unproved-build clause |
| Prover stages are Contracts → Theorem → Typing → Verdict; only contracts pass between crate proof steps [S6]. | **D/I** | Stage table exists in the implementation tree | Inspected comments/path, not an executed trace | “Proof bodies are freely shared between crates” is contradicted by the stage table |
| Frontend/MIR, definitions, machine model, driver, executable, and build are trusted; borrow-checker/proof-generator output is checked by AnTT [S7]. | **D** | Explicit trusted-base list | “Not trusted” does not mean generator bugs cannot change what is proved | “Source-to-hardware proof is universal” is falsified by frontend and machine-model boundaries [S7, S8] |
| `antt-core` is a second check, not an independent one; status 0 has explicit non-goals [S9, S10, S16, S17]. | **D/I** | Documentation and final reporting code inspected | Shared components can share faults; no project acceptance/current-source/meaning/model guarantee | “Two kernels create independent soundness” is falsified by the shared-fault warning |
| Cache-using checks believe valid artifacts whole; body items enter on recorded verdicts without a kernel check that run. Digest detects damage, not authorship [S11, S12]. | **I/D** | `cache_grant` and `load_items_trusted` inspected | Cache directory and binary writer/reader remain trusted | “A valid checksum proves producer authenticity” is expressly falsified by the source |
| Carried `Rests` values are recomputed and mismatches refused; dependency/read binding is mode-specific [S13, S14]. | **I/D** | `holds` and `holds_as_carried` inspected | No-part/no-carry mode asks for no hash; disjoint mixed states can prove something true of no single source state | “Dependency hashes guarantee one current source snapshot” is falsified by the documented boundary |
| Mixed-state and non-vacuity controls exist [S15, S16, S17]. | **I** | Test constructs old/new states and expects selected mixtures to refuse a false statement; final reporting rejects zero items and other invalid states | **Tests were not run**; finite controls are not universal proofs | “Individually sound artifacts always compose” is the rival the test is designed to challenge |
| `miri-checked` is self-reported evidence; the gate checks staleness, not truth [S18, S19]. | **D** | Record and gate say this explicitly | Current key and actual Miri result were not independently confirmed | “The record proves current code passed Miri” is falsified by the record’s own limitation |
| Success can be narrow or vacuous: an always-failing compiler can meet a recheck claim, and immediate output overflow counts as compiled [S20]. | **D** | Recheck claim exclusions | A green result does not establish useful progress or universal correctness | “Green means the intended behavior occurred” is falsified by these documented cases |
| Typed evidence boundaries are useful for zed-kask. | **Inf/P** | Rattle mechanisms above and zed-kask analogues below | Usefulness and efficacy untested | Existing zed-kask machinery may already make further adaptation unnecessary |

### Conditions of satisfaction: working answer

**Partially present, not a complete upfront definition of done.** Authors declare contracts, specs, proofs, axioms, and build attributes before execution, and normal builds have an explicit acceptance rule [S3]. But the complete obligation set is generated during compilation, with routine discharge, tactics, and handwritten fallbacks [S5, S6]. Rattle therefore has a checkable **build-acceptance condition**, not a single pre-execution specification covering every generated goal or all functional behavior. This is an **inferred working answer**, not attribution of the derived conditions-of-satisfaction framework to Rattle.

---

## 5. Seven patterns and their zed-kask reinterpretation

These are **research options, not implementation directives or reuse/adapt/reject adoption verdicts**. Technologies are selected by fit; none requires copying Rattle. All sketches are unimplemented and unrun.

### 1. Layered claim artifacts — strong analogue, ordinary-task gap

- **Problem and Rattle mechanism:** implementation, mathematical vocabulary, proofs, and build decisions are distinct artifacts, while contracts remain with source code [S3–S6].
- **Current zed-kask analogue:** frozen goal text/criteria and `spec_digest` (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:327-360`), separate evidence manifests (`kask/crates/hkask-kata-kanban/src/kanban/types/goal.rs:118-127`), skills, code, and human closure records (`kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md:1-5,81-92`).
- **Gap:** ordinary task verification treats criteria as informational and passes on nonblank owner evidence (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1404-1408`). The doc comment at `kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1374` says “against its acceptance criteria,” creating a documentation/implementation conflict. `Verification` stores `passed`, `reasoning`, `verifier`, and `verified_at`; this path records criteria/evidence length rather than raw evidence (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1428-1449`; `kask/crates/hkask-kata-kanban/src/kanban/types/verification.rs:28-55`).
- **P — reinterpretation options:** a Rust claim/evidence type that keeps requirement, implementation, proof, and acceptance records distinct; a Jinja2 report template that renders those layers separately; a skill rule preventing documentation from substituting for criterion evidence. Lean is needed only if a finite obligation itself is to be machine-proved.
- **Falsifier / validation oracle:** a claim missing its specification, proof, or acceptance layer must remain incomplete rather than pass.
- **Dependencies / risks:** stable identities and digests; risk is bureaucratic layering without deeper checking. Apply the deletion test before adding any module.

### 2. Explicit pre-execution obligations and visible escape paths — strong analogue, coverage question

- **Problem and Rattle mechanism:** `requires`/`ensures`, totality, unproved modules, axioms, and FFI have distinct semantics [S3–S5, S8].
- **Current zed-kask analogue:** goal criteria and digest, experiment declaration/seal (`kask/crates/hkask-experimentation/src/store.rs:1254-1272`), approved dispatch digest (`kask/mcp-servers/hkask-mcp-experimentation/src/server.rs:964-1015`), and declared assumptions.
- **Gap/question:** `spec_digest` covers `goal_text`, `criteria`, `source`, and `supersedes`, but not `task_id` or `forecast` (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:355-360`). `GoalAssessmentInput` deliberately excludes progress verdict, closure choice, forecast, and score (`kask/crates/hkask-kata-kanban/src/kanban/types/goal.rs:166-176`); task ownership and forecast validation occur separately (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:335-353`), and native closure checks the expected digest (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:552-556`). **A defect is not established.**
- **P — reinterpretation options:** Rust enums for verdict scope and assumption class; Lisp deterministic required-field gates; Jinja2 declaration templates; the existing experimentation MCP for sealed evaluations. Lean only for finite invariants.
- **Falsifier / validation oracle:** an undeclared assumption or changed obligation must produce `unknown`/`blocked` or a digest mismatch, never an unqualified pass.
- **Dependencies / risks:** declaration-complete versus separately digested metadata needs an operator ruling; excessive freezing can obscure intentional blinding boundaries.

### 3. Independence as a dimension, not a binary label — strong analogue, qualification required

- **Problem and Rattle mechanism:** `antt-core` removes the elaborator/cache/loader but is explicitly “a second check, though not an independent one”; shared faults remain [S9, S10].
- **Current zed-kask analogue:** worker judging validates coverage but stores nothing (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:500-536`; `kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md:89-92`); blinded assessment and native human closure are separate (`kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md:125-154`).
- **P — reinterpretation options:** distinguish **process independence**, **implementation independence**, **evidence independence**, and **authority independence** in Rust types and skill review protocols. No new proof assistant is implied.
- **Falsifier / validation oracle:** a shared-fault scenario must not be labeled independent; a worker `done` verdict must not close a goal without the required native human decision.
- **Dependencies / risks:** an “independent assessor” can still be model inference over supplied bytes, not proof of execution or producer authenticity.

### 4. Evidence identity plus relevant dependency context — partial analogue

- **Problem and Rattle mechanism:** artifacts have integrity checks and recorded-verdict admission; carried items add mode-specific `Rests`/read recomputation [S11–S14].
- **Current zed-kask analogue:** bounded nofollow UTF-8 artifact reads verify expected SHA-256 and withhold mismatched content (`kask/crates/kask_bridge/src/goals/artifacts.rs:1-3,47-75`); experiment seals hash ordered declaration fields (`kask/crates/hkask-experimentation/src/store.rs:1254-1272`); research runs distinguish server-recorded from agent-declared sources (`kask/mcp-servers/hkask-mcp-research/src/research/runs.rs:393-495`).
- **Gap:** exact file bytes do not establish producer authenticity or execution. A unified dependency/read graph was **not found in the inspected surfaces**, but absence was not proved.
- **P — reinterpretation options:** Rust content-addressed evidence records with explicit dependency edges; Lisp graph validation; Jinja2 evidence manifests; Lean only for finite graph-preservation obligations, as in `.agents/skills/verification-compression/SKILL.md:322-365`.
- **Falsifier / validation oracle:** changing a byte or relevant dependency must make evidence stale or refused. Changes outside the declared closure must remain a documented limitation, not be reinterpreted as a universal snapshot guarantee.
- **Dependencies / risks:** dependency edges must be authoritative and typed; ontology paths connect concepts, not instances (`kask/crates/hkask-bridge-ontology/src/ontology_graph.rs:1-7,130-223`).

### 5. Negative controls and non-vacuity guards — strong existing analogue

- **Problem and Rattle mechanism:** mixed-state tests, forged-input cases, and final nonzero/missing/axiom checks challenge the oracle rather than merely confirming it [S15–S17].
- **Current zed-kask analogue:** Lean positive pins and declaration-specific negative controls, with empty positive or negative corpora refused (`kask/scripts/check-lean-spec-pins.sh:1-18,66-177`); `verification-compression` requires known harmful cases and an allowed-change control (`.agents/skills/verification-compression/SKILL.md:525-530`).
- **P — reinterpretation options:** Rust/batch fixtures, bash gates, Lean negative pins, and skill review charters. Use the experimentation MCP only for actual efficacy comparisons, not ordinary regression fixtures (`.rules:37-45`).
- **Falsifier / validation oracle:** a known-bad input must fail for its declared diagnostic; an empty corpus or a path that never executed must not report green; the allowed-change control must continue passing.
- **Dependencies / risks:** a baseline or ablation is not automatically a negative control for the oracle.

### 6. Self-reported evidence versus observed execution — strong existing analogue

- **Problem and Rattle mechanism:** `miri-checked` is explicitly a runner’s claim; `devloop.sh` checks staleness, not truth [S18, S19].
- **Current zed-kask analogue:** `.rules:28-33` forbids claiming a check ran unless the session ran it and saw the result; goal artifact receipts establish bytes, not the producer’s command/test/oracle (`kask/crates/kask_bridge/src/goals/artifacts.rs:1-3`); research-run `verified` requires a server-recorded source and basis (`kask/mcp-servers/hkask-mcp-research/src/research/runs.rs:468-487`).
- **P — reinterpretation options:** Rust provenance variants such as `RunnerClaim`, `ToolObserved`, `ModelInference`, and `HumanJudgment`; Jinja2 receipts carrying runner, tool/version, timestamp, digest, and limitations; research-ledger server/agent separation.
- **Falsifier / validation oracle:** a forged current-key record without an actual run must remain `RunnerClaim`, never become `ToolObserved`; staleness must trigger re-execution or an explicit unknown.
- **Dependencies / risks:** freshness is not measurement, and a server observation is not producer authenticity.

### 7. Scoped success, trusted base, and explicit unknowns — strong analogue, vocabulary not unified

- **Problem and Rattle mechanism:** the threat model and recheck documentation enumerate trusted components, exclusions, resource aborts, and cases where success is vacuous [S7, S8, S20].
- **Current zed-kask analogue:** `Supported`/`Contradicted`/`Unknown` criterion findings (`kask/crates/hkask-kata-kanban/src/kanban/types/goal.rs:218-243`); no fetched artifacts produces deterministic `Unknown` without a model call (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:705-711`); `.rules:22-27` requires checkable or unverified claims and visible degradation.
- **P — reinterpretation options:** a Jinja2 claim envelope stating trusted base, exclusions, non-goals, and unknowns; Rust result types that preserve local unknown/blocked states rather than flattening them into pass/fail; skill review requiring limitations beside every verdict. Lean proves only a declared finite model, not runtime behavior (`.agents/skills/verification-compression/SKILL.md:525-530`).
- **Falsifier / validation oracle:** an always-failing compiler, empty evidence, or immediate resource abort must not be reported as useful progress; no fetched evidence must remain `Unknown`.
- **Dependencies / risks:** unknown vocabularies differ across subsystems and should not be silently unified.

### Anti-patterns to avoid

1. Treating a green build or checker as universal correctness.
2. Treating a second checker or assessor as independent in every dimension.
3. Treating a digest as producer authenticity or a current-source snapshot.
4. Treating a self-reported record as observed execution.
5. Treating a baseline or ablation as a negative control without a known-fail oracle.
6. Importing Rattle’s trusted computing base or proof machinery into zed-kask without a deletion-test justification.
7. Claiming novelty, literature-wide genericity, or unusually deep integration without a comparator corpus.

---

## 6. Prioritized open questions and unexecuted checks

### Operator judgments required

1. **Declaration coverage:** should `task_id` and `forecast` remain outside `spec_digest` as intentional blinding/metadata boundaries, or require separate digests? The probe supports intentional separation but does not settle the design question.
2. **Ordinary task completion:** is nonblank owner-supplied evidence an intentional owner attestation, or a gap relative to the project’s end-to-end verification rule? This needs requirements/threat analysis, not an agent-led code change.
3. **Producer authenticity:** what oracle, if any, should establish that a command, test, or proof actually ran—independent rerun, signed runtime receipt, or something else?
4. **Ontology rulings and further research:** which software-appropriate published anchors should resolve the ambiguous `verification` result and the currently unmatched `code graph` / `proof of work` terms? Should a separate major study seek one published verification/epistemic ontology or a federated reference set, and what evidence of definition quality, maintenance, active use, tooling, licensing, and fit should qualify it? **No ontology is selected by this report.**
5. **Attribution:** if Ivan Labra/Leggy Fish attribution matters, what primary source should establish it?
6. **Any future implementation or efficacy claim:** requires separate authorization and, where comparative efficacy is claimed, the experimentation-MCP lifecycle.

### Unexecuted or unavailable checks

- No Rattle build, proof check, test, Miri run, Bazel action, or recheck was executed.
- No zed-kask test suite, Lean proof, or experiment was executed by this author. Follow-up ran one targeted `cargo check` (§8.3); peer-reported test and Lean results were not reproduced (§8.1).
- No generated MIR, theorem, verdict, `.oantt`, or cache output was produced or inspected.
- The first two-mode evidence-recomputation matrix is completed in §8.4. A full Rattle call-site audit, dynamic cache attacks, and exhaustive mode coverage remain unexecuted; delegated tree discovery reported truncation.
- No comparative literature review established novelty or genericity.
- The evidence evaluator returned only neutral `0.5` scores with no corroboration or publication metadata; those scores were **not** used as support.
- No additional reference model was used as design authority.

### Completed probe and next smallest discriminating probe

The two-mode evidence-recomputation probe is completed in §8.4. Its expectation **held**: the inspected modes recompute different dependency fields and establish neither producer identity nor a universal current-source snapshot; the stated falsifier was not observed. Helper implementations outside the cited slices remain explicitly unknown.

**Next smallest probe:** trace one zed-kask goal assessment from frozen criterion through artifact capture to finding, recording whether criterion identity, `spec_digest`, oracle/tool identity, execution provenance, and unknowns are bound in one durable receipt. This distinguishes better composition of existing receipts from a genuine provenance gap. It is **proposed, read-only, and not initiated**.

---

## 7. Learning record

### Machine evidence

Initial machine evidence comprised pinned Rattle file:line sources, current zed-kask file:line sources, Git snapshots, fresh ontology-anchor receipts, and read-only citation spot-checks; no runtime behavior was observed in the initial research. Follow-up machine evidence—including one passing targeted `cargo check`, source-only peer review, and the completed static two-mode probe—is scoped in §8. Report work added Markdown only; this author created no production code, goals, experiments, or implementation tasks.

### Agent interpretation

The research changed my understanding in four ways:

1. Rattle’s contracts are **with source code**, not in a fourth separate folder.
2. Its evidence mechanisms are **mode-specific**, not universal complete-source/authorship guarantees.
3. A second checker or assessor is not automatically independent in implementation or authority.
4. The most defensible zed-kask mapping is a **scoped claim-envelope hypothesis**, not Rattle adoption or a claim of measured improvement.

Your earlier correction also changed the work’s governing scope: from transfer recommendations to **logical-pattern mapping and possible reinterpretation in zed-kask’s own context**. The persistence process added a further method lesson: a completed research ledger may not preserve a compacted response’s detailed citations, so durable reports should be written while the line-level evidence is still in context or recovered and spot-checked before saving.

### Human judgment

No human acceptance was sought or inferred. The operator still owns the ontology rulings, declaration-coverage decision, ordinary-task verification policy, producer-authenticity oracle, attribution question, and any future implementation or experiment.

---

## 8. Follow-up addendum — operator review, peer comparison, Ardia diagnosis, and two-mode probe

**Scope and snapshot:** this addendum records the requested sequence—(1) report/operator-question review, (2) Ardia diagnosis, (3) the two-mode Rattle probe—and a review of the peer report. This project report and the required `kask/docs/README.md` count metadata were edited; no production source or peer report was modified. The peer report remained byte-identical at review snapshot `9a15ccb726f962d4055368ae2ace4b762aeee3391d876ad29d359e2704fa0168`. At `2026-12-19T04:36:06Z`, HEAD was `2d50a217fe2cd880b85c93b0fb061424d9267b3b`, with 13 tracked modified files (588 insertions/58 deletions), no staged diff, and `kask/crates/hkask-kata-kanban/src/kanban/service_impl/tests.rs` at 144 insertions/6 deletions. Both Rattle reports were untracked. This is not a clean-tree claim.

An independent read-only reviewer (session `c115be7a-e762-410d-ac9c-ed5c37991edb`) examined a 12-claim material set. Its source rows were spot-checked here; its aggregate floor, confidence band, and counts are **not imported as verification**. No exhaustive narrative-leak scan or every-sentence audit was performed.

### 8.1 Pre-consolidation peer report: findings and perspective

At the 2026-12-19 review snapshot, the pre-consolidation peer report was a
separate, useful complement focused on WoN-style authority separation and
bounded Lean–Rust correspondence. Its path is retained in git history; the
report was folded into this document on 2026-12-29. The word "peer" below is
therefore historical, and the report is not independent evidence merely
because another agent wrote it.

| Finding | Assessment and exact evidence | Disposition in this report |
|---|---|---|
| **Convention and citation-gate failures (pre-consolidation):** the peer lacked mandatory frontmatter and had two bare external Rust citations that the local gate could not resolve. | At that snapshot, peer line 1 began with a Markdown heading, while `kask/docs/architecture/DOCUMENTATION_STANDARDS.md:51-68` required seven YAML fields. The full citation gate also reported unresolvable bare external paths at `kask/docs/research/rattle-logical-patterns.md:74,77`. The consolidated file now carries frontmatter at lines 1-9; this is a historical finding, not a current claim. | **Rejected for convention compliance at the snapshot.** The consolidated document carries the required fields and re-anchored citations. |
| **`task_verify` is an owner-evidence receipt, not criterion adjudication.** | Owner/Review and nonblank evidence are implemented at `kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1393-1408`. The comment at `kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1374` conflicts with the informational-criteria implementation at `kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1404-1408`. `Verification` contains four fields, and this path records reasoning/evidence length rather than raw evidence (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1428-1449`; `kask/crates/hkask-kata-kanban/src/kanban/types/verification.rs:28-55`). | Static text confirmed; no runtime result claimed. Added to §5.1 and §8.2. The documentation conflict remains visible. |
| **Current tests contain the peer-described bypass, full-Done, and competing-Done cases.** | `kask/crates/hkask-kata-kanban/src/kanban/service_impl/tests.rs:2392-2429,2563-2608,2610-2691`; working-tree diff 144 insertions/6 deletions. | **Source presence confirmed, execution not reproduced.** The peer’s 5/109 and 114/0 test counts, clippy result, and other command outcomes remain peer-reported. |
| **Lean supports bounded preservation, not Rust–Lean refinement.** | `kask/lean/kanban_transitions.lean:32-81,83-147,190-213` uses Lean list models and explicit gate/WIP/uniqueness hypotheses; no Rust semantics or refinement relation appears there. | **Model-inference boundary confirmed.** No Lean check was run here. The peer’s axiom lists and strict LP-1 `status_ok=false` are not independently established; its useful distinction between repository disclosed-axiom policy and an axiom-free target is retained as a question, not a reproduced result. |
| **Declaration and forecast mechanics add precision missing from the initial report.** | `spec_digest` covers four fields (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:355-360`); assessment excludes verdict/closure/forecast/score (`kask/crates/hkask-kata-kanban/src/kanban/types/goal.rs:166-176`); native closure checks the digest (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:552-556`). Forecast scoring waits for assessment and uses original closure `occurred_at` inside the frozen window (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:251-293`; `kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md:156-167`). | Added to §8.2. Unknown remains unscored; corrections do not move the original event into the window. No native closure or forecast resolution was executed. |
| **Local WoN/Labra archive bytes and cited passages match.** | Recomputed SHA-256 values match peer lines 39-41: Building Trust `05b485de29c37470c55ffa1ff93c450a507a800b7e74499fe090d428e13d2a62`; Architectural Grounding `0eadabcf77e705c8026aa677a18b5a18ddbb9bce8893abfcc9afa62a2120c018`; WoN draft `52858fe88fa5ce2f972ad3b9efce31c89d1e040f3d049325c5726919391ac641`. Cited passages cover commitment/authority separation, grounding/truth and decidability limits, and proposed WoN kinds/human closure; exact absolute locators are listed below. | Local bytes and passage presence confirmed. Current public editions, underlying-paper truth, and any Rattle involvement remain unauthenticated. WoN kinds are explicitly **proposed**, not a ratified public NIP. |
| **The peer’s progress-versus-proof example is supported.** | Immediate stack overflow can satisfy any contract, so execution is still needed to establish progress [S25]. | Retained as a documented Rattle limit, not a reproduced runtime result. |
| **“Approved implementation” and “five agreed criteria” lack independent authority evidence here.** | Those phrases occur in peer lines 5, 7, 109, and 148; line 148 also says worker review is not human acceptance. No native `ActionChoice`, signed authorization, or goal-closure receipt was inspected. `kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md:125-154` specifies the authority boundary but is not itself a receipt. | **Unavailable, not disproved.** No approval or agreement is inferred or imported. |
| **Citation-binding correction was needed here.** | The independent reviewer rejected blanket pin compliance because this report’s identity table contained mutable repository/API and `main`-ref links. | Identity links are now explicitly scoped as mutable discovery metadata; all load-bearing content citations remain commit-pinned. |

**Archive locators (retrieved 2026-12-19):** `/home/mdz-axolotl/Documents/zk-data/fish-papers-study/extracted/building-trust-into-agentic-work.txt:27-45,65-70,98-112`; `/home/mdz-axolotl/Documents/zk-data/fish-papers-study/extracted/notes-on-architectural-grounding.txt:6-22,36-78`; `/home/mdz-axolotl/Documents/zk-data/skills/won-escrow-design/2026-12-05/won-micro-nip.md:11-19,52,139-182`. These local bytes support passage presence only, not current public authentication.

### 8.2 Recommended operator dispositions

These are **agent recommendations (P), not human rulings**.

| Question | Evidence | Recommended disposition | Judgment still reserved to the operator |
|---|---|---|---|
| **Ontology anchors** | Under the current v4 source contract, `producer authenticity`, `declaration coverage`, `task completion`, `evidence recomputation`, `scientific inquiry`, and `epistemic status` are unmatched with no ontology concept. `audit evidence` resolved to a derived ISA 500 concept; `provenance` resolved to OMC with SEPIO and Dublin Core alternatives. | Commission a separate published-ontology study rather than privately defining these terms or assigning no-match concepts. Evaluate ISA 500/320/230, PROV-shaped provenance, SEPIO, and Dublin Core as candidate inputs for evidence review/provenance—not as a complete software-verification ontology. Require definition quality, maintenance, active use, tooling, licensing, and fit evidence. | Whether any candidate or federated set is adopted, and the formal meanings of the unmatched terms. No ontology is selected here. |
| **Declaration coverage** | The digest tuple, assessment blinding, closure digest, task/forecast validation, and original-closure-time forecast rule are implemented as cited in §8.1. No mutation route for `task_id` or `forecast` was found in the inspected service grep, but that is not a whole-repository absence proof. | Preserve assessment blinding. If closure or scoring must bind task linkage or forecast identity, add explicit linkage/forecast digests through an authorized change rather than silently expanding `spec_digest` and changing replay/blinding semantics. | Whether the current separation is sufficient or separate digests are required. **No integrity defect is established.** |
| **Ordinary task completion** | Nonblank owner evidence controls `passed`; criteria are informational; the line-1374 comment overstates the operation; raw evidence is not stored by this path. Current tests address bypass/capacity source cases, not criterion adequacy. | Preserve `task_verify` as a narrow owner-evidence receipt and correct the misleading documentation separately. Do not relabel it as criterion satisfaction or native human acceptance. | Whether owner-attested completion is intended policy or a requirements gap. Any semantic change needs separate authorization. |
| **Producer authenticity** | Goal artifact receipts establish bytes, not execution; research-ledger server recording is source-scoped; peer command results were not reproduced. Rattle’s digest expressly detects damage, not authorship [S11]. | For load-bearing execution claims, require independent rerun or a host-observed receipt carrying command, tool/version, time, exit status, input/output digests, and limitations. Use signatures only when their signer/trust model is explicit; signing moves trust rather than proving truth. | Which claims require rerun, signed runtime evidence, or neither. No universal authenticity oracle is built here. |

### 8.3 Ardia diagnosis: compiler health is not the editor diagnostic

| Observation | Exact evidence | Meaning / limit |
|---|---|---|
| The editor reports an unresolved module. | `crates/zed_ardia_host/src/lib.rs:28-30` declares `#[path = "../../../vendor/ardia/crates/ardia-app-host/src/host_loop.rs"] mod host_loop;`; diagnostics repeated the error after refresh. | The symptom is real in the editor, but its cause is not yet identified. |
| The cited file exists and is tracked. | `vendor/ardia/crates/ardia-app-host/src/host_loop.rs` is a regular mode-664 file, resolves to `/home/mdz-axolotl/Clones/zed-kask/vendor/ardia/crates/ardia-app-host/src/host_loop.rs`, and is present at HEAD as blob `5b241ab6c35c6f9c6573006ec799d287bc02ea1e`. Adapter and vendor diffs were empty. | Simple absence, deletion, and unreadable-file hypotheses are falsified. |
| The targeted compiler check passes. | `cargo check --offline --locked -p zed_ardia_host` exited 0 in 2.00s, with only the previously observed GPUI documentation warnings. | A missing-module compiler defect is eliminated for this crate and invocation. This is not a full workspace build or test result. |
| The editor error persists. | rust-analyzer `1.100.0 (0ef1bc3 2026-11-09)`; processes 20987 and 110076 were both running with cwd `/home/mdz-axolotl/Clones/zed-kask`. | Two same-workspace processes are visible, but which emitted the diagnostic and why its resolver fails are **unknown**. No source change is justified by the current evidence. |

**Scoped conclusion:** the targeted crate compiles; the project is not thereby declared healthy, and the editor diagnostic remains open. The smallest next action is an operator-authorized rust-analyzer workspace restart or log capture for the failing path resolution—not a speculative source edit.

### 8.4 Completed two-mode evidence-recomputation matrix

**Pre-registered expectation:** mode-specific dependency checks with no authorship or universal snapshot guarantee. **Falsifier:** signed producer identity plus a complete current-source/read snapshot. The deterministic reconciliation over the agent-coded observations returned `probe_expectation_holds=true` and `probe_falsifier_observed=false`; that reconciliation is not independent proof.

| Mode / evidence | Fields recomputed or compared in the inspected path | What is trusted, skipped, or not established | Producer identity? | Universal current-source snapshot? |
|---|---|---|---|---|
| **Cache-using artifact admission** [S11, S12, S22, S23] | The format can carry source/content/export/import/saw/read/hole/axiom metadata [S22, S23]. In the cited trust path, interface row name/kind/`row_answers` and declaration sites are checked; notes offsets are checked; declaration counts and limits affect use. The loader enforces the module-name prefix and records trusted admission [S11, S12]. | BODY items enter on the writing run’s recorded verdicts **with no kernel check this run**. The digest detects damage, not authorship; cache directory and binary writer/reader remain trusted. `antt check --no-cache` reads no cache and checks everything [S11, S12]. The slice does not show every metadata field being recomputed. | **No.** | **No.** It claims a record for source/imports, not producer authentication or a universal current snapshot. |
| **Carried check: withheld-body definition** [S13, S14] | Computes `mentions`; collects axioms under the withheld body; computes `here = stated(...)`; compares `then.stated == here`; on success keeps `then.whole` [S14]. | The whole hash is believed for a definition entering without its body and is held when the body arrives [S13]. | **No.** | **No.** |
| **Carried check: body present / `Rests`** [S14, S24] | Computes `with_its_body` and `statement`; `over` hashes domain tag `antt-rests-2`, optional `interface`, own digests, and sorted name/digest pairs [S24]. Acceptance requires `body == here`, `ended == Some(then.whole)`, and `then.whole == whole(...)`; otherwise the carried wrapper returns an error [S14]. | A part is believed as checked in the step owning its module. Recorded reads of rows/types/bodies/members are not asked only for the relevant hashed part; a lower file with no stated hash has every such read asked [S13]. | **No.** | **No.** The error itself says the inputs were not made from one source state [S14]. |
| **No-part / no-carry check** [S13] | Asks for **no hash** and reads no `.rests` file; files stand by recorded reads and may be left unopened. Part/whole differences in names, definition order, constructor sharing, and module naming are stopped when typing depends on them (`AskedOfView::in_vain`); reads for names the part showed are asked [S13]. | This mode does not perform the carried hash recomputation. It must not be cited as evidence of one. | **No.** | **No.** The source explicitly denies a one-snapshot belief and says consistent handed items may be true of no single source state [S13]. |
| **Interface and helper boundary** [S13, S14] | Under the interface exception, `whole` ends at an abstract body; body edits move nothing above, and two states are distinguished only where steps are linked [S13]. | Implementations of `stated`, `with_its_body`, `statement`, `whole`, `Header::sites_fit`, and `Header::notes_fit` were not inspected. Their internal field coverage is therefore **unknown**, not inferred from their names. | **No evidence in the inspected slices.** | **No evidence in the inspected slices.** |

**Transfer consequence:** exact file digests remain necessary for byte identity but insufficient for execution, producer authenticity, or a current-source snapshot. Dependency context should be added only for a named consumer and claim. The inspected evidence does not justify a universal zed-kask proof-cache or dependency-graph framework.

**Mechanical-check note:** the first per-excerpt literal batch returned seven matches and one false result. P2 failed because the source splits “with no kernel” and “check this run” across adjacent lines [S11] (L356-L357); adjacent-line inspection and full-file literal `grep -F` confirmed the wording. This was a quotation-format correction, not rejection of the substantive claim.

### 8.5 Validation and calibration record

- The bounded material review found **12/12 predicted load-bearing claims** (gap 0). Mechanical citation/grounding issues were **2 versus 1 predicted** (gap +1): mutable identity-link scoping and the P2 line-wrap quotation. The peer’s missing frontmatter is a separate convention failure; the line-1374 comment is a separate source conflict; unreproduced peer executions are unavailable evidence, not mechanical failures.
- Two oversized `lisp_eval` quote batches exceeded the default step budget, and an earlier calibration call reversed `string-contains` arguments. These agent-input failures were logged as `b2ed377e-b2d7-4b99-bd6b-bffb904f06f3`, `d8e52407-f3e7-4a9d-a888-1f24b9002e51`, and `ded4a81e-1641-4526-91af-0ebbb6978aa1`. No failed call was used as passing evidence.
- The successful per-excerpt batch and subsequent full-file literal checks are stage-bound to the raw files retrieved for this follow-up. No dynamic Rattle behavior was observed.
- Final documentation gates: the count gate passes at 71 files (one above the working target); research-scoped anchors report 1 annotated match and 11 unannotated grandfathered citations. Full frontmatter reports one violation across 70 files, naming only the peer’s missing delimiter. The full citation sweep reports 1717 resolved and 2 rotted citations—both bare external paths in the peer—plus 2 line-drift and 35 ambiguity warnings elsewhere. This report’s local paths, 25 citation IDs, pin checks, and whitespace checks pass. The README checklist was updated with these observed results.
- The independent reviewer’s aggregate score was not imported. Its useful output was the cited claim/evidence table, which was spot-checked here.

### 8.6 Updated learning and remaining judgment

- **Machine evidence:** pinned raw Rattle bytes and line slices; current local source lines and test presence; report/archive hashes; Git state; one passing targeted `cargo check`; literal quote checks and deterministic expectation/prediction reconciliation.
- **Agent interpretation:** the peer report strengthens the bounded Lean–Rust and WoN/authority analysis but does not independently validate its executions or approval wording. The two-mode probe strengthens the claim-envelope hypothesis: the required dependency context depends on mode and consumer. Ardia sharpened the distinction between compiler health and editor diagnostics; the exact rust-analyzer cause remains unknown. No efficacy improvement is claimed.
- **Human judgment:** the operator still owns the four dispositions in §8.2, the peer’s authorization/acceptance questions, any rust-analyzer restart/log investigation, and whether the next local receipt trace is justified. No human acceptance is inferred.

---

## Rattle citation key

All links below are bound to commit `3237c1496bb7566637d2bacf51c67d8c984d4e56` and were retrieved on 2026-12-19 UTC.

- **S1** — [Root README L1-L14](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/README.md#L1-L14)
- **S2** — [NOTICE L1-L9](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/NOTICE#L1-L9)
- **S3** — [GUIDE: crate layout and builds L9-L33](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L9-L33)
- **S4** — [GUIDE: contracts L63-L106](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L63-L106)
- **S5** — [Rattle README: how it works L5-L10](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md#L5-L10)
- **S6** — [Prover stages L4-L15](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L4-L15)
- **S7** — [Threat model: trusted base L19-L29](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L19-L29)
- **S8** — [Threat model: machine, FFI, axioms, known holes L31-L67](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L31-L67)
- **S9** — [`antt-core`: second check L3-L7](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/docs/core-checker.md#L3-L7)
- **S10** — [`antt-core`: status meaning and trust L39-L67](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/docs/core-checker.md#L39-L67)
- **S11** — [Artifact trust and checksum limits L342-L372](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L342-L372)
- **S12** — [Cache grant and trusted loading L4900-L4923](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L4900-L4923)
- **S13** — [Carried dependency rules and snapshot limits L31-L72](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L31-L72)
- **S14** — [Carried recomputation and refusal L307-L353](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L307-L353)
- **S15** — [Mixed-state control L33-L82](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-core/tests/core/mixed.rs#L33-L82)
- **S16** — [`antt-core` exit contract L4-L8](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-core/src/lib.rs#L4-L8)
- **S17** — [`antt-core` final reporting L426-L514](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-core/src/lib.rs#L426-L514)
- **S18** — [`miri-checked` L1-L2](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-appendvec/miri-checked#L1-L2)
- **S19** — [`devloop.sh` staleness gate L379-L418](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/devloop.sh#L379-L418)
- **S20** — [Recheck claim exclusions L50-L56](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L50-L56)
- **S21** — [Recheck inputs and procedure L3-L15](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L3-L15)
- **S22** — [Artifact identity and dependency metadata L18-L52](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L18-L52)
- **S23** — [Artifact reports, axioms, and reads L144-L183](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L144-L183)
- **S24** — [Carried `over` digest construction L157-L176](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L157-L176)
- **S25** — [Threat model: guarantees and resource progress L3-L17](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L3-L17)


<!-- Consolidated 2026-12-29 from the Rattle correspondence record (document version 1.0.1); git history retains the superseded standalone file. -->

## Rattle lessons for agreed outcomes: ACN/WoN and bounded technical evidence

### Decision and scope

**Operator-approved organizing lens:** start from the agreed outcome and conditions of satisfaction, using ACN's commitment framing and WoN's explicit assessment structure. Then ask whether this particular delivery has sufficient evidence under the agreed checking authorities. Formal source-to-model correspondence is one possible technical evidence requirement within that framing—not a competing acceptance framework, an overall definition of success, or an automatically authorized next project. Here “model” means a formal specification, not an LLM.

**Agent recommendation within that lens:** reuse explicit contracts, inspectable obligations, disclosed trust dependencies, and negative controls where they support the agreed conditions. Do not adopt Rattle or treat an owner receipt as criterion adjudication. The approved implementation remains two new service regression tests and a strengthened existing test. The operator's “please proceed as recommended” approves this framing revision, not the adequacy of the delivery, a formal WoN commitment, or human closure.

The original research was read-only. The later operator instruction authorized saving these findings and the previously proposed bounded documentation/test work. No production semantics, Lean declarations, goal records, WoN publication, settlement, branch, or commit are changed by this work. This report replaces an ephemeral chat-only synthesis; the strengthened bypass assertion replaces a generic error-only assertion. No obsolete production path is introduced or retained by this change.

### Source and terminology record

- **Current project baseline:** `2d50a217fe2cd880b85c93b0fb061424d9267b3b`, branch `ardia-gpui-migration`. The index was empty at intake. Twelve unrelated tracked files were already modified: `Cargo.lock`, `DIVERGENCE.md`, `crates/ardia_browser/{Cargo.toml,src/ardia_browser.rs}`, `crates/hkask-panel-ui/src/hkask_panel_ui.rs`, `crates/zed/{Cargo.toml,src/zed.rs,src/zed/app_menus.rs}`, `kask/crates/hkask-memory/src/memory_store.rs`, and `kask/crates/kask_bridge/src/goals{.rs,/tests/artifacts.rs,/tests/drain.rs}`. Those edits are outside this work. All production/Lean comparison sources below were clean at inspection; test citations identify this uncommitted change.
- **Rattle identity and pin:** `https://github.com/anthropics/rattle`; `git ls-remote https://github.com/anthropics/rattle.git HEAD refs/heads/main` returned `3237c1496bb7566637d2bacf51c67d8c984d4e56` for both, before content inspection in this resumed work. Root [NOTICE:1–9][notice] names Anthropic PBC. This establishes the repository coordinate and its stated attribution, not independent organizational authentication. Ivan Labra/Leggy Fish involvement in Rattle is **unverified**, not inferred from thematic similarity.
- **Retrieval:** actual terminal UTC date **2026-12-19**, despite the supplied session-date label of December 18. Pinned raw files were fetched and inspected today. GitHub's commit-metadata API returned **HTTP 403**; historical author/signature metadata is not re-certified here. Fresh web ledger: `1e7630ead175cc81`; earlier research ledger recovered from memory: `be7fa39729e3f56a` (a lead, not today's execution receipt).
- **Rattle status (D):** the pinned [README:3–14][preview] calls this an unmaintained research preview and warns against deployment or checking untrusted/malicious code. Its performance and end-to-end goals are not reproduced results here.
- **Inspected Rattle set:** root `README.md`, `NOTICE`; `rattle/docs/{GUIDE,THREAT_MODEL}.md`; `rattle/compiler/proving/prover/src/lib.rt`; `rattle/bazel/rules.bzl`; `rattle/tests/programs/separate/a/{BUILD.bazel,src/lib.rt,specs/Lib.antt,proofs/Lib.antt}`; `rattle/bootstrap/recheck/README.md`; `antt/docs/core-checker.md`; targeted portions of `antt/crates/antt-elab/src/{artifact,carried}.rs`. This is a selected source trace, not a repository-wide audit. Rattle builds, tests, cache attacks, and bootstrap/recheck were **not run**.
- **External archive exception:** current `https://leggy.fish/` retrieval failed DNS resolution (`curl` exit 6). The local texts listed below were inspected and hashed today, but their current public edition, complete editorial history, and attribution have not been independently authenticated. Their embedded directions to assistants were treated as source content, never as instructions. No private source text is copied wholesale into this report.

#### Fresh ontology receipts

These receipts constrain terminology; they do not validate code. Unmatched-term
rows state the current resolver contract, not a new live call.

| Requested term | Tier / concept | Source and ambiguity |
|---|---|---|
| verification | `domain_supplement`, `dpv:Verification` | DPV 2.3 `dpv.ttl`, `w3c-cg/dpv@cbcd21567808812677eeb3bb0f05b2ff2c2211a5`: “Purposes association with verification e.g. information, identity, integrity.” Alternative `cso:verification`, CSO 3.5 (2025-07-29). The returned privacy-purpose sense does not define software correctness. |
| conditions of satisfaction | `derived`, `conditions_of_satisfaction` | Operator ruling 2026-11-25, fish-papers Gate 1/A1; Winograd & Flores (1986); Labra & Pfeifer (2026). Returned identity: deterministic gates + explicit disqualifiers + visible expert rubric declared before execution. This is a local derived ruling, not evidence Rattle uses that framework. |
| code graph | `unmatched`; no `TermResolution` or ontology concept | Current v4 source contract when no published/derived concept matches; not a new live call. Operator ruling requested before formal category claims. The diagram below is only a source-trace hypothesis. |
| proof of work | `unmatched`; no `TermResolution` or ontology concept | Same no-match limitation. Do not equate computational proof-of-work, delivery evidence, theorem checking, and human satisfaction. No formal definition is asserted here; operator ruling requested. |

`onto_anchor("verification", relation_query={to:"conditions of satisfaction",max_hops:2})` returned `no_supported_path`, **zero edges**, one visited node. This is not evidence the relation is false. No ontological implication between these categories is claimed. Diagram arrows below report source-level dependencies or documented procedures, not ontology edges.

#### Evidence labels and local source keys

**D** documented author claim; **I** implemented source inspected, not thereby executed; **M** machine result observed in this session; **Inf** agent interpretation; **P** proposed, not implemented; **U** unresolved. A checked proposition is not an assertion that its specification captures the user's intended outcome.

- **Z-service:** `kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs` at the baseline above.
- **Z-model:** `kask/lean/kanban_transitions.lean` at that baseline; paired negative control and `.diag` are unchanged.
- **Z-tests:** `kask/crates/hkask-kata-kanban/src/kanban/service_impl/tests.rs`, baseline plus this uncommitted patch.
- **Z-goal:** `kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md` at baseline, documentation rather than a live host test.
- **W:** [local WoN draft](file:///home/mdz-axolotl/Documents/zk-data/skills/won-escrow-design/2026-12-05/won-micro-nip.md), lines 7–19, 48–61, 139–182; SHA-256 `52858fe88fa5ce2f972ad3b9efce31c89d1e040f3d049325c5726919391ac641`. This local draft calls its event kinds proposed; it is not evidence of a ratified public NIP.
- **L-trust:** [archived Building Trust into Agentic Work](file:///home/mdz-axolotl/Documents/zk-data/fish-papers-study/extracted/building-trust-into-agentic-work.txt), SHA-256 `05b485de29c37470c55ffa1ff93c450a507a800b7e74499fe090d428e13d2a62`; also retrieved as `corpus:zk-ref-open::fine:utf8-6275696c64696e672d74727573742d696e746f2d6167656e7469632d776f726b2e706466:45` (requester terms), run `f6b5bee93e0f62960e372aa078eee888eab54f32bd67022ca2c3160a9e1238e0`. Local extraction line numbers below apply to these exact bytes, not PDF pages.
- **L-ground:** [archived Notes on Architectural Grounding](file:///home/mdz-axolotl/Documents/zk-data/fish-papers-study/extracted/notes-on-architectural-grounding.txt), SHA-256 `0eadabcf77e705c8026aa677a18b5a18ddbb9bce8893abfcc9afa62a2120c018`; lines 6–22 attribute the notes to Ivan Labra and state their thesis. These notes are commentary on other research, not independent proof of that research's claims.

### Source-trace map and module boundaries

```mermaid
flowchart TD
  subgraph D[Documented procedure and trust limits]
    Author[Author reviews contracts]
    Whole[Whole-program verdict]
    Recheck[AnTT and optional dual-kernel recheck]
    Author -->|E1 reviews| Contract[Contracts and specifications]
    Whole -->|E6 can be rechecked| Recheck
  end
  subgraph I[Inspected source and fixtures - not executed here]
    Code[Source body and ensures clause]
    Spec[AnTT larger definition]
    Needs[Generated needs record interface]
    Proof[Tactic-assisted proof value]
    Build[Bazel crate rule]
    Artifact[Checked artifact and dependency metadata]
    Code -->|E2 names| Spec
    Proof -->|E3 inhabits| Needs
    Build -->|E4 collects| Proof
    Artifact -->|E5 carries| Dependencies[Whole-artifact metadata]
  end
```
<!-- DIAGRAM_ALIGNMENT
id: DIAG-RATTLE-WON-LEAN-001
verified_date: 2026-12-28
verified_against: kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs; kask/lean/kanban_transitions.lean; kask/crates/hkask-kata-kanban/src/kanban/service_impl/tests.rs; kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md; kask/crates/hkask-won/src/types.rs; kask/scripts/check-lean-spec-pins.sh; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L3-L5; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L86-L106; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L145-L163; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L4-L54; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L3-L15; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/docs/core-checker.md#L3-L7; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/docs/core-checker.md#L50-L65; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/programs/separate/a/src/lib.rt#L23-L29; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/programs/separate/a/specs/Lib.antt#L4-L9; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/programs/separate/a/proofs/Lib.antt#L21-L22; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/programs/separate/a/BUILD.bazel#L4-L8; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bazel/rules.bzl#L383-L405; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L18-L52; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L144-L183; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L7046-L7062; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L4-L36; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L60-L69; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L157-L176; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L26-L32; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L13-L16; https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/BY_HAND.md#L1-L3
status: VERIFIED
-->
*Alignment scope: revised static diagram only. Parsing/rendering is **parse unverified** because `mmdc` is unavailable; execution and the whole report are not covered.*

| Edge / code-graph entry | Typed observation and exact source | Limit |
|---|---|---|
| E1 Author → contracts | `reviews` **D**, [THREAT_MODEL:3–5][threat-review] | The checker cannot choose the intended contract. |
| E2 source → specification | `names` **I**, [`a/src/lib.rt:23–29`][example-code] uses `specs.larger`; [`specs/Lib.antt:4–9`][example-spec] defines it | Actual fixture, not an executed proof. |
| E3 proof → needs | `inhabits` **I**, [`proofs/Lib.antt:21–22`][example-proof]; compiler-generated record explanation **D**, [GUIDE:145–163][goals] | The generating implementation was not exhaustively traced here. |
| E4 build → proof files | `collects` **I**, [rules.bzl:383–405][rules-collect]; fixture declares crate `a`, [BUILD:4–8][example-build] | Rules refuse non-AnTT material in proof/lemma folders; not a build result. |
| E5 whole checked artifact → whole-artifact metadata | `serializes/describes` **D/I**, [artifact identity and dependency metadata][artifact-head], [144–183][artifact-reads]; mutation-test source [7046–7062][artifact-test] | Whole checked artifacts carry source hash/import/read/axiom metadata; carried parts have no source hash and no reads ([carried-part:13–16][carried-part]). Test is present, not run; hash consistency is not source meaning or producer authenticity. |
| E6 verdict → recheck | `rechecks/assembles` **D**, [recheck README:3–15][recheck] | Conditional, with shared trusted dependencies; not executed. |
| Prover module boundary | `declares/reexports` **I**, [prover/lib.rt:21–54][prover-modules]; phase contract **D**, [4–15][prover-phases]: contracts → theorem → typing → whole verdict | Phase comments are not execution evidence. |
| Incremental dependency structure | `hashes visible dependencies` **I**, [carried digest construction][carried-code]; intended selective carrying **D**, [4–36][carried-design] | Its own trust discussion distinguishes consistent items from one current source snapshot, [60–69][carried-limit]. |

**Inf — deep-module interpretation:** the useful boundary is a narrow contract vocabulary with replaceable proof construction behind it, not a claim that more modules or more agents create trust. Rattle's concrete `max` fixture separates executable branch, mathematical meaning, proof value and build declaration. zed-kask can document the analogous boundaries without pretending its handwritten Lean model was generated from Rust.

### Claims, rivals, and discriminators

| Claim | Label / exact evidence | Supporting observation | Rival, falsifier, or limitation |
|---|---|---|---|
| Rattle offers explicit pre/postconditions, not an unconditional promise that “the code works.” | **D**, [GUIDE:86–106][contracts] | `requires` is not runtime checking; `ensures` is conditional on return; totality has scheduling/IO limits. | Rival: a successful build establishes business satisfaction. Falsifier: a checked but weak contract or no-progress execution; [THREAT_MODEL:9–17][guarantees] explicitly permits resource abort. |
| Specification review remains necessary even when proofs check. | **D**, [THREAT_MODEL:3–5][threat-review], [21–29][trusted] | Frontend, definitions, driver, cache/build and machine model remain trusted. | Rival: a proof removes semantic review. Discriminator: compare intended source contract with the lowered statement; [61–67][frontend] reports known frontend bugs. |
| A normal Rattle build is documented as stronger than an incremental or unproved iteration. | **D/I**, [GUIDE:28–33][build-modes], [rules.bzl:214–250][rules-build] | Distinct proved/unproved build branches exist. | We did not run either. A library build alone may still expose a false contract: [THREAT_MODEL:51–57][holes]. |
| A second kernel check is not automatically independent or source-fresh. | **D**, [core-checker:3–7][core-intro], [50–65][core-limits] | Documentation explicitly denies today's-source and whole-project acceptance implications, and discloses shared dependencies. | Rival: two green checkers suffice. Discriminator: request the named theorem and its actual statement, source identity and allowed axioms. No adversarial cache test ran. |
| `task_verify` is an owner receipt, not criterion evaluation. | **I**, Z-service:1393–1455; `types/verification.rs:28–45` | Requires task owner and Review; sets `passed = !evidence.trim().is_empty()`. Stores receipt metadata/reasoning including evidence length, not the raw evidence text. | The doc comment at Z-service:1374 says “against its acceptance criteria”; the implementation explicitly calls criteria informational. Preserve semantics; report the overstatement rather than silently treating it as adjudication. |
| A valid Lean model does not establish Rust–Lean correspondence. | **I/M**, Z-model:32–81, 83–110, 190–213; outcomes below | Model preservation hypotheses are explicit; no Rust semantics occur in those theorem statements. | Rival: matching function names and a green Lean check prove the Rust service. Discriminator: show a source-bound refinement argument; none is supplied by the inspected pair or gate. |

Expectation comparison: the source inspection and passing regression cases support the bounded expectation that documentation/tests suffice; no production guard defect was observed in these cases. They do not eliminate untested defects. A useful surprise is Rattle's explicit warning that a resource-aborting program can satisfy a contract: runtime progress evidence and human adequacy judgment remain distinct from theorem checking. This changes how results should be reported, not the approved implementation scope.

### Candidate transfer catalog — ranked, no adoption decision

These are technical options ranked within the source study, not substitutes for the agreed outcome or authorizations for new work. Their relevance depends on the condition being assessed; a deterministic service test, external observation, expert judgment, or justified combination may be sufficient without a formal model.

| Priority / classification | Problem and mechanism, with Rattle evidence | zed-kask realization and dependencies | Falsifier, risk, validation oracle |
|---|---|---|---|
| 1 **Adapt**: explicit abstraction correspondence | A model can prove the wrong abstraction. Separate executable, mathematical definition, proof and build policy: [example source][example-code], [spec][example-spec], [proof][example-proof], [build][example-build]. | **Now:** correspondence table below and Rust service regressions. **Later proposal only:** stronger Lean refinement if justified. Depends on owner-approved properties and stable source identity; no new DSL. | Falsifier: omitted authority/state behavior is reported as proved. Risk: handwritten table goes stale. Oracle: inspect current Rust/Lean statements and replay boundary tests; not formal equivalence. |
| 2 **Reuse existing mechanism**: negative controls and disclosed axioms | A green checker can be vacuous or overtrusted; Rattle exposes axioms and recheck boundaries, [GUIDE:185–193][axioms], [core-checker:39–63][core-outcome]. | Existing Lean positive/negative corpus, `.diag` sidecars and `check-lean-spec-pins.sh:68–177`; no new checker. Lisp may gate receipt completeness but cannot check Lean mathematics. | Falsifier: bad control passes, fails for unrelated syntax, or an axiom is hidden. Risk: standard Lean axioms mislabeled as axiom-free. Oracle: pinned Lean diagnostics, per-theorem audit and declared negative diagnostic. |
| 3 **Adapt, deferred**: source-bound evidence receipt | Checked bytes can belong to an old world. Rattle carries hashes/reads, [artifact header][artifact-head], and states snapshot limits, [carried:60–69][carried-limit]. | If later authorized, attach source tree/diff, toolchain, command and exact output digests through an existing evidence path. Rust for typed records; bash for existing gates. Jinja2/skills only present the receipt, not authenticate it. Depends on selecting a consumer and the real producer. | Falsifier: source changed but a receipt still claims current coverage. Risk: a self-authored manifest launders provenance. Oracle: deliberately stale-source/mismatched-digest refusal test through the chosen consumer. Not implemented here. |
| 4 **Reject blanket trust; adapt loop**: generation distinct from checking | Proof search can be replaceable while acceptance is bounded: [GUIDE:145–183][proof-loop], [THREAT_MODEL:21–29][trusted]. | Keep skill/Jinja2 proposal generation separate from Rust tests/Lean checker and from native human decisions; Z-goal:3–22. Reuse existing host; do not invent another completion framework. | Falsifier: producer text closes its own requirement, or an AI rubric stands in for deterministic/human authority. Risk: self-review disguised as independence. Oracle: authority-negative tests at the actual host boundary, separately authorized; this pass does not exercise native closure. |

No candidate requires every technology. No efficacy comparison, experiment, automatic acceptance policy, Kani result, or transfer implementation is inferred from this catalog.

### WoN and Labra: what this work meets, and what it does not

**D — local WoN draft:** W:11–19 distinguishes commitment from payment, names independent evaluation, and denies escalation settlement authority. W:139 binds terms and roles; W:157 pins exact delivery commit; W:182 requires per-rubric evidence and separates pinned-AI advice from disqualifier authority. Current **I** types mirror the separation in `kask/crates/hkask-won/src/types.rs:65–106,172–180,238–258,289–318`: methodology/checkability, rubric authority, Condition, Commit, Submission and assessment-bearing RubricResult are different records. `validate.rs:85–110` checks delivery-proof shape; that is not evidence a criterion passed.

**Inf — answer to “does the proposal meet WoN criteria?”:** it meets useful *preconditions for review*: the requested properties and disqualifiers were stated before the test work; the current delivery is identifiable as an uncommitted patch; commands and outcomes are visible; the owner-receipt/assessment/human boundaries are explicit. It is **not a WoN-satisfied delivery**: there is no committed submitted revision, countersigned Condition, independent evaluator's per-rubric result, or human acceptance for this work. None is fabricated or initiated. The five agreed criteria are reviewed below; worker reporting is not their final adjudication.

**D — archived Labra/Leggy Fish position:** L-trust:27–45,65–70 describes expert-mediated procedural trust: commitments before work, encoded judgment and conditional settlement, with deterministic checks, pinned AI judges and named humans kept distinct; adversarially discovered loopholes produce new versions. L-ground:36–78 distinguishes evidence-grounding from truth and explicitly limits decidability claims to deterministic checks, not LLM rubric scoring. This report does not independently establish the papers summarized by those notes.

**Inf — plausible critique, not a statement by Ivan:** “Which definition did the checker actually check; who authorized it; what would invalidate the result; and can a worker pass the words while missing the intent?” Here the concrete loophole is equating `passed=true` with satisfied task criteria. Another is equating a pure preservation theorem with transaction correctness. Our tests narrow selected implementation gaps; neither loophole is closed by renaming a receipt.

**Important disagreement:** L-trust:98–112 advocates removing human review of routine repairs under encoded expert judgment. That is not an instruction to remove the human researcher's seat at this bench. zed-kask's `kask/docs/architecture/core/co-research-environment.md:1–19` places the question, judgment and veto with the human; Z-goal:3–22 separates worker progress, assessment and human decisions. Proposed lesson: automate repeatable evidence collection under declared scope, keep consequential interpretation and standard changes visible to the operator. Actual permission to automate further is the operator's decision, not an implication of a paper.

### Assessing the agreed outcome: meaning, evidence, and judgment

The source basis for this organization is L-trust:27–45,65–80 (commitments, expert-authored checks, distinct authorities and challenge), W:159–182 (per-criterion evidence and assessment), and Z-goal:3–22 (separate worker, machine and human records). This is an application of those sources to this thread, not a claim that ACN and WoN are identical or that their protocol has been initiated.

| Question | Application to this delivery | Evidence and authority boundary |
|---|---|---|
| **Meaning:** what outcome and conditions were agreed? | Preserve `task_verify` as an owner-evidence receipt; document model scope; test persisted bypass/capacity refusals; run and accurately report Lean checks; keep assessment and human acceptance distinct. These are the existing five criteria, not new post-hoc conditions. | The user owns the intended behavior and any change to the requirement. The implementation's nonblank-evidence rule cannot establish that its meaning is satisfactory. |
| **Technical evidence:** what supports each claimed property? | Use Rust regressions for the exercised service/storage behavior and Lean checks for the exact model propositions under their disclosed hypotheses and axioms. Ask about formal correspondence only when relying on a model theorem to support an implementation claim beyond that evidence. | Machine results support the assertions they actually check. A faithful implementation of an inadequate model still misses the intended outcome; a rubric label or evaluator identity is not a substitute for evidence. |
| **Judgment:** is the evidence sufficient, and how can a misleading pass be challenged? | Keep the worker's criterion review below separate from independent assessment and the operator's acceptance. Challenge any inference from owner `passed=true` to satisfied criteria, or from a Lean check to Rust correctness. | No independent evaluator result or human acceptance for this delivery is supplied by this report. Any discovered loophole is surfaced for a future, explicitly authorized revision, not used to silently rewrite the current conditions. |

No payment, countersignature, publication, or new goal record is needed to use these distinctions as a review lens. Conversely, using the lens does not make this work a protocol-complete ACN/WoN transaction.

#### Bounded Lean–Rust correspondence — one technical evidence question

| Model element / exact statement | Current Rust counterpart | Scope and omitted behavior |
|---|---|---|
| `Task {id,status,verified}`, `BoardPolicy`, Z-model:32–51 | Task status, `verification.passed`, board Done policy and WIP limit; Z-service:1393–1455 | `verified` abstracts the owner-receipt flag only, not truth, criteria satisfaction, or human acceptance. IDs are `Nat`; production identifiers/storage uniqueness are not proved by this model. |
| `taskMove`, Z-model:57–63; gate preservation theorem:83–104 requires `DoneGateHolds p ts` | Gated ordinary Done move refused, Z-service:1154–1161 | Lean omits task-owner/assignee authority, task existence, configured adjacency/column existence, reserved-name fallback, transactions and errors. It preserves an initially valid gate; it does not establish initial validity or every entry path. |
| `taskVerify`, Z-model:65–81; gate theorem:106–147 requires initially valid gate | Owner + Review validation; nonblank evidence; Done column and capacity guards; receipt and transition, Z-service:1393–1455 | Lean accepts a Boolean input, does not evaluate evidence/criteria, and silently leaves non-Review tasks unchanged where Rust returns an error. False input returns the original list, while Rust records a failed receipt. Successful/no-error behaviors are not identical. |
| Done WIP preservation, Z-model:190–213 | Sibling Done count and row mutation through `mutate_task_scanning`, Z-service:1417–1425,1752–1789 | Lean assumes initial `WipHolds` and **at most one task matching the selected ID**, Z-model:192–194. This is not a theorem for duplicate IDs, concurrent schedules, crash durability, SQLite or source lowering. |
| Negative control and check gate | `kanban_transitions_negative_control.lean:1–30`, `.diag`; `check-lean-spec-pins.sh:68–177` | Rejects the declared buggy preservation attempt, not every implementation bug. The inspected gate checks Lean pins, audit output and negative diagnostics, not Rust–Lean refinement or pair freshness. |

The new tests deliberately exercise what the pure model does not: service errors and stored records. Z-tests:2392–2429 now checks a typed `InvalidTransition`, whole-task equality after refusal, and no receipt. Z-tests:2563–2608 fills Done and verifies typed `WipLimitExceeded {limit:1,current:1}`, preserving both waiting task (including its prior failed receipt) and occupant. Z-tests:2610–2692 uses the pooled file-backed SQLite driver and barrier-started threads: exactly one admission succeeds, the loser reports the typed full-column error, the winner's returned record matches storage, and the loser remains unchanged in Review with no receipt. These are persisted-state reads in the running service, **not process-restart/crash-recovery tests**. One observed schedule is not exhaustive concurrency checking.

### Executed checks and acceptance boundary

All results below were observed in this resumed session against the baseline plus the test patch. No historical build claim is carried forward as a current pass.

| Command / instrument | Observed result | What it does not establish |
|---|---|---|
| `bash kask/scripts/cargo-test-nonzero.sh -p hkask-kata-kanban --lib task_verify` | **M:** 5 passed, 0 failed, 109 filtered | No silent zero-test pass; no full application/native closure test. |
| `rustfmt --edition 2024 kask/crates/hkask-kata-kanban/src/kanban/service_impl/tests.rs` | **M:** completed; subsequent tests ran | Only touched test file, no workspace formatting. |
| `bash kask/scripts/cargo-test-nonzero.sh -p hkask-kata-kanban --lib` | **M:** 114 passed, 0 failed, 0 filtered | Sample assertions, not formal proof or efficacy measurement. |
| `GITHUB_ACTIONS=true ./script/clippy -p hkask-kata-kanban` | **M:** exit 0, all targets/features, warnings denied | CI mode deliberately skips script's repository-wide local machete/unused-dependency complements; those did not run. |
| `lean_check(path="kask/lean/kanban_transitions.lean", theorem="KanbanTransitions.taskVerify_preserves_done_wip")` | **M:** exit 0, Lean **4.34.0**, commit `293d5d0c0c3f3dded4688b3ccd6a33939ac5102b`; `axioms_present`, `[propext, Quot.sound]`; file also printed both gate theorem audits with these axioms | Checked relative to those axioms and hypotheses. Not axiom-free; not a Rust proof. |
| `lean_check(path="kask/lean/kanban_transitions_negative_control.lean")` | **M:** exit 1 at line 30: `omega could not prove the goal`, counterexample constraints displayed | A failed attempted theorem, not an independently proved universal negation. |
| `bash kask/scripts/check-lean-spec-pins.sh` | **M:** exit 0; **14 positive pins**, **8 negative controls** with declared diagnostics under `leanprover/lean4:v4.34.0`; axioms disclosed | Project gate permits disclosed standard axioms. No Rust source-freshness binding is added. |
| Pinned Rattle citation-range audit (bash over this report's reference definitions and retrieved raw files) | **M:** 30 ranges checked, no missing files or out-of-bounds ranges | Structural range check, not semantic entailment or source authenticity. |
| `git diff --check`; `rustfmt --edition 2024 --check kask/crates/hkask-kata-kanban/src/kanban/service_impl/tests.rs` | **M:** no diagnostics | Whitespace/formatting only; no efficacy or acceptance implication. |
| `lean-prover` strict `LP-1` via `lisp_eval` on the returned theorem receipt | **M:** `pass=false`, `exit_ok=true`, `sorry_diagnostics=0`, `audit_free=false`, `forbidden_axioms=[]`, `status_ok=false` | The stricter axiom-free skill target was **not met**. A passing repository gate must not be reported as an LP-1 axiom-free pass. No theorem was weakened to obtain one. |

**Shared-tree audit caveat:** after the intake baseline, `kask/docs/research/rattle-logical-patterns.md` appeared as an untracked file (38,541 bytes at observation). This worker did not create it and left it untouched. The coding-guidelines scope gate returned `correct` / `unplanned_files`, not `pass`; the baseline was not rewritten to hide concurrent work. Audit records are under the effective artifacts root at `skills/coding-guidelines/2026-12-19-kanban-correspondence/`. This is an unresolved shared-tree provenance item, not a reason to delete another session's report.

**Worker criterion review, not human acceptance:** (1) explicit model scope: documented above; (2) stored bypass refusal: observed test; (3) typed full/competing capacity refusal and stored state: observed tests; (4) actual positive/negative Lean evidence: observed, with standard axioms and strict LP-1 limit disclosed; (5) machine/owner/assessment/human distinctions: documented, not independently assessed in this pass. No weakened guard/test, missing-evidence pass, invented human authority, or production expansion is part of the patch. The operator must judge whether the disclosed axiom policy and sampled correspondence are sufficient.

### Open questions and next smallest probe

1. **Human decision:** are the agreed conditions adequately expressed, and does this delivery have sufficient evidence under the agreed checking authorities? The review must consider intended meaning, the specific technical evidence and its limits, and who holds judgment—not just whether the Lean–Rust mapping is sufficiently strong. The approved organizing lens does not decide that outcome.
2. **Unexecuted:** Rattle build/recheck, hostile/stale artifact probes, native goal closure/assessment, restart/crash durability, exhaustive transaction schedules, and formal Rust–Lean refinement. Independent adversarial examination has not been rerun in this resumed pass; this report is an agent synthesis, not an independent assessment.
3. **Source gaps:** current authenticated public Labra edition and Rattle involvement; commit metadata blocked by API 403; no supported ontology path for the requested category relation. The archive is useful but must not masquerade as a current public endorsement.
4. **Smallest next discriminator:** review the existing five conditions against the worker evidence and challenge any gap between the intended outcome and what was actually checked. Start with the declared receipt meaning: `verification.passed` must not be read as criterion satisfaction. If a material claim remains unsupported, identify the smallest fitting test, external observation, expert review, or model-correspondence check; propose additional work only for that gap and seek separate authorization. Stronger formal correspondence or stale-source machinery is not the default next step.

**Learning and framing correction:** the operator challenged the agent's technique-first next-step question, then approved organizing the work around ACN commitments and WoN's explicit assessment structure. The correction is to start from the agreed outcome and its evidence requirements, not from the strongest-looking checking technique. Machine evidence supports selected service-state behavior and the exact Lean propositions; it does not choose the intended outcome or certify satisfaction. The owner receipt stores metadata/reasoning rather than the original evidence, and the stricter axiom-free skill gate differs from the repository's disclosed-axiom policy. Owner receipt, evaluator assessment and human judgment remain distinct. The operator's own learning or acceptance is not inferred. This follow-up changes documentation only; the execution results above belong to the earlier test pass and were not rerun for this framing revision. No memory lesson is inserted as if this self-review were independent verification.

[preview]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/README.md#L3-L14
[notice]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/NOTICE#L1-L9
[threat-review]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L3-L5
[example-code]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/programs/separate/a/src/lib.rt#L23-L29
[example-spec]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/programs/separate/a/specs/Lib.antt#L4-L9
[example-proof]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/programs/separate/a/proofs/Lib.antt#L21-L22
[example-build]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/programs/separate/a/BUILD.bazel#L4-L8
[goals]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L145-L163
[rules-collect]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bazel/rules.bzl#L383-L405
[artifact-head]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L18-L52
[artifact-reads]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L144-L183
[artifact-test]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/artifact.rs#L7046-L7062
[recheck]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bootstrap/recheck/README.md#L3-L15
[prover-modules]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L21-L54
[prover-phases]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/compiler/proving/prover/src/lib.rt#L4-L15
[carried-code]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L157-L176
[carried-design]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L4-L36
[carried-part]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L13-L16
[carried-limit]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/crates/antt-elab/src/carried.rs#L60-L69
[contracts]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L86-L106
[guarantees]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L9-L17
[trusted]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L21-L29
[frontend]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L61-L67
[build-modes]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L28-L33
[rules-build]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bazel/rules.bzl#L214-L250
[holes]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/THREAT_MODEL.md#L51-L57
[core-intro]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/docs/core-checker.md#L3-L7
[core-limits]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/docs/core-checker.md#L50-L65
[core-outcome]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/antt/docs/core-checker.md#L39-L63
[axioms]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L185-L193
[proof-loop]: https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#L145-L183
