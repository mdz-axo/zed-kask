---
name: doc-update
description: Realign the kask/docs tree with the current code. Full recomposition per docs-set (ground → compare → recompose → verify) under the <80-file condensation cap (working target 70), with role-based triage, file:line citation discipline, and the corpus-tool decision point. Use when code changes have drifted docs, when adding a new crate/server to the documented surface, or on a scheduled docs refresh.
audience: platform
---

# doc-update

Realign `kask/docs/` with the code it documents. Documentation drift is not
cosmetic: a stale doc is active misinformation — agents read comments and docs
as ground truth and will follow them over user instructions. This skill exists
to make every documented claim verifiable against the current tree.

## Reference models and ontological anchors

- **Diataxis** (Procida) — the quadrant taxonomy (Tutorial / How-to /
  Reference / Explanation) that organizes the per-crate doc sets. A doc's
  quadrant determines its recomposition standard.
- **Minimalism** (Carroll, *The Nurnberg Funnel*) — fewer, task-oriented
  documents beat comprehensive ones. Anchors the condensation cap: the tree
  holds fewer than 80 files (working target 70); leaf docs without a formal role are folded
  or deleted, never left to rot.
- **PKO** (Procedural Knowledge Ontology) — this skill IS a procedure with
  specification/execution separation: the SKILL.md is the spec, the phases
  below are the execution.
- **Evidence-grounded documentation** — every factual claim cites `file:line`
  in the current tree; advertised invariants point to their enforcement line
  or say "not yet enforced". A claim without a resolvable citation is
  fabricated until proven otherwise.

- **Writing Excellence** (Hopper, Lovelace, Schriver, Gentle — `DOCUMENTATION_STANDARDS.md` Appendix A; `kask/registry/styles/gentle-lovelace/corpus.yaml`) — every recomposed document must pass **≥ 3 of 4** perspective tests (Accessibility, Precision, 30-second Findability, Agent-Correctness) under an independent decoupled examiner (`examiner != respondent`, `grill-me` discipline).
- **Bounded PDCA** (Rother, *Toyota Kata* — `kata-improvement` `KI-3`, `derived:pdca_cycle`) — task-level Check is decoupled from Do and bounded to at most 3 cycles per pass; skill evaluation remains separate in post-completion `metacognition` + `skill-maintenance`.

## Initial and target condition

- **Initial condition:** the current `kask/docs/` inventory and count, governing documentation specs, the code surfaces each selected docs-set describes, and the existing claims/links/citations to classify.
- **Target condition:** the tree remains below 80 files, every fold/delete names a successor, and the script-emitted Phase 6 receipt (`env_path`) satisfies `scripts_run == scripts_required`, `scripts_skipped == 0`, `scripts_failed == 0`, `scope_files_total > 0`, `scope_files_accounted == scope_files_total`, `diataxis_files_accounted == diataxis_files_total`, `stale_diagrams == 0`, `broken_links == 0`, `deleted_surface_hits == 0`, `unlisted_readme_files == 0`, and `exemplar_ok == true` (verified by a decoupled examiner given the verbatim user request and Phase 0 scope list). Any skipped script or unaccounted scope file fails closed (`unverified`/`partial`, never `target_attained`). Multi-slice passes bind `KI-3` `target_attained` to a frozen `kanban_goal_create` goal rather than a single slice.

## When to Use

- Code changed and the docs describing it may have drifted (renames, deleted
  surfaces, new crates/servers, count changes).
- A new crate, MCP server, widget, or skill was added and needs documentation.
- A scheduled refresh, or the operator reports a doc contradicting the code.
- After an upstream rebase that moved D-seam files.

## When NOT to Use

- Writing a brand-new design doc or plan (that is authoring, not realignment).
- Fixing a single typo or link — do it directly; don't invoke the full loop.
- Code review of documentation-adjacent comments (use code-review).

## Governing specs (read before editing)

1. `kask/docs/architecture/DOCUMENTATION_STANDARDS.md` — frontmatter,
   Mermaid-First, DIAGRAM_ALIGNMENT, lifecycle, the <80 cap with 70 working
   target (§3), verification checklist (§10).
2. `kask/docs/architecture/core/MDS.md` — the surviving-crate list
   (Composition Root). A doc naming a crate not in that table, or a deleted
   surface, is stale by definition.
3. `kask/docs/README.md` — the portal: its rows must reflect
   the current tree.

## D/P labelling

Triage (the role-based keep/condense/delete decisions), recomposition, and
source selection are P — judgment, critiqued by the file:line citation gates
and the operator. The mechanical gates are D: link and citation resolution
against the current tree, the document-count reconciliation against the cap,
and the convergence check (`lisp_eval` over the gate results — a gate that did
not run is reported, never counted as passed). A recomposed doc whose
citations were not re-checked is unverified recomposition.

