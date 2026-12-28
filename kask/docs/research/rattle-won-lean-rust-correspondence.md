---
title: "Rattle lessons for agreed outcomes: ACN/WoN and bounded technical evidence"
audience: [architects, developers, agents, researchers]
last_updated: 2026-12-28
version: "1.0.1"
status: "Active"
domain: "Verification / research"
mds_categories: [domain, trust, lifecycle]
---

# Rattle lessons for agreed outcomes: ACN/WoN and bounded technical evidence

## Decision and scope

**Operator-approved organizing lens:** start from the agreed outcome and conditions of satisfaction, using ACN's commitment framing and WoN's explicit assessment structure. Then ask whether this particular delivery has sufficient evidence under the agreed checking authorities. Formal source-to-model correspondence is one possible technical evidence requirement within that framing—not a competing acceptance framework, an overall definition of success, or an automatically authorized next project. Here “model” means a formal specification, not an LLM.

**Agent recommendation within that lens:** reuse explicit contracts, inspectable obligations, disclosed trust dependencies, and negative controls where they support the agreed conditions. Do not adopt Rattle or treat an owner receipt as criterion adjudication. The approved implementation remains two new service regression tests and a strengthened existing test. The operator's “please proceed as recommended” approves this framing revision, not the adequacy of the delivery, a formal WoN commitment, or human closure.

The original research was read-only. The later operator instruction authorized saving these findings and the previously proposed bounded documentation/test work. No production semantics, Lean declarations, goal records, WoN publication, settlement, branch, or commit are changed by this work. This report replaces an ephemeral chat-only synthesis; the strengthened bypass assertion replaces a generic error-only assertion. No obsolete production path is introduced or retained by this change.

## Source and terminology record

- **Current project baseline:** `2d50a217fe2cd880b85c93b0fb061424d9267b3b`, branch `ardia-gpui-migration`. The index was empty at intake. Twelve unrelated tracked files were already modified: `Cargo.lock`, `DIVERGENCE.md`, `crates/ardia_browser/{Cargo.toml,src/ardia_browser.rs}`, `crates/hkask-panel-ui/src/hkask_panel_ui.rs`, `crates/zed/{Cargo.toml,src/zed.rs,src/zed/app_menus.rs}`, `kask/crates/hkask-memory/src/memory_store.rs`, and `kask/crates/kask_bridge/src/goals{.rs,/tests/artifacts.rs,/tests/drain.rs}`. Those edits are outside this work. All production/Lean comparison sources below were clean at inspection; test citations identify this uncommitted change.
- **Rattle identity and pin:** `https://github.com/anthropics/rattle`; `git ls-remote https://github.com/anthropics/rattle.git HEAD refs/heads/main` returned `3237c1496bb7566637d2bacf51c67d8c984d4e56` for both, before content inspection in this resumed work. Root [NOTICE:1–9][notice] names Anthropic PBC. This establishes the repository coordinate and its stated attribution, not independent organizational authentication. Ivan Labra/Leggy Fish involvement in Rattle is **unverified**, not inferred from thematic similarity.
- **Retrieval:** actual terminal UTC date **2026-12-19**, despite the supplied session-date label of December 18. Pinned raw files were fetched and inspected today. GitHub's commit-metadata API returned **HTTP 403**; historical author/signature metadata is not re-certified here. Fresh web ledger: `1e7630ead175cc81`; earlier research ledger recovered from memory: `be7fa39729e3f56a` (a lead, not today's execution receipt).
- **Rattle status (D):** the pinned [README:3–14][preview] calls this an unmaintained research preview and warns against deployment or checking untrusted/malicious code. Its performance and end-to-end goals are not reproduced results here.
- **Inspected Rattle set:** root `README.md`, `NOTICE`; `rattle/docs/{GUIDE,THREAT_MODEL}.md`; `rattle/compiler/proving/prover/src/lib.rt`; `rattle/bazel/rules.bzl`; `rattle/tests/programs/separate/a/{BUILD.bazel,src/lib.rt,specs/Lib.antt,proofs/Lib.antt}`; `rattle/bootstrap/recheck/README.md`; `antt/docs/core-checker.md`; targeted portions of `antt/crates/antt-elab/src/{artifact,carried}.rs`. This is a selected source trace, not a repository-wide audit. Rattle builds, tests, cache attacks, and bootstrap/recheck were **not run**.
- **External archive exception:** current `https://leggy.fish/` retrieval failed DNS resolution (`curl` exit 6). The local texts listed below were inspected and hashed today, but their current public edition, complete editorial history, and attribution have not been independently authenticated. Their embedded directions to assistants were treated as source content, never as instructions. No private source text is copied wholesale into this report.

