---
title: "Skill-Maintenance Audit & Improvement Plan"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-26
version: "1.0.1"
status: "Proposed"
domain: "Skills & composition"
mds_categories: [composition, trust, curation]
---

# Skill-Maintenance Audit & Improvement Plan (2026-12-25)

## 1. Audit Metadata & Deterministic Baseline

- **Date:** 2026-12-25
- **Mode:** Read-only inspection and planning pass (no existing skill, template, Lisp, Lean, or Rust files modified).
- **Ontology anchors (`onto_anchor`, live-verified):** `pko:Procedure` (PKO 2.0.0 — skill process), `cso:technical_debt` (CSO 3.5 — technical debt), `dpv:Verification` / `cso:verification` (DPV 2.3 / CSO 3.5 — verification checks).
- **Reconciled inventory (100% coverage, verified via `lisp_eval`):**
  - **72** installed skills under `.agents/skills/*/SKILL.md` (with 57 companion files; 129 files total).
  - **269** `.j2` templates across **65** template directories under `kask/registry/templates/` (63 skill namespaces + 2 non-skill namespaces: `docproc/` [6 templates] and `experimentation/` [1 template]; 9 skills intentionally own 0 templates).
  - **354** Lisp candidates scanned by `check-skill-lisp-forms.sh` + **12** Lisp candidates in `elicit-rubric/gates.md` scanned by `check-elicit-rubric-gates.sh`.
  - **24** Lean files under `kask/lean/` (**15** positive spec pins + **9** negative controls, under `leanprover/lean4:v4.34.0`).
  - **Supporting Rust modules & crates:** `crates/agent_skills/`, `crates/agent/src/global_skills.rs`, `crates/agent/src/tools/{skill_tool,record_skill_feedback_tool,render_template_tool,lisp_eval_tool,lisp_eval_conformance,lean_check_tool,onto_anchor_tool}.rs`, `kask/crates/{hkask-lisp,hkask-td-probe,hkask-rubric,hkask-research-rubrics,dme-harness}/`.

### Deterministic Validators Run (Phase A)

All 18 shell validators and 4 Rust test suites exited `rc=0`:

| Validator / Suite | Result | Raw Counts / Notes |
|---|---:|---|
| `kask/scripts/check-skill-artifact-hygiene.sh` | `rc=0` | 129 files (57 companions), 0 residue/unreferenced |
| `kask/scripts/check-skill-crate-refs.sh` | `rc=0` | 19 referenced crates checked against 287; 0 dangling |
| `kask/scripts/check-skill-crossrefs.sh` | `rc=0` | All skill↔template/deleted-skill refs resolve |
| `kask/scripts/check-skill-lisp-forms.sh` | `rc=0` | 346 files (72 skills), 354 Lisp candidates, 0 defects; 7 Rust tests passed |
| `kask/scripts/check-template-contracts.sh` | `rc=0` | 269 templates; 0 flagged; 7 skipped (no contract) |
| `kask/scripts/check-rust-skill-examples.sh` | `rc=0` | 7 examples compiled; anchors match |
| `kask/scripts/check-elicit-rubric-gates.sh` | `rc=0` | 11 gate sections, 12 Lisp candidates, 0 defects; 7 Rust tests passed |
| `kask/scripts/check-lean-spec-pins.sh` | `rc=0` | 15 positive pins clean, 9 negative controls failing with declared diagnostics |
| `kask/scripts/audit/check-retired-shipped-status.sh` | `rc=0` | 0 flagged |
| `kask/scripts/audit/skill-corpus-prescreen.sh` | `rc=0` | 72 SKILL.mds (all initial+target); 68 D/P-labelled; 2 new LOW OVERLAP flags (`composition-partner/graph-scaffold.j2` 8%, `mcp-tool-review/findings-artifact.j2` 19%) |
| `kask/scripts/audit/skill-corpus-s9-s10-sweep.sh` | `rc=0` | 72 SKILL.mds; 0 flagged |
| `kask/scripts/audit/skill-corpus-contract-audit.sh` | `rc=0` | 269 templates; 0 flagged; 7 skipped |
| `kask/scripts/audit/skill-corpus-callsite-audit.sh` | `rc=0` | 271 call sites; 0 flagged; 1 accepted; 2 skipped |
| `kask/scripts/audit/skill-review-anchors.sh` | `rc=0` | 36 `onto_anchor`→derived citations; 0 dangling |
| `kask/scripts/audit/skill-review-doc-cites.sh` | `rc=0` | 34 in-tree doc citations; 0 missing |
| `kask/scripts/audit/skill-review-edges.sh` | `rc=0` | 243 lines of skill dependency edges |
| `kask/scripts/audit/skill-review-loop-anatomy.sh` | `rc=0` | 72 skills scanned; 24 leads triaged manually below |
| `kask/scripts/audit/skill-review-s14-leads.sh` | `rc=0` | 12 leads across 3 templates triaged manually below |
| `cargo test -p agent_skills -p hkask-lisp` | `rc=0` | 242 passed, 0 failed (127 + 82 + 26 + 7) |
| `cargo test -p agent --lib render_template_tool` | `rc=0` | 76 passed, 0 failed |
| `cargo test -p agent --lib lisp_eval` | `rc=0` | 67 passed, 0 failed, **1 ignored** (audited below) |

- **Not run / coverage limits:** Live LLM end-to-end executions of individual skills, `cargo test` for `hkask-td-probe`/`dme-harness`/`hkask-rubric`/`hkask-research-rubrics`, and `render_template` live invocation over every copyable JSON example were `not run` (read-only static audit). Five highest-severity findings were directly spot-checked against source files after subagent collection.

---

## 2. Cross-Cutting Improvement Themes

### Theme A — Reference-Model Alignment & Lean Pin Linkage
1. **Standardize `## Reference models` heading across the 27 skills missing it:** Almost all 27 already cite real references (under `## Grounding`, `## Ontological anchors`, `## Theoretical Foundation`, or inline intro prose), but inconsistent headings defeat automated auditing and obscure whether a skill is anchored or house-rule.
2. **Link existing Lean spec pins to their owning skills (5 uncited pins):** Only 4 skills cite `.lean` files (`direct-model-edit`, `tech-debt-audit`, `lean-prover`, `verification-compression`). Meanwhile, 5 existing pins are uncited by the skills whose invariants they prove:
   - `kask/lean/experimentation_invariants.lean` → `hypothesis-testing` (also fix its stale `Proposed -> Running` seal transition vs `hkask-experimentation/src/store.rs:868-872`)
   - `kask/lean/event_tree_marginalization.lean` → `scenario-planning`
   - `kask/lean/audit_scoring_invariants.lean` → `superforecasting` & `scenario-planning`
   - `kask/lean/kanban_transitions.lean` → `kanban-task-management` & `gemba-walk`
   - `kask/lean/embed_to_adapter.lean` → `direct-model-edit`
3. **Close the `native_decide` CI gate bypass (`kask/scripts/check-lean-spec-pins.sh:135, 153`):** Pinned Lean 4.34.0 emits `compiled._native.native_decide.ax_1_1` rather than `Lean.ofReduceBool`. The CI script only blocks `Lean.ofReduceBool`, silently admitting `native_decide` as an axiom disclosure. Also add domain-specific negative controls for the 6 positive pins that currently lack one (`audit_scoring_invariants`, `event_tree_marginalization`, `linguistic_continuation_*`, `truncation_guard_d83`, `repetition_guard_spec`).

### Theme B — Deterministic vs. Probabilistic (D/P) Routing Balance
1. **Fix confirmed S14 leaks (model-typed arithmetic/counts):**
   - `scenario-planning/scenario-quality-gate.j2:46-78`: LLM sums weighted sub-criteria (`0.40/0.30/0.15/0.15`) instead of emitting raw sub-scores for `SP-2`.
   - `adhd-mode/pre-send-gate.j2:10-18`: 8 model-extracted counts (`sidebar_count`, etc.) feeding Form G — emit matched-item arrays and compute `length` in Lisp.
   - `skill-bundler` (`SB-1`), `skill-discovery` (`SD-1`, `SD-2`), `product-manager` (`PMB-1`, `PMB-2`), and `onto-anchor` (`OA-2`) consume model-tallied scalar counts/booleans instead of raw template output arrays.
