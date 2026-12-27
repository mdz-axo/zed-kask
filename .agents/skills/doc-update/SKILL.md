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
- **Target condition:** the tree remains below 80 files, every fold/delete names a successor, and all seven Phase 6 gates (`count_ok`, `links_ok`, `citations_ok`, `frontmatter_ok`, `no_deleted_ok`, `portal_coverage_ok`, `exemplar_ok`) return true after registries and diagrams are reconciled. Re-entry follows a bounded 3-cycle PDCA loop (`kata-improvement` `KI-3`); a third cycle that still fails ends the pass with the remaining failures reported.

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

### Phase 0 — Condensation triage (before any recomposition)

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

### Phase 3.5 — Decoupled Writing Excellence Check (`>= 3 of 4`)

Mechanical scripts verify syntax, counts, and link existence, not semantic
accuracy or human readability. After recomposing a cohort of documents:

1. Spawn an independent examiner via `spawn_agent` (`report_contract: true`,
   `examiner != respondent` per `grill-me` and `derived:pdca_cycle`) with
   the `git diff kask/docs` and the recomposed files — never the author's
   own reasoning.
2. Instruct the examiner to grade each recomposed doc against the four
   Appendix A tests (Grace Hopper Accessibility, Ada Lovelace Precision,
   Karen Schriver 30-second Findability, Anne Gentle Agent-Correctness),
   IS/OUGHT separation (`pragmatic-semantics`), and expository cohesion
   (`co-composition`), returning concrete `file:line` defects with a
   falsifier for every failing dimension.
3. `exemplar_ok` is `true` only when every recomposed doc in the pass
   scores **≥ 3 of 4** with zero blocking code-to-doc contradictions. If a
   separate examiner cannot be spawned, record `exemplar_ok: false` (self-
   checks never satisfy this gate).

### Phase 4 — Diagrams

1. Every Mermaid diagram is verified against current structure before it
   is committed: node names exist, counts match, flows match the code path.
2. Each diagram carries a `DIAGRAM_ALIGNMENT` metadata block (unique id,
   `verified_date`, `verified_against` citing code files, `status`).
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

Run the canonical scripts (capturing each exit code without pipeline masking):
- `kask/scripts/check-docs-count-gate.sh`
- `kask/scripts/check-docs-frontmatter.sh`
- `kask/scripts/check-docs-citations.sh`
- `kask/scripts/check-diagram-registry-parity.sh`
- `kask/scripts/check-mcp-readme-counts.sh`, `check-mcp-servers.sh`, `check-mcp-registration.sh`
- `kask/scripts/check-d-seam-audit-ledger.sh`
- `kask/scripts/check-template-contracts.sh`

Evaluate all seven gates; all must pass before the pass is done:

1. **Count gate (`count_ok`)**: `check-docs-count-gate.sh` exits 0 (`find kask/docs -type f | wc -l` < 80; working target 70).
2. **Link gate (`links_ok`)**: sweep every `](target)` relative file link in every `.md`; zero may be unresolved.
3. **Citation gate (`citations_ok`)**: `check-docs-citations.sh` exits 0 with 0 rotted citations and 0 line-drift warnings, plus sample verification of recomposed `file:line` claims.
4. **Frontmatter gate (`frontmatter_ok`)**: `check-docs-frontmatter.sh` exits 0 (every `.md` carries the seven-field metadata header with a valid `status`).
5. **No-deleted-surfaces gate (`no_deleted_ok`)**: search all files in the *current* `kask/docs/` subtree, including new untracked documents, using `rg -n --no-ignore --fixed-strings -- "$deleted_identifier" kask/docs` for each exact deleted path or identifier. Zero surviving mentions may remain (including in `README.md`'s `## Verification gate`; git history is the archive).
6. **Portal coverage gate (`portal_coverage_ok`)**: every file under `kask/docs/` (excluding `README.md`) is linked from `kask/docs/README.md`, and registry parity scripts (`check-diagram-registry-parity.sh`, `check-d-seam-audit-ledger.sh`, `check-mcp-readme-counts.sh`, `check-template-contracts.sh`) exit 0.
7. **Exemplar quality gate (`exemplar_ok`)**: the Phase 3.5 decoupled examiner (`spawn_agent`) scored every recomposed document **≥ 3 of 4** (Hopper, Lovelace, Schriver, Gentle) with zero blocking semantic contradictions.

Convergence check — call `lisp_eval` with all seven gate results:

```lisp
(and (eq count_ok true) (eq links_ok true) (eq citations_ok true) (eq frontmatter_ok true) (eq no_deleted_ok true) (eq portal_coverage_ok true) (eq exemplar_ok true))
```

env: `{ "count_ok": <true|false>, "links_ok": <true|false>, "citations_ok": <true|false>, "frontmatter_ok": <true|false>, "no_deleted_ok": <true|false>, "portal_coverage_ok": <true|false>, "exemplar_ok": <true|false> }`

```lisp-receipts
{"gate":"phase-6-convergence","case":"all-green","env":{"count_ok":true,"links_ok":true,"citations_ok":true,"frontmatter_ok":true,"no_deleted_ok":true,"portal_coverage_ok":true,"exemplar_ok":true},"expected":true}
{"gate":"phase-6-convergence","case":"citations-failed","env":{"count_ok":true,"links_ok":true,"citations_ok":false,"frontmatter_ok":true,"no_deleted_ok":true,"portal_coverage_ok":true,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"portal-coverage-failed","env":{"count_ok":true,"links_ok":true,"citations_ok":true,"frontmatter_ok":true,"no_deleted_ok":true,"portal_coverage_ok":false,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"exemplar-check-failed","env":{"count_ok":true,"links_ok":true,"citations_ok":true,"frontmatter_ok":true,"no_deleted_ok":true,"portal_coverage_ok":true,"exemplar_ok":false},"expected":false}
{"gate":"phase-6-convergence","case":"string-false-boolean","env":{"count_ok":"false","links_ok":true,"citations_ok":true,"frontmatter_ok":true,"no_deleted_ok":true,"portal_coverage_ok":true,"exemplar_ok":true},"expected":false}
{"gate":"phase-6-convergence","case":"null-gate","env":{"count_ok":true,"links_ok":null,"citations_ok":true,"frontmatter_ok":true,"no_deleted_ok":true,"portal_coverage_ok":true,"exemplar_ok":true},"expected":false}
```

**Bounded PDCA Act (`kata-improvement` `KI-3`):** Log each cycle (`Plan` focus obstacle + prediction → `Do` edits → decoupled `Check` D+P results → `KI-3` verdict). If convergence is `false`, re-enter the failing phase for the next cycle (max **3 cycles** total). On `stop_bound` (cycle 3 still failing), stop and report every remaining failure honestly rather than iterating indefinitely.

## Regression case

All receipts evaluated live by `kask/scripts/check-skill-lisp-forms.sh`:

- `DU-1`: Phase 0 triage cap (`<80`) and zero successorless folds.
- `phase-6-convergence`: all seven gates (`count_ok`, `links_ok`, `citations_ok`, `frontmatter_ok`, `no_deleted_ok`, `portal_coverage_ok`, `exemplar_ok`) true → `true`; any single failing, string-typed, or null gate → `false`.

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