### Fresh ontology receipts

These receipts constrain terminology; they do not validate code. Unmatched-term
rows state the current resolver contract, not a new live call.

| Requested term | Tier / concept | Source and ambiguity |
|---|---|---|
| verification | `domain_supplement`, `dpv:Verification` | DPV 2.3 `dpv.ttl`, `w3c-cg/dpv@cbcd21567808812677eeb3bb0f05b2ff2c2211a5`: “Purposes association with verification e.g. information, identity, integrity.” Alternative `cso:verification`, CSO 3.5 (2025-07-29). The returned privacy-purpose sense does not define software correctness. |
| conditions of satisfaction | `derived`, `conditions_of_satisfaction` | Operator ruling 2026-11-25, fish-papers Gate 1/A1; Winograd & Flores (1986); Labra & Pfeifer (2026). Returned identity: deterministic gates + explicit disqualifiers + visible expert rubric declared before execution. This is a local derived ruling, not evidence Rattle uses that framework. |
| code graph | `unmatched`; no `TermResolution` or ontology concept | Current v4 source contract when no published/derived concept matches; not a new live call. Operator ruling requested before formal category claims. The diagram below is only a source-trace hypothesis. |
| proof of work | `unmatched`; no `TermResolution` or ontology concept | Same no-match limitation. Do not equate computational proof-of-work, delivery evidence, theorem checking, and human satisfaction. No formal definition is asserted here; operator ruling requested. |

`onto_anchor("verification", relation_query={to:"conditions of satisfaction",max_hops:2})` returned `no_supported_path`, **zero edges**, one visited node. This is not evidence the relation is false. No ontological implication between these categories is claimed. Diagram arrows below report source-level dependencies or documented procedures, not ontology edges.

### Evidence labels and local source keys

**D** documented author claim; **I** implemented source inspected, not thereby executed; **M** machine result observed in this session; **Inf** agent interpretation; **P** proposed, not implemented; **U** unresolved. A checked proposition is not an assertion that its specification captures the user's intended outcome.