2. **Pin every inline Lisp gate with `lisp-receipts`:** `kanban-task-management` (`BD-1`, `BD-CONVERGE`), `self-improvement` (4 forms), `therapy` (5 forms), `grounding-verify` (4 forms), `superforecasting` (3 forms), `metacognition` (Step 2 normalization), `eqm` (helpers), `falsifiability` (verdict/composite), and `mcda` (helpers) have inline Lisp forms lacking `lisp-receipts`, leaving them unpinned by `check-skill-lisp-forms.sh`.
3. **Standardize S13 loop anatomy placement:** Most of the 24 `skill-review-loop-anatomy.sh` leads were scanner false negatives caused by bounds living in H3 subheadings, `## Constraints`, or Lisp forms rather than `## Initial and target condition` (or `Initial:`/`Target:` instead of `Initial condition:`/`Target condition:` in `eureka-cycle`, `mcp-tool-review`, `program-manager`). Genuine S13 gaps exist in `listening`, `speaking`, `wardley-mapper` (`WM-2` has no Act/re-entry rule), and `superforecasting` (unbounded inner stage-5 repair).
4. **Prevent over-engineering & contract bypasses:** Pure deterministic JSON-passthrough `.j2` templates (`composition-partner/graph-scaffold.j2`, `mcp-tool-review/findings-artifact.j2`) and unused templates (`docproc/consolidate-chunks.j2`, `refactor-architecture/refactoring-catalog.j2`, `region-routing/decomp-execute.j2`) add friction without catching faults. Conversely, `verification-compression/SKILL.md:306, 367` bypasses `render_template` via raw `read_file`.

### Theme C — Technical Debt & Simplification Perspective (`tech-debt-audit` + `code-simplifier`)
1. **Trim mega-skills (>500 lines) by separating process from reference/runbooks:** Top bloat targets are `grounding-verify` (1,086L), `build-corpus-pipeline` (989L), `elicit-rubric` (897L + 1,703L companions), `code-simplifier` (772L + 6 companions, including a 180L bespoke technique-refresh engine), `create-skill` (643L), `verification-compression` (628L), `idiomatic-rust` (594L, 100L inline bash+jq), `upstream-rebase` (580L, 160L runbook), and `gpui-bench` (541L, 305L API/xctrace manual).
2. **Eliminate verbatim duplication:**
   - Duplicate `## Regression case` prose tables repeating machine-executed `lisp-receipts` (`doc-update`, `eureka-cycle`, `experimental-design`, `falsifiability`, `grounding-verify`, `hypothesis-framer`, `improv`, `lean-prover`, `metacognition`, `tdd`, `wardley-mapper`).
   - Duplicate copyable JSON context blocks repeated in both `## Instructions` and `## Registry Templates` (`experimental-design`, `hypothesis-testing`, `prompt-enhance`).
   - Duplicate `coaching-q1..q5` boilerplate in `kata-improvement` (5 templates → 1 parameterized template) and 4 thin `si-exec-scaffold-*` variants in `self-improvement`.
   - Duplicate `RUBRIC-ELICIT-1` between `elicit-rubric/SKILL.md:169-198` and `gates.md:21-50` (silent drift risk).
   - Multi-thousand-character single-line Lisp forms (`adhd-mode`, `code-review`, `coding-guidelines`, `diataxis-diagram`, `essentialist`, `eureka-cycle`, `experimental-design`, `gemba-walk`, `idiomatic-rust`, `metacognition`) should be pretty-printed for diffability.
3. **Retire hardcoded `~/Documents/zk-data/...` paths & stale scratch receipts:** Found in `bug-hunt`, `build-corpus-pipeline`, `coding-guidelines`, `diataxis-diagram`, `direct-model-edit`, `falsifiability`, `hypothesis-framer`, `lean-prover`, `mcp-tool-review`, `tdd`, `wardley-mapper`, and `zk-ref-open-sync` — violates `.rules` local-settings resolution.

---

## 3. Skill-Supporting Rust Modules & Lean Infrastructure Audit

| Component (`file:line`) | Severity / Category | Finding & Proposed Fix (Invariant Preserved) |
|---|---|---|
| `kask/scripts/check-lean-spec-pins.sh:135, 153` | **Critical / Bug** | Only rejects `Lean.ofReduceBool`, missing Lean 4.34.0's `compiled._native.native_decide`. Block `*native_decide*` alongside `Lean.ofReduceBool`. |
| `crates/agent/src/global_skills.rs:221, 342-364, 381` | **High / Bug** | `mentions_skills_dir` only matches `(.agents\|agents)/skills`, missing D28 `~/.local/share/zed-kask/skills` on remote projects. Match D28 `zed-kask/skills` and update unit test. |
| `crates/agent_skills/agent_skills.rs:188-225` | **High / Bug** | `Skill::to_proto`/`from_proto` drops `dependencies`, `core`, and `audience` (hardcoding `core: false`, empty `dependencies`). Serialize these fields across proto so remote core skills keep protection and dependency checks. |
| `crates/agent/src/tools/render_template_tool.rs:820` | **High / Bug** | `required_fields` validation uses `context.get(name)?.as_object()?`, silently skipping checks on non-object values. Return an explicit contract type error instead. |
| `crates/agent/src/tools/lisp_eval_tool.rs:149-154` | **Medium / Bug** | `deserialize_form_field_opt` rejects explicit `"form": null` when `form_path` is set. Allow JSON `null` → `None`. |
| `crates/agent/src/tools/skill_tool.rs:86-91, 200-245` | **Medium / Debt** | `SkillToolInput.task` instructs the model to copy the full user request on every `skill` call (wasting output tokens), yet `SkillTool::run` never reads it. Delete `task` or wire it into telemetry/envelope (preserve `render_skill_envelope` wire parity). |
| `crates/agent_skills/build.rs:237-469` | **Medium / Bug+Debt** | Checks `description.len() <= 1024` (**bytes**) vs runtime `chars().count()` (`agent_skills.rs:636`) and hand-parses YAML instead of `serde_yaml_ng`. Switch `build.rs` to `serde_yaml_ng` + char count. |
| `crates/agent/src/tools/lisp_eval_conformance.rs:335-348` | **Medium / Smell** | The 1 `#[ignore]` test (removed after 2026-12-25; file now ends at `:348`) hardcoded `.../skill-audit/2026-09-28/steps` and returned `Ok` with `SKIPPED:` when absent; the fixture test at `:335-348` covers the logic. |
| `crates/agent/src/tools/lisp_eval_tool.rs:45-46, 56-61, 387-415` | **Low / Smell** | Duplicate 1048576-byte doc sentence; omits `ascii-name-ok` builtin (`hkask_lisp.rs:1122`); passes `&[]` worktree roots while `render_template_tool.rs:577` error claims project worktrees are admitted. |
| `crates/agent/src/tools/render_template_tool.rs:728-748, 780` | **Low / Debt** | `read_template_file` collapses I/O errors into `"Template not found"`; uses deprecated `serde_yaml` instead of `serde_yaml_ng`. |
| `crates/agent/src/tools/record_skill_feedback_tool.rs:55-57, 90-95` | **Low / Smell** | Mutating tool declares `ToolKind::Fetch` and omits `canonical_skill_name` normalization. |
| `crates/agent/src/tools/onto_anchor_tool.rs:173-179` | **Low / Smell** | Silent `unwrap_or_else(\|_\| "null".into())` on serialization failure (contrast `lean_check_tool.rs:64`). |
| `crates/agent_skills/agent_skills.rs:1058-1064` | **Low / Smell** | Doc comment says `"algedonic-review"` is a reserved migration alias, not a retired payload name, yet line `1064` still lists it in `RETIRED_SKILL_NAMES`. |
| `kask/crates/hkask-td-probe/src/{lib.rs:113-129, churn.rs:31,186-196, ratchets.rs:18-50}` | **Medium / Bug** | Silently swallows `WalkDir`/`read_to_string` errors; `is_ignored_path` misses nested `target/`/`.lake/`; git rename `--numstat` paths (`{old => new}`) never join `ast_files`; conflates absent vs unreadable baseline files. |
| `kask/crates/hkask-research-rubrics/` (deleted in `575316a22c`; audit-baseline finding) | **Low / Debt+Bug (historical)** | Clean layered boundary with `hkask-rubric` (not duplicative), but had **zero workspace consumers** at the audit baseline (deletion/optional-feature candidate; preserve signed benchmark separation from `hkask-rubric::compute_decision`). The audit also identified empty-JSONL `NaN` division and non-finite weight / blank axis guards. |
| `kask/crates/dme-harness/src/{main.rs:22-25,45-74, gate.rs:23-24,148-152}` | **Low / Debt** | Stale comment claiming gates live outside crate; hand-rolled CLI parser silently ignores unknown flags (switch to `clap`); duplicates `MAX_STEPS` instead of `hkask_lisp::MAX_STEPS`; `CARGO_MANIFEST_DIR` default breaks outside build tree. |
| `kask/lean/{experimentation_invariants.lean:6,47-51, audit_scoring_invariants.lean:5, event_tree_marginalization.lean:9,13}` | **Medium / Alignment** | `experimentation_invariants.lean` models `sealExp` as `.proposed -> .running` (stale vs `store.rs:868-872` where `register_variant` transitions `Proposed -> Running`); drifted Rust line citations in `audit_scoring_invariants.lean` and `event_tree_marginalization.lean`. |