## Instructions

### Phase 0 — Condensation triage & scope binding (before any recomposition)

0. **Multi-slice scope governance.** If the user's request spans more than one docs-set (for example, a full `kask/docs/` refresh covering `diataxis/`, `diagrams/`, `reference/`, and `architecture/`), anchor the verbatim request as an immutable goal with `kanban_goal_create` (`GOAL_INTERFACE.md`) and track each docs-set as a task via `kanban-task-management`. Never narrow the user's requested scope to a small subset and declare `target_attained` on that slice; bind `KI-3` `target_attained` to the full goal. Freeze the requested scope list (`find kask/docs -type f | sort`, or the requested subtree) before editing.
1. Count the tree: `find kask/docs -type f | wc -l`. The cap is **< 80**
   (all files, not only Markdown; working target 70 — operator ruling
   2026-12-01).
   If the realignment would add documents, the triage must first make room.
2. Classify every candidate artifact by role:
   - **CORE** — referenced from a governing spec (README, INDEX,
     DOCUMENTATION_STANDARDS, MDS) or mechanically consumed (CI hooks,
     registries). Keep.
   - **FOLD** — content worth keeping whose file lacks a formal role. Merge
     into its natural successor (spec absorbs explanation; reference absorbs
     how-to; consolidated diagram file absorbs per-diagram files). Delete the
     source after folding.
   - **DELETE** — stale plans, implemented designs (successor = the code or
     skill that implemented them), point-in-time audits, docs referencing
     deleted surfaces, docs duplicating diataxis/reference coverage.
3. Render the triage output shapes: call `render_template` with template ref
   `doc-update/triage` (the template lives in
   `kask/registry/templates/doc-update/triage.j2` — templates are registry
   resources, NOT files next to SKILL.md). FOLD rows name their successor doc.
4. Never fold without a successor named. Git history is the content
   archive. Verify the Phase 0 triage cap and successor completeness in `lisp_eval` (`DU-1`) before starting Phase 1:
   - form: `(and (numberp count_before) (numberp count_after) (numberp deleted_or_folded) (numberp successorless_folds) (>= count_before 0) (>= count_after 0) (>= deleted_or_folded 0) (>= successorless_folds 0) (< count_after 80) (= successorless_folds 0) (= count_after (- count_before deleted_or_folded)))`
   - env: `{"count_before": <int>, "count_after": <int>, "deleted_or_folded": <int>, "successorless_folds": <int>}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"DU-1","case":"pass","env":{"count_before":78,"count_after":75,"deleted_or_folded":3,"successorless_folds":0},"expected":true}
     {"gate":"DU-1","case":"over-cap","env":{"count_before":88,"count_after":85,"deleted_or_folded":3,"successorless_folds":0},"expected":false}
     {"gate":"DU-1","case":"successorless-fold","env":{"count_before":78,"count_after":75,"deleted_or_folded":3,"successorless_folds":1},"expected":false}
     {"gate":"DU-1","case":"negative-count-after","env":{"count_before":0,"count_after":-1,"deleted_or_folded":1,"successorless_folds":0},"expected":false}
     ```

### Phase 1 — Ground (per docs-set, one pass each)

1. Identify the crate(s) the docs-set documents. Extract the actual public
   surface: modules, tools, types, constants, invariants. Use `grep` /
   `find_path` / `read_file`; read the lib root and key modules.
2. **Corpus-tool decision point.** State the choice per pass:
   - **Direct reading** (default) — crates under ~10K LOC or with a handful
     of modules. Grounding by grep + targeted reads is faster and the
     citations are exact.
   - **Corpus pipeline** (`corpus_convert` → `corpus_chunk` → `corpus_embed`
     → `corpus_tag_chunks` → `corpus_query`) — only when a pass exceeds what
     direct reading can ground reliably (very large crates, cross-cutting
     questions over many files). If used, still re-verify every citation
     against the raw file before writing it — the pipeline finds evidence,
     it does not certify line numbers.
3. Prefer authoritative counts over greps: a pinning test
   (`tool_surface_is_exactly_N_registered_tools`) or a build-script-generated
   list beats an attribute grep. When only a grep is available, state the
   method in the doc.

### Phase 2 — Compare