- **Z-service:** `kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs` at the baseline above.
- **Z-model:** `kask/lean/kanban_transitions.lean` at that baseline; paired negative control and `.diag` are unchanged.
- **Z-tests:** `kask/crates/hkask-kata-kanban/src/kanban/service_impl/tests.rs`, baseline plus this uncommitted patch.
- **Z-goal:** `kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md` at baseline, documentation rather than a live host test.
- **W:** [local WoN draft](file:///home/mdz-axolotl/Documents/zk-data/skills/won-escrow-design/2026-12-05/won-micro-nip.md), lines 7–19, 48–61, 139–182; SHA-256 `52858fe88fa5ce2f972ad3b9efce31c89d1e040f3d049325c5726919391ac641`. This local draft calls its event kinds proposed; it is not evidence of a ratified public NIP.
- **L-trust:** [archived Building Trust into Agentic Work](file:///home/mdz-axolotl/Documents/zk-data/fish-papers-study/extracted/building-trust-into-agentic-work.txt), SHA-256 `05b485de29c37470c55ffa1ff93c450a507a800b7e74499fe090d428e13d2a62`; also retrieved as `corpus:zk-ref-open::fine:utf8-6275696c64696e672d74727573742d696e746f2d6167656e7469632d776f726b2e706466:45` (requester terms), run `f6b5bee93e0f62960e372aa078eee888eab54f32bd67022ca2c3160a9e1238e0`. Local extraction line numbers below apply to these exact bytes, not PDF pages.
- **L-ground:** [archived Notes on Architectural Grounding](file:///home/mdz-axolotl/Documents/zk-data/fish-papers-study/extracted/notes-on-architectural-grounding.txt), SHA-256 `0eadabcf77e705c8026aa677a18b5a18ddbb9bce8893abfcc9afa62a2120c018`; lines 6–22 attribute the notes to Ivan Labra and state their thesis. These notes are commentary on other research, not independent proof of that research's claims.

## Source-trace map and module boundaries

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

## Claims, rivals, and discriminators

| Claim | Label / exact evidence | Supporting observation | Rival, falsifier, or limitation |
|---|---|---|---|
| Rattle offers explicit pre/postconditions, not an unconditional promise that “the code works.” | **D**, [GUIDE:86–106][contracts] | `requires` is not runtime checking; `ensures` is conditional on return; totality has scheduling/IO limits. | Rival: a successful build establishes business satisfaction. Falsifier: a checked but weak contract or no-progress execution; [THREAT_MODEL:9–17][guarantees] explicitly permits resource abort. |
| Specification review remains necessary even when proofs check. | **D**, [THREAT_MODEL:3–5][threat-review], [21–29][trusted] | Frontend, definitions, driver, cache/build and machine model remain trusted. | Rival: a proof removes semantic review. Discriminator: compare intended source contract with the lowered statement; [61–67][frontend] reports known frontend bugs. |
| A normal Rattle build is documented as stronger than an incremental or unproved iteration. | **D/I**, [GUIDE:28–33][build-modes], [rules.bzl:214–250][rules-build] | Distinct proved/unproved build branches exist. | We did not run either. A library build alone may still expose a false contract: [THREAT_MODEL:51–57][holes]. |
| A second kernel check is not automatically independent or source-fresh. | **D**, [core-checker:3–7][core-intro], [50–65][core-limits] | Documentation explicitly denies today's-source and whole-project acceptance implications, and discloses shared dependencies. | Rival: two green checkers suffice. Discriminator: request the named theorem and its actual statement, source identity and allowed axioms. No adversarial cache test ran. |
| `task_verify` is an owner receipt, not criterion evaluation. | **I**, Z-service:1393–1455; `types/verification.rs:28–45` | Requires task owner and Review; sets `passed = !evidence.trim().is_empty()`. Stores receipt metadata/reasoning including evidence length, not the raw evidence text. | The doc comment at Z-service:1374 says “against its acceptance criteria”; the implementation explicitly calls criteria informational. Preserve semantics; report the overstatement rather than silently treating it as adjudication. |
| A valid Lean model does not establish Rust–Lean correspondence. | **I/M**, Z-model:32–81, 83–110, 190–213; outcomes below | Model preservation hypotheses are explicit; no Rust semantics occur in those theorem statements. | Rival: matching function names and a green Lean check prove the Rust service. Discriminator: show a source-bound refinement argument; none is supplied by the inspected pair or gate. |

Expectation comparison: the source inspection and passing regression cases support the bounded expectation that documentation/tests suffice; no production guard defect was observed in these cases. They do not eliminate untested defects. A useful surprise is Rattle's explicit warning that a resource-aborting program can satisfy a contract: runtime progress evidence and human adequacy judgment remain distinct from theorem checking. This changes how results should be reported, not the approved implementation scope.

## Candidate transfer catalog — ranked, no adoption decision

These are technical options ranked within the source study, not substitutes for the agreed outcome or authorizations for new work. Their relevance depends on the condition being assessed; a deterministic service test, external observation, expert judgment, or justified combination may be sufficient without a formal model.

| Priority / classification | Problem and mechanism, with Rattle evidence | zed-kask realization and dependencies | Falsifier, risk, validation oracle |
|---|---|---|---|
| 1 **Adapt**: explicit abstraction correspondence | A model can prove the wrong abstraction. Separate executable, mathematical definition, proof and build policy: [example source][example-code], [spec][example-spec], [proof][example-proof], [build][example-build]. | **Now:** correspondence table below and Rust service regressions. **Later proposal only:** stronger Lean refinement if justified. Depends on owner-approved properties and stable source identity; no new DSL. | Falsifier: omitted authority/state behavior is reported as proved. Risk: handwritten table goes stale. Oracle: inspect current Rust/Lean statements and replay boundary tests; not formal equivalence. |
| 2 **Reuse existing mechanism**: negative controls and disclosed axioms | A green checker can be vacuous or overtrusted; Rattle exposes axioms and recheck boundaries, [GUIDE:185–193][axioms], [core-checker:39–63][core-outcome]. | Existing Lean positive/negative corpus, `.diag` sidecars and `check-lean-spec-pins.sh:68–177`; no new checker. Lisp may gate receipt completeness but cannot check Lean mathematics. | Falsifier: bad control passes, fails for unrelated syntax, or an axiom is hidden. Risk: standard Lean axioms mislabeled as axiom-free. Oracle: pinned Lean diagnostics, per-theorem audit and declared negative diagnostic. |
| 3 **Adapt, deferred**: source-bound evidence receipt | Checked bytes can belong to an old world. Rattle carries hashes/reads, [artifact header][artifact-head], and states snapshot limits, [carried:60–69][carried-limit]. | If later authorized, attach source tree/diff, toolchain, command and exact output digests through an existing evidence path. Rust for typed records; bash for existing gates. Jinja2/skills only present the receipt, not authenticate it. Depends on selecting a consumer and the real producer. | Falsifier: source changed but a receipt still claims current coverage. Risk: a self-authored manifest launders provenance. Oracle: deliberately stale-source/mismatched-digest refusal test through the chosen consumer. Not implemented here. |
| 4 **Reject blanket trust; adapt loop**: generation distinct from checking | Proof search can be replaceable while acceptance is bounded: [GUIDE:145–183][proof-loop], [THREAT_MODEL:21–29][trusted]. | Keep skill/Jinja2 proposal generation separate from Rust tests/Lean checker and from native human decisions; Z-goal:3–22. Reuse existing host; do not invent another completion framework. | Falsifier: producer text closes its own requirement, or an AI rubric stands in for deterministic/human authority. Risk: self-review disguised as independence. Oracle: authority-negative tests at the actual host boundary, separately authorized; this pass does not exercise native closure. |

No candidate requires every technology. No efficacy comparison, experiment, automatic acceptance policy, Kani result, or transfer implementation is inferred from this catalog.

## WoN and Labra: what this work meets, and what it does not

**D — local WoN draft:** W:11–19 distinguishes commitment from payment, names independent evaluation, and denies escalation settlement authority. W:139 binds terms and roles; W:157 pins exact delivery commit; W:182 requires per-rubric evidence and separates pinned-AI advice from disqualifier authority. Current **I** types mirror the separation in `kask/crates/hkask-won/src/types.rs:65–106,172–180,238–258,289–318`: methodology/checkability, rubric authority, Condition, Commit, Submission and assessment-bearing RubricResult are different records. `validate.rs:85–110` checks delivery-proof shape; that is not evidence a criterion passed.

**Inf — answer to “does the proposal meet WoN criteria?”:** it meets useful *preconditions for review*: the requested properties and disqualifiers were stated before the test work; the current delivery is identifiable as an uncommitted patch; commands and outcomes are visible; the owner-receipt/assessment/human boundaries are explicit. It is **not a WoN-satisfied delivery**: there is no committed submitted revision, countersigned Condition, independent evaluator's per-rubric result, or human acceptance for this work. None is fabricated or initiated. The five agreed criteria are reviewed below; worker reporting is not their final adjudication.

**D — archived Labra/Leggy Fish position:** L-trust:27–45,65–70 describes expert-mediated procedural trust: commitments before work, encoded judgment and conditional settlement, with deterministic checks, pinned AI judges and named humans kept distinct; adversarially discovered loopholes produce new versions. L-ground:36–78 distinguishes evidence-grounding from truth and explicitly limits decidability claims to deterministic checks, not LLM rubric scoring. This report does not independently establish the papers summarized by those notes.

**Inf — plausible critique, not a statement by Ivan:** “Which definition did the checker actually check; who authorized it; what would invalidate the result; and can a worker pass the words while missing the intent?” Here the concrete loophole is equating `passed=true` with satisfied task criteria. Another is equating a pure preservation theorem with transaction correctness. Our tests narrow selected implementation gaps; neither loophole is closed by renaming a receipt.

**Important disagreement:** L-trust:98–112 advocates removing human review of routine repairs under encoded expert judgment. That is not an instruction to remove the human researcher's seat at this bench. zed-kask's `kask/docs/architecture/core/co-research-environment.md:1–19` places the question, judgment and veto with the human; Z-goal:3–22 separates worker progress, assessment and human decisions. Proposed lesson: automate repeatable evidence collection under declared scope, keep consequential interpretation and standard changes visible to the operator. Actual permission to automate further is the operator's decision, not an implication of a paper.

## Assessing the agreed outcome: meaning, evidence, and judgment

The source basis for this organization is L-trust:27–45,65–80 (commitments, expert-authored checks, distinct authorities and challenge), W:159–182 (per-criterion evidence and assessment), and Z-goal:3–22 (separate worker, machine and human records). This is an application of those sources to this thread, not a claim that ACN and WoN are identical or that their protocol has been initiated.

| Question | Application to this delivery | Evidence and authority boundary |
|---|---|---|
| **Meaning:** what outcome and conditions were agreed? | Preserve `task_verify` as an owner-evidence receipt; document model scope; test persisted bypass/capacity refusals; run and accurately report Lean checks; keep assessment and human acceptance distinct. These are the existing five criteria, not new post-hoc conditions. | The user owns the intended behavior and any change to the requirement. The implementation's nonblank-evidence rule cannot establish that its meaning is satisfactory. |
| **Technical evidence:** what supports each claimed property? | Use Rust regressions for the exercised service/storage behavior and Lean checks for the exact model propositions under their disclosed hypotheses and axioms. Ask about formal correspondence only when relying on a model theorem to support an implementation claim beyond that evidence. | Machine results support the assertions they actually check. A faithful implementation of an inadequate model still misses the intended outcome; a rubric label or evaluator identity is not a substitute for evidence. |
| **Judgment:** is the evidence sufficient, and how can a misleading pass be challenged? | Keep the worker's criterion review below separate from independent assessment and the operator's acceptance. Challenge any inference from owner `passed=true` to satisfied criteria, or from a Lean check to Rust correctness. | No independent evaluator result or human acceptance for this delivery is supplied by this report. Any discovered loophole is surfaced for a future, explicitly authorized revision, not used to silently rewrite the current conditions. |

No payment, countersignature, publication, or new goal record is needed to use these distinctions as a review lens. Conversely, using the lens does not make this work a protocol-complete ACN/WoN transaction.

### Bounded Lean–Rust correspondence — one technical evidence question

| Model element / exact statement | Current Rust counterpart | Scope and omitted behavior |
|---|---|---|
| `Task {id,status,verified}`, `BoardPolicy`, Z-model:32–51 | Task status, `verification.passed`, board Done policy and WIP limit; Z-service:1393–1455 | `verified` abstracts the owner-receipt flag only, not truth, criteria satisfaction, or human acceptance. IDs are `Nat`; production identifiers/storage uniqueness are not proved by this model. |
| `taskMove`, Z-model:57–63; gate preservation theorem:83–104 requires `DoneGateHolds p ts` | Gated ordinary Done move refused, Z-service:1154–1161 | Lean omits task-owner/assignee authority, task existence, configured adjacency/column existence, reserved-name fallback, transactions and errors. It preserves an initially valid gate; it does not establish initial validity or every entry path. |
| `taskVerify`, Z-model:65–81; gate theorem:106–147 requires initially valid gate | Owner + Review validation; nonblank evidence; Done column and capacity guards; receipt and transition, Z-service:1393–1455 | Lean accepts a Boolean input, does not evaluate evidence/criteria, and silently leaves non-Review tasks unchanged where Rust returns an error. False input returns the original list, while Rust records a failed receipt. Successful/no-error behaviors are not identical. |
| Done WIP preservation, Z-model:190–213 | Sibling Done count and row mutation through `mutate_task_scanning`, Z-service:1417–1425,1752–1789 | Lean assumes initial `WipHolds` and **at most one task matching the selected ID**, Z-model:192–194. This is not a theorem for duplicate IDs, concurrent schedules, crash durability, SQLite or source lowering. |
| Negative control and check gate | `kanban_transitions_negative_control.lean:1–30`, `.diag`; `check-lean-spec-pins.sh:68–177` | Rejects the declared buggy preservation attempt, not every implementation bug. The inspected gate checks Lean pins, audit output and negative diagnostics, not Rust–Lean refinement or pair freshness. |

The new tests deliberately exercise what the pure model does not: service errors and stored records. Z-tests:2392–2429 now checks a typed `InvalidTransition`, whole-task equality after refusal, and no receipt. Z-tests:2563–2608 fills Done and verifies typed `WipLimitExceeded {limit:1,current:1}`, preserving both waiting task (including its prior failed receipt) and occupant. Z-tests:2610–2692 uses the pooled file-backed SQLite driver and barrier-started threads: exactly one admission succeeds, the loser reports the typed full-column error, the winner's returned record matches storage, and the loser remains unchanged in Review with no receipt. These are persisted-state reads in the running service, **not process-restart/crash-recovery tests**. One observed schedule is not exhaustive concurrency checking.

## Executed checks and acceptance boundary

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

## Open questions and next smallest probe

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