---

## 4. Per-Skill Improvement Entries (100% Coverage — 72 Skills + 2 Non-Skill Template Namespaces)

### Batch 1 (Skills 1–15: `adhd-mode` – `direct-model-edit`)

1. **`adhd-mode`** (`322L`, 3 templates)
   - **D/P Routing [Medium]:** `pre-send-gate.j2:10-18` (8 S14 leads) and `ADHD-1` (`SKILL.md:64`) use model-extracted counts (`sidebar_count`, `empty_hedge_count`, etc.). Emit matched-item arrays and compute `length` in Lisp.
   - **Alignment / Debt [Low]:** No `## Reference models` heading (house rules disclosed at `SKILL.md:230`); `turn-shape.j2:27-49` hardcodes `coding-guidelines` sections; Form G (`SKILL.md:135`) is a >2,000-char single line (pretty-print, preserving exact gate).

2. **`ardia-mastery`** (`212L`, 0 templates)
   - **Bug [Medium]:** `SKILL.md:96` instructs using `browser_profiles`, which is not in the named `ardia` MCP surface (`SKILL.md:31-32`: `browser_act`, `browser_repl`). Guard behind `list_mcp_tools` or replace with CLI `ardia` command.
   - **Alignment / D/P [Low]:** Rename `## Reference` (`SKILL.md:9`) → `## Reference models`. `NO-CHECK-SIGNAL` is a scanner miss (prose checks exist at `SKILL.md:117-123`; bound = 1 retry at `:47, 124`).

3. **`bug-hunt`** (`184L`, 4 templates)
   - **Bug [High]:** Schema mismatch between `bug-hunt-oracle.j2:143` (emits `location` as object `{file, function, line_approx}`) and `BH-2` (`SKILL.md:168`, which only checks `is_null` or `string= ""`), allowing empty location objects to pass.
   - **Smell / Debt [Low]:** Hardcoded `~/Documents/zk-data/skills/bug-hunt/...` (`SKILL.md:101, 118, 166`; `bug-hunt-report.j2:171`); stale `{# Phase 5 — REPORT #}` (`bug-hunt-report.j2:27`); `control flow` in `bug-hunt-charter.j2:70` absent from 8-category table (`:135-144`) and `BH-1`.

4. **`build-corpus-pipeline`** (`989L`, 0 templates)
   - **Debt / Simplification [High]:** 989-line runbook bloat duplicating `kask/docs/reference/mcp-servers/corpus.md` (OCR breaker history `:306`, calibration capsule `:357-391`, Stage 11 installer `:840-928`). Extract reference tables to `kask/docs/` (preserve stage gates `BCP-1`/`BCP-Stage10`).
   - **Bug / Smell [Medium]:** Hardcoded `~/Documents/zk-data/` (`SKILL.md:214-215`); `SKILL.md:797-802` instructs manually deleting Lisp clauses from `BCP-Stage10` instead of passing boolean branch flags in `env`.
   - **Alignment [Low]:** Rename `## Anchors and contract` (`:50`) → `## Reference models`; resolve or explicitly tag `Chen et al., 2024` (`:348`) and `Zhou et al., 2026` (`:388`). `NO-BOUND` is a scanner miss (3 no-progress attempts halt at `:48, 128, 834`).

5. **`co-composition`** (`466L`, 3 templates)
   - **Bug [High]:** **Privacy gate bypass (`CC-4`, `SKILL.md:124-127, 162-169, 303-325`):** `CC-4` checks raw unescaped `private_blocks` against JSON-serialized `rendered_context`; any private block containing a newline (`\n`) or quote (`"`) is JSON-escaped in `rendered_context` and evades `string-contains`. Check unescaped field values or normalize escaping consistently, and add multiline/quoted negative receipts.
   - **Alignment [Low]:** Motif (2026) (`SKILL.md:56`) lacks URL/DOI.

6. **`code-review`** (`316L`, 7 templates)
   - **D/P Routing / Smell [Low]:** S14 residual in `code-review-scope.j2:15` (still declares `size_class: string` output although `CR-0` computes it at `SKILL.md:75, 104`); `prior_review`/`predictions` (`code-review-scope.j2:8, 10`) declared non-nullable despite first-pass absence.
   - **Debt [Low]:** Trim repetitive Registry Templates descriptions (`SKILL.md:271-278`); pretty-print single-line `CR-2` (`SKILL.md:223`).

7. **`code-simplifier`** (`772L`, 5 templates, 6 companions)
   - **Debt / Simplification [High]:** Step 8 (`SKILL.md:410-590`, ~180L) + `technique-refresh.j2` + `references/techniques.json` (331L) builds a bespoke technique-refresh engine duplicating `listening` + `skill-maintenance`. Consolidate/extract (preserve provenance, license, and local-evidence adoption gate). Note `CSD-3` already requires `max_steps: 150000` (`:565`).

8. **`coding-guidelines`** (`188L`, 3 templates, 2 companions)
   - **Bug [High]:** `SKILL.md:44, 48, 96-126` defines `CG-1` and `CG-2` Lisp blocks with receipts, yet **never names `lisp_eval`** anywhere in `SKILL.md` (violates S7).
   - **Smell / Debt [Low]:** Hardcoded `~/Documents/zk-data/...` (`SKILL.md:57`); pretty-print single-line `CG-2` (`:117`). (`guidelines-verify.j2` S14 lead and `anti-patterns.j2` partial include both triaged benign.)

9. **`composition-partner`** (`485L`, 4 templates)
   - **Bug [Medium]:** `CP-3` receipt `null-sources` (`SKILL.md:415`) uses invalid `"kind": "ask"`, failing on `kind` before testing `sources: null`. Copyable context (`SKILL.md:109-121`) mixes fields across `nudge.j2`/`options.j2`/`partner.j2` that individual templates do not declare.
   - **Debt / Simplification [Medium]:** `graph-scaffold.j2` (`LOW OVERLAP 8%`) is a 1-line pure Jinja JSON serializer tagged `[inference]` duplicating `composition-graph-build` (`:218`). Deletion-test candidate (preserve valid `version: 1` JSON scaffolding). (`NO-BOUND` reflects intentional author-driven loop with 12-round stall checkpoint at `:135-139, 440-445`.)

10. **`create-skill`** (`643L`, 2 templates)
    - **Bug / Smell [Low]:** Duplicate anti-trigger section (`Do NOT use for:` at `:104-106` + `## When NOT to Use` at `:194-199`); stale regression prose at `:595` claiming `CS-translate` returns `true` (returns `{"ok": true, ...}`).
    - **Debt / Alignment [Medium]:** 105 lines of verbose teaching-pattern examples (`:427-531`) bloat the process surface — condense while preserving artifact contract and 4 Lisp gates. Add `## Reference models` heading.