1. Read the existing docs. Classify every factual claim:
   - **current** — verified against code this pass.
   - **stale** — was true, no longer is (renames, moved lines, changed
     behavior, count drift).
   - **fabricated** — never true or unverifiable (phantom types, tests that
     don't exist, aspirational behavior written as current).
2. Hunt specifically for: deleted surfaces presented as current; counts
   (crates, servers, tools, skills) that drifted; `file:line` refs that no
   longer resolve; links to deleted docs; advertised invariants with no
   enforcement line.

### Phase 3 — Recompose

1. Rewrite the artifact so every factual claim cites `file:line` in the
   current tree. IS ≠ OUGHT: never document aspirational behavior as
   current; mark it "not yet enforced" or delete it.
2. Advertised invariants point to their enforcement line (the test, the
   gate, the check). If none exists, the doc says "not yet enforced".
3. Preserve the Diataxis quadrant purpose of each file and its YAML
   frontmatter; update `last_updated` to the edit date. Apply Writing
   Excellence (`DOCUMENTATION_STANDARDS.md` Appendix A): ≤35-word active
   sentences, third-person voice in specs, scannable headings, and a top
   30-second navigation table on substantial documents.
4. When behavior changed, every doc describing the old behavior is updated
   in the same pass — a stale doc is worse than no doc.
5. **Protect mechanically-parsed prose invariants.** Some policy sentences
   are parsed literally by `kask/scripts/check-*.sh` (for example,
   `capped at **fewer than N files**` in `DOCUMENTATION_STANDARDS.md` §3 is
   parsed by `check-docs-count-gate.sh`, and `Document count is N` in
   `kask/docs/README.md` is checked against the live count). Never reword a
   script-parsed sentence without updating its owning script in the same
   pass, and always re-run all Phase 6 scripts after any prose polish.

### Phase 3.5 — Decoupled Writing Excellence & Scope Check (`>= 3 of 4`)

Mechanical scripts verify syntax, counts, and link existence, not semantic
accuracy, scope completeness, or human readability. After recomposing a
cohort of documents:

1. Spawn an independent examiner via `spawn_agent` (`report_contract: true`,
   `examiner != respondent` per `grill-me` and `derived:pdca_cycle`) passing:
   - the **verbatim user request**,
   - `git diff --stat kask/docs` and the full diff of edited files, and
   - the Phase 0 `find` scope list (never only the agent's diff or reasoning).
2. Instruct the examiner to:
   - check **scope completeness first** against the verbatim user request (any untouched required subtree such as `diataxis/` or `diagrams/` is an automatic `FAIL`, and the examiner must spot-check a sample of untouched in-scope files claimed current against live code);
   - grade each recomposed doc against the four Appendix A tests (Grace Hopper Accessibility, Ada Lovelace Precision, Karen Schriver 30-second Findability, Anne Gentle Agent-Correctness), IS/OUGHT separation (`pragmatic-semantics`), and expository cohesion (`co-composition`), returning concrete `file:line` defects with a falsifier for every failing dimension.
3. `exemplar_passed` is `true` only when scope completeness holds and every
   recomposed doc in the pass scores **≥ 3 of 4** with zero blocking
   code-to-doc contradictions. If a separate examiner cannot be spawned,
   record `exemplar_passed: false` (self-checks never satisfy this gate).

### Phase 4 — Diagrams

1. Every Mermaid diagram is verified against current structure before it
   is committed: node names exist, counts match, flows match the code path.
2. Each diagram carries a `DIAGRAM_ALIGNMENT` metadata block (unique id,
   `verified_date`, `verified_against` citing code files, `status`). Run
   `kask/scripts/check-diagram-git-churn.sh` to detect every diagram whose
   cited code paths have commits after `verified_date` or whose cited paths
   no longer exist; re-verify each flagged diagram against live code before
   bumping `verified_date`.
3. If a diagram's subject was deleted, drop it and note the deletion in the
   registry (`kask/docs/DIAGRAMS_INDEX.md`).
4. When a recomposed doc needs a diagram that does not yet exist, or an
   existing one must be regenerated because its structure changed, run the
   `diataxis-diagram` skill on the code it describes (it classifies the
   type, extracts from source, and scores against the doc's Diataxis
   quadrant) — do not hand-draw it here. For quantity flows use
   `diataxis-diagram`'s sankey type. Then apply steps 1–2 to its output before it is committed.

### Phase 5 — Reconcile

1. Update `diataxis/INDEX.md` (or `kask/docs/README.md` Diataxis map) counts
   and links to match the tree.
2. Update the `kask/docs/README.md` portal rows and verify **portal
   coverage**: every active file under `kask/docs/` (except `README.md`
   itself) must be linked from `kask/docs/README.md`.
3. Update registries that carry counts (MCP server registry, skills
   registry, diagram registry, D-seam audit ledger) — a count in a doc is a
   claim like any other.
4. Sweep for links to deleted artifacts and repoint them to successors.
5. **Verification-Gate-Last ordering & tombstone-free gate notes.** Update
   `kask/docs/README.md`'s `## Verification gate` section **last**, only
   after all content and citation edits have frozen and every Phase 6 script
   has been re-run on the final tree. Never echo deleted filenames inside
   `## Verification gate` notes — doing so trips Gate 5 (git history is the
   archive).

### Phase 6 — Verify (the gates & bounded PDCA loop)

**D/P labelling.** Phases 0–3 (triage, grounding, comparison, recomposition)
and Phase 4's diagram content are P — judgment over the tree, critiqued by
these gates, by the Phase 3.5 decoupled examiner, and by the operator.
Phase 0's tree count, Phase 4's structural verification, Phase 5's portal
coverage and counts, and the Phase 6 mechanical gates are D.

Run all 12 canonical scripts through one non-masking runner that writes a JSON
receipt (`/tmp/doc-update-phase6-env.json`) consumed by `lisp_eval` via
`env_path` — never hand-type gate booleans or counts, and never skip slow
citation scripts (skipping any required script sets `scripts_skipped > 0` and
fails closed):

- `kask/scripts/check-docs-count-gate.sh`
- `kask/scripts/check-docs-frontmatter.sh`
- `kask/scripts/check-docs-citations.sh`
- `kask/scripts/check-docs-citation-drift.sh` (CI-wired `@sym` & shifted-region drift gate; subsumes the advisory `check-docs-citation-anchors.sh`)
- `kask/scripts/check-code-docs-citations.sh` (CI-wired code→docs gate)
- `kask/scripts/check-diagram-registry-parity.sh` (fences == records == index rows + per-ID `verified_date` parity)
- `kask/scripts/check-diagram-git-churn.sh` (deterministic git-churn staleness check comparing `verified_date` against commits touching `verified_against` code paths)
- `kask/scripts/check-mcp-readme-counts.sh`, `check-mcp-servers.sh`, `check-mcp-registration.sh`
- `kask/scripts/check-d-seam-audit-ledger.sh`
- `kask/scripts/check-template-contracts.sh`

Emit the mechanical receipt into `/tmp/doc-update-phase6-env.json` with:
- runner totals (`scripts_required`, `scripts_run`, `scripts_skipped`, `scripts_failed`),
- tool-derived scope coverage against the Phase 0 frozen scope list (`scope_files_total`, `scope_files_accounted`, `diataxis_files_total`, `diataxis_files_accounted`),
- diagram git-churn count (`stale_diagrams` from `check-diagram-git-churn.sh --count-only`, scoped to the pass's docs root),
- relative-link sweep (`broken_links`), deleted-surface hit count (`deleted_surface_hits`), portal-coverage count (`unlisted_readme_files`), and
- the Phase 3.5 decoupled examiner verdict (`exemplar_ok`, scoped to the verbatim user request and Phase 0 scope list — never self-checked).

Then pass `env_path: "/tmp/doc-update-phase6-env.json"` to `lisp_eval`:

```lisp
(and (numberp scripts_required) (>= scripts_required 12)
     (numberp scripts_run) (= scripts_run scripts_required)
     (numberp scripts_skipped) (= scripts_skipped 0)
     (numberp scripts_failed) (= scripts_failed 0)
     (numberp scope_files_total) (> scope_files_total 0)
     (numberp scope_files_accounted) (= scope_files_accounted scope_files_total)
     (numberp diataxis_files_total) (>= diataxis_files_total 0) (<= diataxis_files_total scope_files_total)
     (numberp diataxis_files_accounted) (= diataxis_files_accounted diataxis_files_total)
     (numberp stale_diagrams) (= stale_diagrams 0)
     (numberp broken_links) (= broken_links 0)
     (numberp deleted_surface_hits) (= deleted_surface_hits 0)
     (numberp unlisted_readme_files) (= unlisted_readme_files 0)
     (eq exemplar_ok true))
```

env (`env_path: "/tmp/doc-update-phase6-env.json"`): `{ "scripts_required": <int>, "scripts_run": <int>, "scripts_skipped": <int>, "scripts_failed": <int>, "scope_files_total": <int from Phase 0 find>, "scope_files_accounted": <int inspected/updated>, "diataxis_files_total": <int in Phase 0 scope>, "diataxis_files_accounted": <int diataxis inspected/updated>, "stale_diagrams": <int from check-diagram-git-churn.sh>, "broken_links": <int from link sweep>, "deleted_surface_hits": <int from rg sweep>, "unlisted_readme_files": <int from README sweep>, "exemplar_ok": <true|false from Phase 3.5 examiner> }`

```lisp-receipts
{"gate":"phase-6-convergence","case":"all-green","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":true}
{"gate":"phase-6-convergence","case":"script-failed","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":1,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"script-skipped","env":{"scripts_required":12,"scripts_run":10,"scripts_skipped":2,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"under-required-scripts","env":{"scripts_required":1,"scripts_run":1,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"partial-scope","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":6,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"diataxis-exceeds-scope","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":10,"scope_files_accounted":10,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"partial-diataxis","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":0,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"stale-diagram","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":53,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"broken-link","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":2,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"deleted-surface-hit","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":1,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"unlisted-readme-file","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":3,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"exemplar-check-failed","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":false},"expected":false}
{"gate":"phase-6-convergence","case":"string-zero-rejected","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":"0","scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":0,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"null-gate-rejected","env":{"scripts_required":12,"scripts_run":12,"scripts_skipped":0,"scripts_failed":0,"scope_files_total":75,"scope_files_accounted":75,"diataxis_files_total":16,"diataxis_files_accounted":16,"stale_diagrams":0,"broken_links":null,"deleted_surface_hits":0,"unlisted_readme_files":0,"exemplar_ok":true},"expected":false}
```

**Bounded PDCA Act (`kata-improvement` `KI-3`):** Log each cycle (`Plan` focus obstacle + prediction → `Do` edits → decoupled `Check` D+P results → `KI-3` verdict). For multi-slice passes, `KI-3` tracks progress against the full goal (`kanban_goal_create`), never a narrowed slice. If any required script is skipped or any gate fails, `phase-6-convergence` is `false` — record an explicit `unverified` or `partial` verdict rather than `target_attained` and re-enter the failing phase for the next cycle (max **3 cycles** per slice). On `stop_bound`, stop and report every remaining failure honestly rather than iterating indefinitely.

## Regression case

All receipts evaluated live by `kask/scripts/check-skill-lisp-forms.sh`:

- `DU-1`: Phase 0 triage cap (`<80`) and zero successorless folds.
- `phase-6-convergence`: `scripts_run == scripts_required > 0`, `scripts_skipped == 0`, `scripts_failed == 0`, `scope_files_accounted == scope_files_total > 0`, `diataxis_files_accounted == diataxis_files_total`, `stale_diagrams == 0`, `broken_links == 0`, `deleted_surface_hits == 0`, `unlisted_readme_files == 0`, and `exemplar_ok == true` → `true`; any skipped or failed script, partial scope or diataxis coverage, stale diagram, nonzero link/surface/README count, false examiner verdict, string-typed number, or null → `false`.
- `bash kask/scripts/check-diagram-git-churn-selftest.sh`: verifies the diagram git-churn gate passes fresh/re-verified diagrams, fails on post-verification code churn or missing `verified_against` paths, and ignores the `DIAG-<AREA>-<NNN>` format placeholder.

The skill's forms are executed at use time, never anchored in code.

## Failure surfacing

If any tool call fails during a pass, call `curator_report_skill_use_issue`
with `skill_name: "doc-update"`, the failed tool, and the error — then
continue with the best available grounding. A grounding failure must degrade
the doc's claims (mark unverified), never silently pass them through.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `triage.j2` | Render the Phase 0 triage output shapes: per-artifact role decisions with successors and fold rows. |

Template context variables (from the template's `[inference]` contract):
- `triage.j2`: `date`, `count_before`, `count_after`, `triage_rows` (each row: `path`, `role`, `reason`, `successor_or_none`), `fold_rows` (each row: `source`, `section`, `content`, `links`)

Copyable context document. Write the example to a UTF-8 JSON file and pass its path as `context_path`, or pass the complete JSON text string encoding the same object as `context`:

- `doc-update/triage`: `{"date": "2026-11-26", "count_before": 77, "count_after": 70, "triage_rows": [{"path": "example/old.md", "role": "DELETE", "reason": "superseded", "successor_or_none": "none"}], "fold_rows": []}`

## Constraints

- The cap is **fewer than 80 files** in `kask/docs/` (working target
  70) — enforced at Phase 0 and re-checked at Phase 6.
- Never document a deleted surface as current. Tombstones say "no longer
  exists" and name the commit or date.
- Never invent a tool name, test name, or count. Extract from the `#[tool]`
  attributes, pinning tests, or generated lists.
- Deletions carry no README record; git history is the archive.
- One agent process edits the tree at a time; a half-recomposed docs-set
  (broken links, unresolved citations) blocks other agents' validation.
- Prefer folding into an existing doc over creating a new file; prefer
  deleting a stale doc over patching it.