11. **`data-systems-correctness`** (`500L`, 4 templates)
    - **Status:** `no issues observed in checked scope` (exemplary reference models, `DS-1`..`DS-3` gates, and Jinja count rendering).

12. **`deep-module`** (`173L`, 3 templates)
    - **Bug [High]:** Copyable context (`SKILL.md:130`) passes `string`, `array`, `string` for `domain_requirements`, `dependency_interfaces`, `constraint_classification`, whereas `deep-module-design.j2:6-8` requires `object` for all three (`render_template` rejects the example).
    - **D/P Routing / Smell [Medium]:** S14 residual in `deep-module-delete.j2:12, 15` (model outputs `recommendation`/`recommendation_force` even though `DM-1` computes both at `SKILL.md:72`). Enforce the 5-iteration bound (`:15, 155`) in the convergence Lisp form (`:145`). Add `## Reference models` heading; fix `Shallow/ Very Shallow` spacing typo (`deep-module-assess.j2:1`, `SKILL.md:115`).

13. **`diagnose`** (`186L`, 4 templates)
    - **Smell [Low]:** IEEE-754 float drift in `step-7-convergence` (`SKILL.md:144` receipt expects `1.0000000000000002` while prose `:139, 172` says `1.0`). Switch weights to integer `25/15/20/15/10` over `85`.

14. **`diataxis-diagram`** (`307L`, 6 templates)
    - **Smell / Debt [Medium]:** 4 exact duplicate `DD-2` receipt pairs (`SKILL.md:105-112`); hardcoded `~/Documents/zk-data/...` paths (`:120, 278`); >2,000-char single-line blocks (`:44, 46, 59`); 19-type list duplicated across `SKILL.md` and `extract.j2`/`generate.j2`. Add `## Reference models` heading.

15. **`direct-model-edit`** (`373L`, 4 templates, 13 companions)
    - **Alignment / Debt [Medium]:** Add `## Reference models` heading (consolidating `:9-13, 198, 303, 321`) and cite `kask/lean/embed_to_adapter.lean` alongside `dme_gates.lean`. Move 8 dated `2026-12-16` point-in-time assessments out of `references/` or clearly separate durable references from dated evidence; break up >2,000-char constraint walls (`:306, 320`).
    - **Smell [Medium]:** Hardcoded `~/Documents/zk-data/...` paths (`:129, 354, 365`) contradicting `:319`.

### Batch 2 (Skills 16–30: `doc-update` – `idiomatic-rust`)

16. **`doc-update`** (`269L`, 1 template)
    - **Bug [Medium]:** `curator_report_skill_use_issue` instruction (`SKILL.md:239-240`) omits required `failure_origin` and `step_ordinal` fields.
    - **Debt / Alignment [Low]:** Rename `## Ontological anchors` (`:14`) → `## Reference models`; remove duplicate `D/P labelling` block (`:176-182`) and prose receipt duplication (`:225-235`); strengthen Phase 6 convergence (`:209`) from caller-typed booleans to raw counts.

17. **`elicit-rubric`** (`897L`, 5 templates, 6 companions)
    - **Bug / Debt [High]:** `RUBRIC-ELICIT-1` is copy-pasted verbatim in both `SKILL.md:169-198` and `gates.md:21-50` while `check-elicit-rubric-gates.sh` only tests `gates.md` (silent drift risk). `## Constraints` (`:801-897`) repeats the same rules 2–3 times (~45L deletion candidate, preserving all non-compensatory/activation rules).
    - **Smell / Alignment [Low]:** `SKILL.md:75-76` omits `execution.j2` and `wording-screen.j2` from the renderer note; add `## Reference models` pointer to `references.md`; state the 3-pass / 2-round bound inside `## Initial and target condition` (`:80-98`).

18. **`eqm`** (`267L`, 5 templates)
    - **Smell / D/P [Low]:** Grammar typo at `SKILL.md:12` (`Aggregate ... validates ... emits`); add `lisp-receipts` to the 7-line Brier/Pearson helpers (`:84-92`) and trim prose regression (`:241-252`); add `## Reference models` heading and state the 8-iteration bound in `## Initial and target condition` (`:20-23`). (`predictive-markers.j2` triaged as intentional shared macro partial.)

19. **`essentialist`** (`87L`, 1 template, 1 companion)
    - **Smell / Debt [Low]:** Pretty-print >2,000-char single-line `ESS-1` (`:49`, preserving `ess-1-receipts.jsonl`); note case-sensitive negator substring fragility (`"not "`, `"simplify"`/`"Simplify"`); state the 3-retry / 3-round bound inside `## Initial and target condition` (`:20`).

20. **`eureka-cycle`** (`445L`, 3 templates)
    - **Bug / Smell [Medium]:** `SKILL.md:51-54` writes `- **Initial:**`/`- **Target:**` instead of `- **Initial condition:**`/`- **Target condition:**` (causing `init=no`); copyable context (`:338`) shows string placeholder for numeric `cycle_mean_brier`.
    - **Debt [Low]:** Pretty-print single-line `EUR-1` (`:278`); trim prose receipt restatement (`:407-423`, keeping T0 seam findings).

21. **`experimental-design`** (`501L`, 4 templates)
    - **Bug / Smell [Medium]:** Case mismatch between prose `ED-2I` (`:372, 390`) and receipts `ED-2i` (`:381-387`); `RUBRIC-VERDICT-1` and `RUBRIC-LEAK-1` (`:471-493`) are buried inside `## Constraints` and missing from `## Step types` (`:61-73`).
    - **Debt [Medium]:** Deduplicate the 4 copyable JSON context blocks repeated verbatim in Steps 1/2/3/6 and `## Registry Templates` (`:444-466`); pretty-print `ED-UNIT`/`ED-CX`; trim Step 7 prose receipt summary (`:425-429`).

22. **`falsifiability`** (`224L`, 5 templates)
    - **Debt / Smell [Medium]:** 27 `FAL-2` receipt lines (`:70-96`) contain ~13 verbatim duplicate cases — deduplicate and trim `## Regression case` table (`:160-175`); add `lisp-receipts` to verdict-score (`:102`) and composite (`:104`); remove stale scratch path (`:158`); add blank line before `## Composition` (`:180`); harden `FAL-1` (`:44`) with `(boundary-ok "" ...)`.

23. **`gemba-walk`** (`384L`, 0 templates)
    - **Alignment / Debt [Low]:** Cite `kask/lean/kanban_transitions.lean` (Done-gate invariant); move the 1-retry bound (`:19`) into `Target condition` (`:18`); pretty-print single-line `ALG-3`/`ALG-2` (`:95, 219`); fix comment wording at `:221` (`has_activity` boolean vs `kind 'comment'`); consider extracting the 110L shared `## Skill-change evidence contract` (`:265-374`) if `gemba-walk` grows further.

24. **`gpui-bench`** (`541L`, 0 templates)
    - **Bug [High]:** `GPB-1` and `GPB-2` (`:509-531`) are defined only inside `## Regression case` and never referenced from `## Local PDCA` (`:54-59`) or `## Step types` (`:44-51`) — executing agents will miss both gates! Also bash-only `<<<` here-string inside a POSIX `sh` fence (`:80-86`).
    - **Debt / Alignment [High]:** Move 305L of API/counter reference & macOS `xctrace` recipes (`:148-427`) to a companion `references/` file (preserve isolation, 5-min timeout, work-conservation rules, and `GPB-1`/`GPB-2`); promote Georges et al. (2007) into a top-level `## Reference models` section; replace hardcoded `bench_context.rs:864` (`:286`) with symbol name.

25. **`gradient-hunter`** (`215L`, 6 templates)
    - **Bug [Medium]:** Contradiction: `SKILL.md:25` says "seven surface ontologies" while `:148, 169, 215` say "eight". `GH-2` (`:98`) checks `(> (length active_goal) 0)` without `boundary-ok`, admitting `"   "`.
    - **Debt [Low]:** Trim repetitive taxonomy prose from Registry Templates cells (`:166-171`).

26. **`grill-me`** (`187L`, 2 templates)
    - **Alignment / Smell [Low]:** Give Initial/Target conditions a dedicated `## Initial and target condition` heading (currently bold text inside `## Reference model` at `:13`). (`0 lisp_eval` / `NO-CHECK-SIGNAL` triaged intentional: uses 4 Rust-tested `jq -ce` filters.)

27. **`grounding-verify`** (`1,086L`, 4 templates, 2 scripts)
    - **Bug [Critical]:** **`GV-1` (`SKILL.md:853`) swaps W and N counts** (`(= warnings_count w_count) (= data_notes_count n_count)`) against `kask/scripts/grounding-verify-error-log-ids.sh:30-34` and `SKILL.md:848-849, 854` (`data_notes = W`, `warnings = N`). Whenever `w_count != n_count`, valid script output falsely fails `GV-1`! Fix `GV-1` and add an asymmetric `w_count != n_count` receipt.
    - **Bug [Medium]:** `curator_report_skill_use_issue` (`:1080-1081`) omits required `failure_origin` and `step_ordinal`; `:740` cites Step 1 item 4 instead of item 5 (`:263-268`).
    - **Debt / Simplification [High]:** Largest skill in repo (1,086L). Trim ~55L of redundant `## Constraints` restatements (`:986-1086`), trim prose receipt duplication (`:888-890`), add `lisp-receipts` to the 4 unpinned inline Lisp forms (`:347, 351, 601, 737`), add `## Reference models` heading (`:9`), and consider factoring gates into `gates.md` (preserving all 12+ gates and no-verified-label invariant).

28. **`hypothesis-framer`** (`112L`, 3 templates, 1 companion)
    - **Smell / Debt [Low]:** `HF-3` (`:51`) lacks `boundary-ok` on `non_inferiority_margin`; trim `## Regression case` (`:82-101`) duplicating `hf-3-receipts.jsonl` and remove stale scratch path (`:84`).

29. **`hypothesis-testing`** (`311L`, 4 templates, 3 companions)
    - **Alignment [Medium]:** Add `## Reference models` heading citing `kask/docs/research/experimentation-reference-model.md` and `kask/lean/experimentation_invariants.lean`.
    - **Debt / Smell [Low]:** Deduplicate 3 copyable JSON context blocks repeated in Steps 3/4/6 and `## Registry Templates` (`:264-286`); clarify `:129` vs `:180` on linked verification goals vs optional prospective forecasts.

30. **`idiomatic-rust`** (`594L`, 3 templates, 1 companion)
    - **Debt / Simplification [Medium]:** Extract the 100L inline bash capture script + `compiler-facts.jq` (`:184-217, 247-312`) into `kask/scripts/` so agents invoke a versioned script instead of copy-pasting; pretty-print single-line `IR-2` (`:354`); add top-level `## Reference models` heading; replace hardcoded line citations (`:64-73`) with symbol names.

### Batch 3 (Skills 31–45: `improv` – `product-manager`)

31. **`improv`** (`200L`, 6 templates)
    - **Bug [Medium]:** `IMP-2` (`SKILL.md:96`) calls `(string-contains (car ws) reply)` without checking `(>= (length reply) (length (car ws)))`, causing a tool error on short replies (acknowledged at `:147`). Guard length before `string-contains`.
    - **Debt [Low]:** Drop redundant prose override list (`:65`, already handled by `IMP-1`) and compress `:150-161` prose regression into `IMP-3` `lisp-receipts`.

32. **`kanban-task-management`** (`418L`, 10 templates)
    - **Alignment / D/P [Medium]:** Cite `kask/lean/kanban_transitions.lean` (pins Done-gate and WIP preservation); add missing `lisp-receipts` blocks to `BD-1` (`:148`) and `BD-CONVERGE` (`:195`); strengthen `BD-1` from model-extracted booleans to raw objects.
    - **Debt [Medium]:** Move Phase 2A/2B/S3 runtime implementation narration (`:122-131`, line 130 >2,000 chars) to `kask/docs/`; consider folding `configure-spawn.j2` (47L) into `configure-delegation.j2` (preserve native `spawn_agent` vs `kanban_task_spawn` routing).

33. **`kask-seam-audit`** (`466L`, 10 templates, 7 companions)
    - **Bug [Medium]:** `SKILL.md:92, 266, 438` state **"six gate forms"** while defining **seven** (`KSA-3` at `:418-434` is also omitted from `## D/P labelling` `:59-60` and `## Regression case` `:438-448`). (`adjudicate.j2:39` `is IS` triaged intentional.)
    - **Alignment / Debt [Low]:** Add `## Reference models` heading (currently `## Ontological anchors` `:38`); trim verbose copyable JSON blocks (`:173-262`) duplicating `[inference]` contracts.

34. **`kata-improvement`** (`215L`, 11 templates)
    - **Debt / Simplification [Medium]:** Highest template count in repo (11): `coaching-q1-target.j2` through `coaching-q5-learn.j2` share identical 4-field contracts and boilerplate. Parameterize into one `coaching-assess.j2` driven by `question_number` (1–5) while preserving fixed D question text and `KI-2` passing vocabulary.
    - **Smell [Low]:** Pluralize `## Reference model` (`:12`); avoid unquoted bash `$(( $(date +%s) / 86400 ))` in `SKILL.md:37` (conflicts with `.rules` terminal-substitution discipline).

35. **`lean-prover`** (`234L`, 3 templates)
    - **Smell / Debt [Medium]:** 6 duplicate `LP-1` receipt rows (`SKILL.md:120-133`); duplicate prose regression table (`:204-218`); stale scratch path (`:219`); add `## Reference models` heading; mention `lean_check` in `lean-prover-refute.j2:55`.

36. **`listening`** (`180L`, 4 templates, 6 companions)
    - **D/P Routing [High]:** Confirmed `NO-CHECK-SIGNAL NO-BOUND`: `SKILL.md` has 0 `lisp_eval`, 0 `lisp-receipts`, no numeric session bound (`:139` says only "session budget"), and no Check→Act retry/stop loop for failed source profiles.
    - **Debt / Alignment [High]:** 4 templates (`listen-*.j2`) and `WL-1`/`WL-C` Lisp gates are hidden inside the 705L companion `profiles/offline-chat.md` (4× larger than `SKILL.md`), with no `## Registry Templates` or `## Reference models` section in `SKILL.md`. Surface templates/gates in `SKILL.md` or split `offline-chat` cleanly (preserve read-only guarantee and `session-archive.schema.json`).
    - **Smell [Low]:** Leftover task IDs `(t14)`/`(t12)` (`:93, 95`); unquoted `"$RUN/..."` shell var (`:61-62`).

37. **`logic`** (`543L`, 5 templates)
    - **Smell / Debt [Medium]:** Stale deferral note at `SKILL.md:521` (`mode deferred` for Mandelbrot) contradicts `:75, 483` (`patterns` built 2026-12-01). Remove the 4 dynamical-systems citations (`:521-524`) now owned by `patterns`; consider moving 73-line cubic fixpoint `LOG-4` (`:342-414`, requires `max_steps: 2000000`) to a companion `.lisp` loaded via `form_path` (preserve `check-skill-lisp-forms.sh` coverage).

38. **`mcda`** (`188L`, 2 templates)
    - **D/P Routing / Smell [Low]:** `## Deterministic helpers` (`:28-43`) has no `lisp-receipts` block — replace prose regression (`:155-163`) with a `lisp-receipts` block; fix trailing newline in frontmatter `description` (`:3-4`).

39. **`mcp-tool-review`** (`347L`, 1 template, 8 companions)
    - **Bug [Medium]:** `F22` prose (`:221-222`) says failure returns `"findings_not_accepted"`, while the Lisp form (`:227-229`) and receipts (`:235-238`) return boolean `false`. `SKILL.md:44-47` uses `Initial:`/`Target:` instead of `Initial condition:`/`Target condition:` (`init=no`).
    - **Debt / Simplification [Medium]:** `findings-artifact.j2` (`LOW OVERLAP 19%`) is a 14-line pure JSON passthrough duplicating `instruments/serialize-artifact.jq:1-15` (deletion candidate → replace with JSON Schema; preserve artifact key order and `check-mcp-review-citations.sh`). Break up >2,000-char single-line war-story paragraphs (`:134, 243, 287`); remove stale scratch path (`:345`).

40. **`metacognition`** (`213L`, 7 templates)
    - **D/P Routing / Debt [Medium]:** Step 2 structured normalization form (`:79`, >2,000-char single line) has **no `lisp-receipts` block** — add receipts and delete prose duplicate (`:204-213`). Trim or split 241L `inquiry-engine.j2` (preserve `MC-1` 3-request ceiling and `unmeasured` status).

41. **`onto-anchor`** (`354L`, 0 templates)
    - **Debt / D/P [Medium]:** Heavy 3–4× repetition of `match_type`, `validation.status`, and null-resolution across `:87-164, 178-207, 211-256, 298-310` — fold `## Where the pattern is implemented` (`:166-208`) into a 6-line pointer table and remove hardcoded line ranges (`:312-314`). Upgrade `OA-2` (`:339-340`) to read `resolution.status` directly from `results` instead of model-supplied scalar `deprecated_used_without_replacement`.

42. **`patterns`** (`404L`, 2 templates)
    - **Typo / Smell [Low]:** `SKILL.md:280` spells `"suspectibility"` instead of `"susceptibility"`; retire duplicated stale-server workaround (`:75-80, 97-100`) once binary is past 2026-12-01.

43. **`pragmatic-cybernetics`** (`161L`, 3 templates)
    - **Bug [Medium]:** `cybernetics-analyze-loop.j2:73` mentions property value `"broken"`, which is **not** a valid enum value in any of the 5 output fields (`:60-64`). Align with `SKILL.md:51`. (`NO-BOUND` is a phrasing false positive; add `Bound: max 1 re-run` at `:110`.)

44. **`pragmatic-semantics`** (`226L`, 4 templates)
    - **Bug [High]:** Malformed JSON example in `semantics-classify-statement.j2:109` (missing closing quote on `"reasoning"` before `}`). Internal contradiction: `semantics-classify-statement.j2:55-60` lists GOLEM/ML-Schema/OMC as `±0.00`, contradicting `SKILL.md:52-53` and `:151` (`+0.05` `domain_anchored`). Delete redundant modifier table (`:51-61`) so `PS-1` is the sole authority.

45. **`product-manager`** (`239L`, 1 template)
    - **D/P Routing / Alignment [Medium]:** `PMB-1` (`:173-174`) and `PMB-2` (`:183-184`) take model-supplied scalar `missing_count`/`criteria_count` instead of computing `(length missing_fields)`/`(length acceptance_criteria)` over `intake-brief.j2`'s raw arrays. Add `## Reference models` heading with publication years/anchors for Cagan/Product School. (`NO-BOUND` is a phrasing false positive; 2-round bound exists at `:62, 171, 173`.)

### Batch 4 (Skills 46–60: `production-readiness` – `structured-extraction`)

46. **`production-readiness`** (`531L`, 5 templates)
    - **Debt [Medium]:** Collapse 3× repeated `code-simplifier` disposition rules (`:185-194, 262-271, 433-443, 527-530`, `verify.j2:106-117`) into one canonical clause; consider hoisting `PR-4` (`:272-321`) to share with `program-manager`'s canonical removal contract.

47. **`program-manager`** (`121L`, 0 templates)
    - **Alignment / D/P [Medium]:** Rename `## Authority and reference models` (`:17`) → `## Reference models` and `## Loop contract` (`:23`) → `## Initial and target condition` (fixes `init=no target=no`), and surface the 2-round verification bound (`:107`) there. Add or cross-link a `lisp_eval` gate (e.g., `PR-4`) for the canonical JSON `removal` evidence contract (`:47-99`).

48. **`prompt-enhance`** (`276L`, 3 templates, 1 companion)
    - **Alignment / Debt [Low]:** Add `## Reference models` heading for Liu et al. (2026) (`:9, 37-57`); deduplicate verbatim `enhance-verify` copyable JSON block (`:100` vs `:273`).

49. **`provider-audit`** (`220L`, 3 templates)
    - **Bug [High]:** Schema ID mismatch: `findings.j2:27, 43` and `SKILL.md:208` use finding `id: "PA-01"` with `check: "B1"`, while `PA-4` (`:149-153`) matches check IDs (`"B1"`, `"B3"`) directly against `findings.routed.blocking[].id`, falsely flagging `"B1"` as `blocking_unrouted`. Align `PA-4` to match `.check` (or align `findings.j2` IDs). Surface `(define max-reentries 2)` in `## Initial and target condition` (`:31-35`).

50. **`refactor-architecture`** (`296L`, 7 templates)
    - **Bug / Debt [Medium]:** `refactoring-catalog.j2` (`:213, 229`) is never invoked in `## Instructions` (wire in or delete); duplicate step `7.` in `ra-verify` (`:184` and `:205`); identical duplicate `RA-2` receipts (`:195-196`).

51. **`region-routing`** (`422L`, 3 templates)
    - **Bug [High]:** `RR-4` (`:299, 305-307`) emits `health: "degraded"` on corrupted history (`duplicate_iterations`, `invalid_status`, `malformed_history_entry`), yet Step 5b.8 (`:231`) only stops on `"unhealthy"` (silently continuing on corrupted state), while unused `decomp-execute.j2:64` contradicts `RR-4` by calling invalid state `"Unhealthy"`.
    - **Debt / Alignment [Medium]:** Delete dead helper `(define region-planned ...)` in `RR-2` (`:321`); delete unused `decomp-execute.j2` (74L, duplicates Step 5b); add `## Reference models` heading (`:15, 20, 40`).

52. **`scenario-planning`** (`397L`, 5 templates)
    - **D/P Routing [High]:** Confirmed S14 violation in `scenario-quality-gate.j2:46-78`: LLM sums weighted sub-criteria (`0.40/0.30/0.15/0.15`, etc.) into scalar `divergence_score`/`consistency_score`/`coverage_score`. Emit raw sub-criterion scores and compute weighted sums in `SP-2`.
    - **Bug / Alignment [Medium]:** Stale step ref `(step 8)` in `scenario-quality-gate.j2:1` (actually Step 11); key mismatch (`"check"` in `scenario-quality-gate.j2:83, 97` vs `"criterion"` in `SP-2` receipts `:145-153`); stale constraint at `SKILL.md:384` ("Only `scenario_score` writes the journal") contradicting `scenario_declare` (`:251`) and `scenario_project_update` (`:171`); cite `kask/lean/event_tree_marginalization.lean` and `kask/lean/audit_scoring_invariants.lean`.

53. **`security-audit`** (`511L`, 4 templates)
    - **Debt / Smell [Low]:** Extract 60L threat-model/defense-layer catalogs (`:43-102`) into a referenced companion doc to trim size; refresh dated `2026-10-24` / `2026-11-04` gate-red note (`:55`).

54. **`self-improvement`** (`425L`, 10 templates)
    - **Bug [High]:** `si-evaluate-improvement.j2:55` retains a stale pre-2026-10-29 note ("Until a replacement executor is named, no harness reports exist"), directly contradicting `SKILL.md:137-146` (live `spawn_agent` executor).
    - **D/P Routing / Debt [Medium]:** Add missing `lisp-receipts` to 4 inline Lisp forms (`:206, 347, 359, 366`); add `## Reference models` heading; state numeric bounds (`10`/`5`) in digits at `:22`; evaluate consolidating the 4 thin `si-exec-scaffold-{prompt,memory,tool,full}.j2` variants (preserve `SI-1` routing and `theta` refusal).

55. **`skill-bundler`** (`110L`, 1 template)
    - **D/P Routing / Alignment [Medium]:** `SB-1` (`:50-58`) takes pre-counted integers (`single_skill_insights_count`, `errored_in_insights_count`) instead of raw `bundler-merge.j2` arrays (S14 smell). Promote initial/target (`:27`) and Dietterich reference model (`:71`) to standard top-level headings.

56. **`skill-discovery`** (`347L`, 3 templates)
    - **Bug [High]:** `skill-discovery-route.j2:108` outputs `"boost_applied": {"applied": false, "reason": "..."}` without `"skills": []`, causing `SD-0` (`:72, 84, 109`) to return `boost_inconsistent` when `applied: true`.
    - **D/P Routing / Debt [Medium]:** Remove duplicated LLM-side composite/coverage formulas in `skill-discovery-route.j2:63-81` (contradicted by `:137`); upgrade `SD-1`/`SD-2` (`:211, 237`) from pre-counted integers to raw arrays (or fold `SD-1` into `SD-0`); add explicit `Act` label at `:222` (`NO-ACT`); update stale "Headless compliance / No visual UI" criterion in `skill-discovery-evaluate.j2:56` against Zed-Kask's GPUI panels.

57. **`skill-maintenance`** (`469L`, 7 templates)
    - **Bug / Alignment [Medium]:** `skill-maintenance-audit.j2:51` weakens mandatory `SM-3` (`SKILL.md:273`) to `"use lisp_eval when available"` and omits Step 0 prediction reconciliation (`:261, 286`) and `SM-LV-1` (`:263-272`). Fix 6-space indentation typo on `- **T1**:` (`SKILL.md:192`, nesting it under `S15`).
    - **Debt [Low]:** Trim restated `SKILL.md` prose from `skill-maintenance-{validate,audit,optimize}.j2` so `SKILL.md` remains single source of truth (preserve `[inference]` I/O contracts).

58. **`speaking`** (`167L`, 0 templates)
    - **Alignment / D/P [Medium]:** Add `## Reference models` and `## Initial and target condition` headings (`:10-25`); state explicit Check (`jsonschema` + native tool receipt) and Act (1 attempt per destination, stop on denial/invalid schema) to close `NO-CHECK-SIGNAL NO-BOUND`; rename `## Regression corpus` (`:153`) → `## Regression case`.

59. **`story-craft`** (`390L`, 4 templates)
    - **Bug [High]:** `ellipsis-audit.j2:30` cites forbidden `slop_scan.py` instead of `slop_scan.sh` (`SKILL.md:99, 224` and `.rules` no-Python rule); `ellipsis-audit.j2:36` mislabels raw unnumbered `{{ episode_text }}` as `(Line-Numbered)`. Fix leading space at `SKILL.md:139`.

60. **`structured-extraction`** (`161L`, 3 templates)
    - **Alignment / Debt [Low]:** Promote inline reference models (`:93`) to a top-level `## Reference models` heading; consider batching `SE-1` (`:54`) over the full `entities` array instead of one `entity_text` per call.

### Batch 5 (Skills 61–72: `superforecasting` – `zk-ref-open-sync` + 2 Non-Skill Template Namespaces)

61. **`superforecasting`** (`439L`, 9 templates)
    - **Bug / D/P [Medium]:** Pre-declaration scoring coupling: `SKILL.md:185` runs `forecast-quality-gate` before `scenario_declare` (`receipt: null`), while `forecast-quality-gate.j2:84, 91` scores Record Completeness criterion 4 (`weight 0.20`) as `0` without `admission_receipt`, squeezing criteria 1–3 to ≥0.75 before declaration is allowed. Add missing `lisp-receipts` to stage-2 (`:104, 106`) and stage-5 (`:147`) Lisp forms; add a retry bound to inner stage-5 repair (`:149`).
    - **Alignment / Debt [Low]:** Cite `kask/lean/audit_scoring_invariants.lean`; fold tiny 2-field `stage_7_record.j2` into `stage_6_calibration.j2` (preserve caller-owned `Record assembly` jq); replace hardcoded `hkask_mcp_scenarios.rs:1353` (`:307`) with symbol name.

62. **`system-maintenance`** (`139L`, 0 templates)
    - **Debt / Smell [Low]:** Move 4 dated machine-incident stories (`:128-134`) to `~/system-maintenance/README.md` keeping one-line rules; trim prose `SYM-1` duplication (`:138`); promote `### Convergence` (`:95`) to H2 to clear `NO-BOUND` false positive.

63. **`task-breakdown`** (`190L`, 4 templates)
    - **Bug [High]:** Scope contradiction: `task-breakdown-decompose.j2:112` lists `estimated_scope — XS/S/M/L/XL`, contradicting `SKILL.md:54-55, 188` ("no XL"). `task-breakdown-plan.j2:8` declares required input `task: string` that is **never interpolated** in the template body (`:15-114`).
    - **Alignment / Smell [Low]:** Add `## Reference models` heading; promote `### Convergence loop` (`:136`) to H2; generalize `hkask-*` examples in `plan.j2:73-75`/`decompose.j2:87-89`.

64. **`tdd`** (`248L`, 2 templates)
    - **Smell / Debt [Low]:** Deduplicate 4 exact duplicate `TDD-1` receipts (`:80-98`) and delete redundant prose table (`:211-227`) + stale scratch path (`:211`); replace hardcoded `"seam_confirmed": "yes"` in `tdd-cycle.j2:69` with `"yes|no"`.

65. **`tech-debt-audit`** (`185L`, 3 templates)
    - **Smell [Low]:** `SKILL.md:26` cites Li et al.'s "10-type TD taxonomy", while `td-diagnose.j2:40, 62` enumerates 9 types (reconcile or disclose subset). (`td_governance_invariants.lean` verified aligned with `TD-1` across all 48 cases.)

66. **`therapy`** (`428L`, 3 templates)
    - **Bug [Critical]:** **Multiple direct template-vs-SKILL contradictions:**
      - `classify.j2:85` instructs `Condense: memory_insert a single high-confidence summary, then forget the originals`, directly violating `SKILL.md:219, 301, 416` (must use `memory_update` on one surviving row).
      - `classify.j2:59` says `Reset to floor ... memory_update to 0.5`, contradicting `SKILL.md:212, 419` (`0.3` is the deletion floor; `0.5` is no-op).
      - `scan.j2:15` says "five categories", lists six, and omits category `g` (`curator_citation_staleness_sweep`, `SKILL.md:154`).
      - `classify.j2:110` omits `system_defect` strategy; `report.j2:92` counts `approved_proposals` instead of `successful_executions` (contradicting `SKILL.md:366`).
    - **Debt / D/P [Medium]:** Delete ~120L of duplicated category checklists between `SKILL.md:118-228` and `scan.j2`/`classify.j2`; add `lisp-receipts` to the 5 unpinned inline Lisp forms (`:174, 264, 307, 321, 331`); rename `## Grounding` (`:72`) → `## Reference models`.

67. **`transcript-reel`** (`286L`, 0 templates)
    - **Smell / Debt [Low]:** Broken step numbering (Phase 1 has `1.` `:44`, Phase 2 jumps to `3.` `:159` — step `2.` missing); trim ~25L of dated 2026-11-02 pricing/incident lore (`:90-155`) and hardcoded `$0.002/min` / model slug (`:97, 122`).

68. **`upstream-rebase`** (`579L`, 5 templates)
    - **Bug [Medium]:** Gate ID collision: Step 0 labels operator checkpoint `UR-3` (`:117`), colliding with Lisp verification gate `UR-3` (`:287`). Strategy vocabulary split between `UR-1`/`UR-3` (`git-merge | mapped-reapplication`) and `decide.j2:106` (`take-upstream | surgical | full-reapplication`). Missing `| tojson` on object/array interpolations in `map.j2:23`, `decide.j2:28-29`, `execute.j2:22-23`, `document.j2:38-41`, `reflect.j2:25, 28`.
    - **Debt [High]:** Move 160L of merge/rebase runbook (`:419-579`) and test-fallout triage (`:327-349`) to `kask/docs/reference/upstream-rebase-process.md` (preserve Steps 0–9 and `UR-1`–`UR-3`).

69. **`verification-compression`** (`628L`, 3 templates, 2 companions)
    - **Bug [High]:** `SKILL.md:306` and `:367` instruct `read_file` on `elimination.j2` and `experiment.j2` instead of `render_template`, bypassing `[inference]` contract validation!
    - **Debt / Simplification [High]:** Consolidate 4 overlapping post-checker `lisp_eval` calls (`VC-preservation`, `VC-context-samples`, `VC-2`, `VC-deltas`, `:407-470`) into one post-checker gate or into `check-verification-compression-receipt.sh` (~100L reduction; preserve non-compensable preservation and cold/warm separation). Rename `## Grounding` (`:21`) → `## Reference models`.

70. **`wardley-mapper`** (`156L`, 4 templates)
    - **Bug / D/P [Medium]:** Confirmed `NO-ACT`: `WM-2` (`:74-92`) defines no Act/re-entry rule on `pass: false`, and `:154` cites a nonexistent `## Convergence` section. `synthesize-recommendations.j2:28` interpolates `previous_map` without `| tojson`.
    - **Debt / Smell [Low]:** Delete redundant `WM-2` prose table (`:126-140`) and stale scratch path; rename failing receipt labels `pass-4..pass-10` (`:81-90`).

71. **`writing-style`** (`327L`, 2 templates)
    - **D/P / Smell [Medium]:** Mode 2 (`:189`) and Mode 3 (`:207`) require `db_path` without explaining how to resolve it; state the 1-retry bound (`:259, 274`) directly inside Mode 2 (`:195-198`) and Mode 3 (`:200-241`); replace hardcoded line numbers (`:159, 219`) with symbol names; mention `WS-1`/`WS-1F`/`WS-2` in `## Regression case` (`:294-308`).

72. **`zk-ref-open-sync`** (`476L`, 2 templates)
    - **Smell / Debt [Medium]:** Add `numberp` type guards to `ZRS-1` (`:355`); read dated run paths (`:67-69, 123-125, 217, 225-226, 379`) and public bundle key (`:288`) from `bundle.json`/settings; trim ~90L of duplicated JSON schemas (`:147-191, 390-433`); rename `## Ontological anchors` (`:36`) → `## Reference models`.

#### Non-Skill Template Namespaces

- **`kask/registry/templates/docproc/` (6 templates — server-rendered `minijinja` population):**
  - `adjudicate-passages.j2`, `extract-hmems.j2`, `ocr-extract.j2`, `tag-passages-batch.j2`, and `rag-answer.j2` (`hkask-mcp-corpus/src/tools/storage.rs:277` — lead falsified; clean up stale inline-fallback comment at `storage.rs:270`) are **active**. (`ocr-extract.j2` and `tag-passages-batch.j2` intentionally omit `[inference]`.)
  - **`docproc/consolidate-chunks.j2` [Medium / Debt]:** **Confirmed true orphan** (0 code/skill callers; mentioned only in a comment at `adjudicate-passages.j2:7`). **Delete** and update `adjudicate-passages.j2:7` (verify `corpus_sweep_tests.rs` passes).
- **`kask/registry/templates/experimentation/` (`experiment-protocol.j2`):**
  - **Active shared resource** used by `self-improvement/SKILL.md:203` and `skill-maintenance/SKILL.md:311`.
  - **Bug / Alignment [High]:** Drifted behind `hkask-mcp-experimentation` (`D86`, 2026-12-09): omits `disqualifier` rubric kind, pinned `authority`, `continues_experiment_id`, `fitness_record.kind` (`admission | confirmation`), `declared_assumptions`, `experiment_dispatch`, and `rubric_outcomes` (`experiment-protocol.j2:41-45`). Update to match live MCP schema.

---

## 5. Prioritized Implementation Sequence

All material `SKILL.md` / template process changes require **Gemba walk** proposal-card review (`skill-maintenance` → `gemba-walk`) before editing; pure code/script bug fixes follow normal TDD + code-review workflow.

### P0 — Critical & High Correctness / Safety Bugs (Immediate)
1. **Close Lean `native_decide` CI bypass** (`kask/scripts/check-lean-spec-pins.sh:135, 153`) + add selftest case.
2. **Fix `grounding-verify` `GV-1` W/N swap** (`SKILL.md:853`) + add asymmetric receipt.
3. **Fix `therapy` template contradictions** (`classify.j2:59, 85, 110`, `scan.j2:15`, `report.j2:92`).
4. **Fix `co-composition` `CC-4` JSON-escaping privacy bypass** (`SKILL.md:124-127, 162-169, 303-325`).
5. **Fix Rust skill-runtime bugs:** `global_skills.rs:342-364` (D28 remote path), `agent_skills.rs:188-225` (proto drops `core`/`dependencies`), `render_template_tool.rs:820` (`required_fields` non-object bypass), `lisp_eval_tool.rs:149-154` (`form: null`).
6. **Fix high-impact skill/template contract bugs:** `story-craft/ellipsis-audit.j2:30` (`slop_scan.py`), `deep-module/SKILL.md:130` (context type mismatch), `bug-hunt/SKILL.md:168` (`BH-2` object location), `provider-audit/SKILL.md:149-153` (`PA-4` ID mismatch), `pragmatic-semantics/semantics-classify-statement.j2:55-60, 109` (broken JSON + modifier contradiction), `verification-compression/SKILL.md:306, 367` (`read_file` contract bypass), `gpui-bench/SKILL.md:507-531` (unreachable `GPB-1`/`GPB-2`), `coding-guidelines/SKILL.md:44-126` (missing `lisp_eval` tool name), `skill-discovery-route.j2:108` (`boost_applied.skills`), `self-improvement/si-evaluate-improvement.j2:55` (stale no-executor note), `region-routing/SKILL.md:231` (`RR-4` `degraded` gap), `task-breakdown-decompose.j2:112` / `plan.j2:8`, `experimentation/experiment-protocol.j2:41-45` (`D86` drift).

### P1 — D/P Routing Tightening & Lean Pin Alignment (Next Sprint, Gemba-Walk Gated)
1. **Fix S14 leaks:** `scenario-planning/scenario-quality-gate.j2:46-78` (weighted sub-scores → `SP-2`), `adhd-mode/pre-send-gate.j2:10-18` (counts → arrays), `skill-bundler` (`SB-1`), `skill-discovery` (`SD-1`/`SD-2`), `product-manager` (`PMB-1`/`PMB-2`), `onto-anchor` (`OA-2`).
2. **Pin all unreceipted Lisp gates** (`kanban-task-management`, `self-improvement`, `therapy`, `grounding-verify`, `superforecasting`, `metacognition`, `eqm`, `falsifiability`, `mcda`) and fix `listening`, `speaking`, `wardley-mapper` (`WM-2` Act), and `superforecasting` (stage-5 inner bound) S13 gaps.
3. **Update `kask/lean/experimentation_invariants.lean`** to match `hkask-experimentation/src/store.rs`, add missing negative controls for the 6 unpaired pins, and cite existing Lean pins in `hypothesis-testing`, `scenario-planning`, `superforecasting`, `kanban-task-management`, `gemba-walk`, and `direct-model-edit`.
4. **Fix `hkask-td-probe`** fail-visible errors, nested ignore paths, and git rename numstat parsing.

### P2 — Technical Debt, Simplification & Hygiene (Planned Batches, Gemba-Walk Gated)
1. **Delete verified dead surfaces:** `docproc/consolidate-chunks.j2`, `region-routing/decomp-execute.j2`, `refactor-architecture/refactoring-catalog.j2` (or wire in), `composition-partner/graph-scaffold.j2`, `mcp-tool-review/findings-artifact.j2`, stale `#[ignore]` test in `lisp_eval_conformance.rs` (since removed; `:335-348` retains the fixture test), and evaluate `SkillToolInput.task` + `hkask-research-rubrics` under operator ruling.
2. **De-bloat mega-skills (>500L):** `grounding-verify`, `build-corpus-pipeline`, `elicit-rubric` (deduplicate `RUBRIC-ELICIT-1` & `Constraints`), `code-simplifier` (Step 8 technique-refresh), `verification-compression` (merge post-checker gates), `upstream-rebase` (move 160L runbook), `gpui-bench` (move 305L manual), `idiomatic-rust` (move inline bash+jq to `kask/scripts/`), `kata-improvement` (5 coaching templates → 1).
3. **Corpus-wide hygiene sweep:** Standardize `## Reference models` across 27 skills, standardize `## Initial and target condition` + explicit bounds for scanner parity, replace hardcoded `~/Documents/zk-data/...` paths with `{artifacts_dir}`, deduplicate `lisp-receipts` & redundant `## Regression case` tables, pretty-print >2,000-char single-line Lisp forms, and migrate `agent_skills/build.rs` + `render_template_tool.rs` to `serde_yaml_ng`.
