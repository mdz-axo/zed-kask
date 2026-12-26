---
name: upstream-rebase
description: "Manage upstream Zed merges for zed-kask. Decides per D-seam whether its user-visible purpose still justifies its recurring maintenance cost under the minimal-cost divergence doctrine (retire, simplify, retain), then per retained file whether to git-merge or mapped-re-apply, verifies the result against both parents, and updates DIVERGENCE.md."
audience: platform
---

# Upstream Rebase

Manage upstream Zed rebases for zed-kask, preserving the fork's functional
kask-wiring changes without carrying forward accumulated cruft.

## When to Use

- When bringing zed-kask up to upstream Zed's `main` (`git fetch upstream && git merge upstream/main`).
- When a D-seam file has accumulated divergence (under-marked `// zed-kask:` markers, compile bugs from incremental evolution, > 2× upstream line count).
- When auditing a D-seam file's marker density and pinning test coverage after a merge.
- When you need to decide, per file, whether to git-merge or mapped-re-apply.

## When NOT to Use

- Fresh feature work with no upstream merge in flight — the per-file strategy decision exists only during a rebase.
- A fork with no `DIVERGENCE.md` seam record — there is nothing to map or re-apply.
- Deletion D-seams through Steps 1–7 — they are not files; skip to Step 8 (post-rebase cleanup) for them.

## The three strategies

| Strategy                  | When to use                                                                                   | Risk         | Effort |
| ------------------------- | --------------------------------------------------------------------------------------------- | ------------ | ------ |
| **Git merge**             | File is well-marked (every deviation has `// zed-kask:` + test) and compiles cleanly          | Low          | Low    |
| **Mapped re-application** | File is under-marked (< 50% of kask call sites carry markers), has cruft, or has compile bugs | Medium       | High   |
| **Destroy and rebuild**   | Never                                                                                         | Catastrophic | High   |

**Decision rule (`UR-1`):** if the fork's file has > 2× the upstream line count, or < 50% of kask call sites carry `// zed-kask:` markers, the file is a mapped-re-application candidate. Before executing it, apply the essentialist G1 test in `decide.j2`: when the fork file is the live, compiling, correctly ordered tree and the actual conflict surface is small (a few hunks), surgical resolution of those hunks plus the marker/verification audit reaches the same end state at lower risk and is the preferred strategy. Full re-application is for files whose conflict surface or disorder makes surgical resolution unsafe. Otherwise use git merge. Gather the four counts via `bash kask/scripts/upstream-rebase-preflight.sh --ur1` (or manually via `wc -l`, `git show`, `grep -c`) and compute `assessment_result` in `lisp_eval` `UR-1` — never by hand:

- form: `(if (not (and (numberp fork) (>= fork 0) (numberp upstream) (> upstream 0) (numberp markers) (>= markers 0) (numberp sites) (>= sites 0))) (list nil (quote invalid-ur1-inputs)) (let ((dens (if (= sites 0) 1 (/ markers sites)))) (list dens (if (or (> fork (* 2 upstream)) (< dens 0.5)) (quote mapped-reapplication) (quote git-merge)))))`
- env: `{ "fork": <fork lines>, "upstream": <upstream lines>, "markers": <marker count>, "sites": <kask call sites> }`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"UR-1","case":"half-density-git-merge","env":{"fork":100,"upstream":100,"markers":5,"sites":10},"expected":[0.5,"git-merge"]}
  {"gate":"UR-1","case":"low-density-mapped","env":{"fork":100,"upstream":100,"markers":4,"sites":10},"expected":[0.4,"mapped-reapplication"]}
  {"gate":"UR-1","case":"over-2x-fork-mapped","env":{"fork":201,"upstream":100,"markers":10,"sites":10},"expected":[1.0,"mapped-reapplication"]}
  {"gate":"UR-1","case":"zero-sites-small-fork-git-merge","env":{"fork":50,"upstream":100,"markers":0,"sites":0},"expected":[1,"git-merge"]}
  {"gate":"UR-1","case":"zero-sites-large-fork-mapped","env":{"fork":250,"upstream":100,"markers":0,"sites":0},"expected":[1,"mapped-reapplication"]}
  {"gate":"UR-1","case":"markers-exceed-sites-git-merge","env":{"fork":100,"upstream":100,"markers":25,"sites":4},"expected":[6.25,"git-merge"]}
  {"gate":"UR-1","case":"markers-with-zero-sites-git-merge","env":{"fork":100,"upstream":100,"markers":2,"sites":0},"expected":[1,"git-merge"]}
  {"gate":"UR-1","case":"negative-fork-refused","env":{"fork":-10,"upstream":100,"markers":5,"sites":10},"expected":[null,"invalid-ur1-inputs"]}
  {"gate":"UR-1","case":"zero-upstream-refused","env":{"fork":100,"upstream":0,"markers":5,"sites":10},"expected":[null,"invalid-ur1-inputs"]}
  ```

Tested cases: 100/100/5/10 → git-merge; 100/100/4/10 → mapped-reapplication; 201/100/10/10 → mapped-reapplication; 50/100/0/0 → git-merge; 250/100/0/0 → mapped-reapplication; `markers > sites` is valid (e.g. policy tweaks carrying `// zed-kask:` without `kask_bridge::`/`hkask_` call sites). On `invalid-ur1-inputs`, stop and re-measure counts before choosing a strategy.

## Reference model

There is no external reference model. The per-seam retire / simplify / retain decision and the per-file git-merge vs mapped-re-apply rule are this repository's own practice, priced under the minimal-cost divergence doctrine (`DIVERGENCE.md` header, operator direction 2026-11-30), derived from `DIVERGENCE.md`'s seam ledger and the `// zed-kask:` marker convention; the oracles are `git`, `cargo check`/`cargo test` and the isolation scripts, not a published merge methodology. Treat the strategy table as a house rule that has held across the recorded rebases, open to revision when a rebase falsifies it.

## Initial and target condition

- **Initial condition:** the merge base, `git diff --name-only <base> upstream/main`, and the live D-rows in `DIVERGENCE.md`.
- **Target condition:** a merge commit on which Verification gate items 0–5 pass and every live D-row has a recorded retire / simplify / retain / needs-operator-decision decision.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|------|------|-------------------|
| 0 Survival, 2 Constraint force, 3 Dependency graph | P | the operator on NEEDS OPERATOR DECISION; each record's counterexample; `UR-2` `lisp_eval` inventory gate |
| 1 Inventory, 4 Insertion points, strategy rule (`UR-1`) | D | `git`, `grep`, `lisp_eval` (`UR-1`, `UR-2`) |
| 5 Re-apply | P | the Verification gate + `UR-3` `lisp_eval` |
| 6 Pins, 8 Cleanup, Verification gate (`UR-3`) | D | `cargo check`/`cargo test`, the isolation scripts, `UR-3` `lisp_eval` |
| 7 DIVERGENCE.md update | D | grep: the row's named file paths and pin tests exist in the tree |
| 9 Reflect | P | the operator accepts or rejects each amendment |

## Instructions

### Step 0 — Decide whether each affected seam should survive

Before choosing a merge strategy, review **every live D-row**, not only rows
whose files upstream changed. A seam can go stale without any upstream edit:
the operator can deprecate it, or its premise (a dependency version, a bug) can
stop being true. Two tiers:

- **Upstream-touched rows** (`git diff --name-only <base> upstream/main`
  intersected with the row's file column): a full decision record below.
- **Untouched rows**: a short check. Is the purpose still wanted under the
  operator's current requirements? Is the row's stated premise still true in
  the tree (versions, callers, the upstream bug it fixes)? For a version
  premise, quote the row next to `grep -A1 'name = "<crate>"' Cargo.lock`;
  for an upstream bug, cite the upstream function that still has it. Do its cited pins
  still exist, and does the seam's mechanism still have a live consumer?
  A source-order pin can pass while the mechanism it pins is dead (a GPUI
  global with no reader, a setting nothing reads). Any "no" promotes the
  row to a full record.

The full record:

- **Purpose** — the user-visible outcome the seam protects and the failure
  the user sees without it.
- **Current authority** — the operator's current requirement, not the row's
  history. Sources: `.rules`, operator rulings recorded in `DIVERGENCE.md`,
  and `curator_semantic_search` for deprecations; if none settles it, the
  decision is NEEDS OPERATOR DECISION. A row describing a capability the operator has since deprecated
  (e.g. a token budget after the max-token deprecation) is not authority.
- **Upstream evidence** — the specific function at the new upstream tip that
  does or does not deliver the purpose. A same-named function, a clean
  conflict resolution, or a green compile is not equivalence.
- **Counterexample** — one input where upstream and fork behavior differ.
- **Decision** — RETIRE (upstream delivers it, or the operator deprecated it),
  SIMPLIFY (keep only the part upstream still lacks), RETAIN, or NEEDS
  OPERATOR DECISION (the requirement itself is ambiguous; ask in functional
  terms). Do not default to RETAIN. Price every option under the minimal-cost
  divergence doctrine (`DIVERGENCE.md` header): a seam's recurring cost is
  upstream churn in its files × re-application effort, never its size — a
  small guard in a hot upstream file can cost more per merge than a large
  additive crate, and a dormant upstream surface the platform does not use
  is a bounded-removal candidate (the D90/D114/D116/D117 class) rather than
  a permanent merge burden.

**Operator checkpoint (UR-0).** A completed record is a recommendation until
the operator rules on it. For every full record, present the purpose, current
authority, upstream evidence, counterexample, and decision, then record
`survival_confirmation` — the operator's ruling and date — on the record. An
unconfirmed RETIRE, SIMPLIFY, or RETAIN stops before Steps 1–7;
`NEEDS OPERATOR DECISION` always stops that row. Untouched-row short checks
may proceed as recorded, but a promoted row needs the same confirmation.
Output `survival_records` with that field; `decide.j2` must not treat an
unconfirmed record as authority.

RETIRE removes the coupled code, settings, tests, dependencies, comments, and
D-row in the same merge, and adds the number to `DIVERGENCE.md`'s retired-seam
list (numbers are never reused). Only surviving seams continue to Steps 1–7.

**Scope:** Steps 1–7 apply to D-seam *files* — rows whose `DIVERGENCE.md` file
column names an existing file. Deletion D-seams (file column `—` or
~~struck through~~ — check the retired-seams list for current examples) are not files; skip Steps 1–7 for them and
proceed to Step 8 to verify the merge did not silently restore them.

### Step 1 — Establish the functional inventory (code-graph extraction)

Extract every kask-wiring functional unit from the fork's file. A _functional unit_ is a contiguous block implementing one kask capability. Extract manually with `git diff upstream/main HEAD -- <file>` (to see what the fork added) plus `grep` for section headers and kask symbols.

Output: a numbered list of functional units (F1, F2, …) with line ranges and one-sentence purpose.

### Step 2 — Classify each unit by constraint force (semantic-mode audit)

Classify every functional unit by pragmatic-semantics constraint force:

- **Prohibition** — must re-apply or the system breaks (load-bearing wirings).
- **Guardrail** — should re-apply; omitting degrades behavior but doesn't break.
- **Guideline** — nice-to-have; omitting is a regression but not a failure.
- **Evidence** — diagnostic/observability.
- **Hypothesis** — speculative/future-facing.

Output: a table mapping each unit to its constraint force + enforcement point + pinning test (or "not yet pinned").

### Step 3 — Build the dependency graph (ordering constraints)

For each functional unit, identify what it _defines_ and what it _uses_. This produces a DAG. The re-application order must be a topological sort — this is where use-before-def bugs come from: incremental fork evolution violates the DAG by inserting a use before its definition.

Output: a dependency table (unit → defines → uses → must-come-after).

Verify the extracted `inventory_result` (`map.j2` output) with `lisp_eval` gate `UR-2` before proceeding to `decide.j2`. It compares unit **ids** — `functional_units` are `{id, line_start, line_end, purpose}` objects and `topological_order` is a list of ids — and requires every unit to appear exactly once in the order, every unit to carry a force in the constraint table, and every `Prohibition` to name an `enforcement_point`. It does not verify edge direction or acyclicity; the dependency DAG remains the separate planning artifact whose topological ordering is checked by review and compilation.
- form: `(begin (define text-of (lambda (row key) (if (stringp (assoc key row)) (assoc key row) ""))) (define ids (lambda (rows) (if (is_null rows) (list) (cons (if (stringp (car rows)) (car rows) (text-of (car rows) "id")) (ids (cdr rows)))))) (define unique (lambda (xs) (if (is_null xs) t (and (not (member (car xs) (cdr xs))) (unique (cdr xs)))))) (define not-in (lambda (xs ys) (if (is_null xs) (list) (if (member (car xs) ys) (not-in (cdr xs) ys) (cons (car xs) (not-in (cdr xs) ys)))))) (define units (ids functional_units)) (define order (if (listp topological_order) topological_order (list))) (define table (if (listp constraint_force_table) constraint_force_table (list))) (define forces (list "Prohibition" "Guardrail" "Guideline" "Evidence" "Hypothesis")) (define bare-prohibitions (lambda (rows) (if (is_null rows) (list) (if (and (string= (text-of (car rows) "force") "Prohibition") (= (length (text-of (car rows) "enforcement_point")) 0)) (cons (text-of (car rows) "id") (bare-prohibitions (cdr rows))) (bare-prohibitions (cdr rows)))))) (define unforced (lambda (rows) (if (is_null rows) (list) (if (member (text-of (car rows) "force") forces) (unforced (cdr rows)) (cons (text-of (car rows) "id") (unforced (cdr rows))))))) (define problems (append (if (> (length units) 0) (list) (list "no_units")) (if (unique units) (list) (list "duplicate_unit_ids")) (if (unique order) (list) (list "duplicate_order_units")) (if (is_null (not-in units order)) (list) (list "units_missing_from_order")) (if (is_null (not-in order units)) (list) (list "order_names_unknown_units")) (if (is_null (not-in units (ids table))) (list) (list "units_without_force")) (if (is_null (unforced table)) (list) (list "unknown_force")) (if (is_null (bare-prohibitions table)) (list) (list "prohibition_without_enforcement_point")))) (list (list "verdict" (if (is_null problems) "pass" "blocked")) (list "problems" problems) (list "units" (length units)) (list "missing_from_order" (not-in units order)) (list "unknown_in_order" (not-in order units)) (list "without_force" (not-in units (ids table))) (list "bare_prohibitions" (bare-prohibitions table))))`
- env: `{ "functional_units": <the render's functional_units>, "topological_order": <the render's topological_order>, "constraint_force_table": <the render's constraint_force_table> }`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"UR-2","case":"pass","env":{"functional_units":[{"id":"u1","line_start":1,"line_end":9,"purpose":"p"},{"id":"u2","line_start":10,"line_end":20,"purpose":"q"}],"topological_order":["u2","u1"],"constraint_force_table":[{"id":"u1","force":"Prohibition","enforcement_point":"test x","pinning_test":"t"},{"id":"u2","force":"Guideline","enforcement_point":"","pinning_test":""}]},"expected":{"verdict":"pass","problems":[],"units":2,"missing_from_order":[],"unknown_in_order":[],"without_force":[],"bare_prohibitions":[]}}
  {"gate":"UR-2","case":"order-missing-unit","env":{"functional_units":[{"id":"u1","line_start":1,"line_end":9,"purpose":"p"},{"id":"u2","line_start":10,"line_end":20,"purpose":"q"}],"topological_order":["u1"],"constraint_force_table":[{"id":"u1","force":"Prohibition","enforcement_point":"test x","pinning_test":"t"},{"id":"u2","force":"Guideline","enforcement_point":"","pinning_test":""}]},"expected":{"verdict":"blocked","problems":["units_missing_from_order"],"units":2,"missing_from_order":["u2"],"unknown_in_order":[],"without_force":[],"bare_prohibitions":[]}}
    {"gate":"UR-2","case":"duplicate-order-unit","env":{"functional_units":[{"id":"u1","line_start":1,"line_end":9,"purpose":"p"},{"id":"u2","line_start":10,"line_end":20,"purpose":"q"}],"topological_order":["u1","u1","u2"],"constraint_force_table":[{"id":"u1","force":"Prohibition","enforcement_point":"test x","pinning_test":"t"},{"id":"u2","force":"Guideline","enforcement_point":"","pinning_test":""}]},"expected":{"verdict":"blocked","problems":["duplicate_order_units"],"units":2,"missing_from_order":[],"unknown_in_order":[],"without_force":[],"bare_prohibitions":[]}}
  {"gate":"UR-2","case":"order-names-unknown-unit","env":{"functional_units":[{"id":"u1","line_start":1,"line_end":9,"purpose":"p"},{"id":"u2","line_start":10,"line_end":20,"purpose":"q"}],"topological_order":["u1","u2","u9"],"constraint_force_table":[{"id":"u1","force":"Prohibition","enforcement_point":"test x","pinning_test":"t"},{"id":"u2","force":"Guideline","enforcement_point":"","pinning_test":""}]},"expected":{"verdict":"blocked","problems":["order_names_unknown_units"],"units":2,"missing_from_order":[],"unknown_in_order":["u9"],"without_force":[],"bare_prohibitions":[]}}
  {"gate":"UR-2","case":"units-without-force","env":{"functional_units":[{"id":"u1","line_start":1,"line_end":9,"purpose":"p"},{"id":"u2","line_start":10,"line_end":20,"purpose":"q"}],"topological_order":["u1","u2"],"constraint_force_table":[{"id":"u1","force":"Prohibition","enforcement_point":""}]},"expected":{"verdict":"blocked","problems":["units_without_force","prohibition_without_enforcement_point"],"units":2,"missing_from_order":[],"unknown_in_order":[],"without_force":["u2"],"bare_prohibitions":["u1"]}}
  {"gate":"UR-2","case":"unknown-force","env":{"functional_units":[{"id":"u1","line_start":1,"line_end":9,"purpose":"p"},{"id":"u2","line_start":10,"line_end":20,"purpose":"q"}],"topological_order":["u1","u2"],"constraint_force_table":[{"id":"u1","force":"prohibition","enforcement_point":"x"},{"id":"u2","force":"Guideline"}]},"expected":{"verdict":"blocked","problems":["unknown_force"],"units":2,"missing_from_order":[],"unknown_in_order":[],"without_force":[],"bare_prohibitions":[]}}
  {"gate":"UR-2","case":"no-units","env":{"functional_units":[],"topological_order":[],"constraint_force_table":[]},"expected":{"verdict":"blocked","problems":["no_units"],"units":0,"missing_from_order":[],"unknown_in_order":[],"without_force":[],"bare_prohibitions":[]}}
  {"gate":"UR-2","case":"duplicate-unit-ids","env":{"functional_units":["u1","u1"],"topological_order":["u1"],"constraint_force_table":[{"id":"u1","force":"Evidence"}]},"expected":{"verdict":"blocked","problems":["duplicate_unit_ids"],"units":2,"missing_from_order":[],"unknown_in_order":[],"without_force":[],"bare_prohibitions":[]}}
  ```
- `pass`, or `blocked` with `problems` (`no_units`, `duplicate_unit_ids`, `units_missing_from_order`, `order_names_unknown_units`, `units_without_force`, `unknown_force`, `prohibition_without_enforcement_point`) and the ids behind each — re-render `map.j2`.

### Step 4 — Map insertion points in clean upstream

For each functional unit, identify the insertion point in clean upstream's file — the landmark line after which the unit should be inserted.

Output: a table mapping each unit to its upstream insertion landmark.

### Step 5 — Re-apply (manual editing)

Take clean upstream's file and insert each functional unit at its mapped insertion point, in topological order. Before the first edit, measure and record
`markers_before` with `grep -c "// zed-kask:" <file>`; after the final
insertion, measure `markers_after` the same way (no matches prints 0). The
caller records both counts; `markers_added` is `markers_after -
markers_before`, never a model-typed number. For each insertion:

- Add a `// zed-kask: D<N>` marker pointing to the DIVERGENCE.md row.
- Ensure `let` bindings are placed before any use.
- Ensure no duplicate definitions.

### Step 6 — Pin surviving behavior at the smallest meaningful boundary

Each retained or simplified seam needs one behavior test that fails when its
purpose is lost. Put it at the cheapest boundary that exercises that purpose:
prefer a `kask/` crate or an existing fork-owned test module over adding a test
to an upstream-owned Zed file. A seam retired in Step 0 takes its pins with it;
an obsolete pin (one that tests a replaced upstream API rather than the
purpose) is removed, not ported. If the only boundary is an upstream-owned file,
record "pinned by review only" in the row and ask the operator before adding a
test there. For process-global hooks (e.g., `main.rs`
wirings), a compile-time + symbol-existence pin is acceptable.

### Step 7 — Update DIVERGENCE.md

Update the D-seam row to reflect the re-applied file: list the file, document every functional unit's constraint force and pinning test. Recompute the "Status at a glance" active/retired counts with the deterministic counter, never by hand or model-typed totals:

`bash kask/scripts/upstream-rebase-preflight.sh --divergence-counts`

It prints `table_rows`, `removal_records`, `active` (table rows minus the
status line's removal-record list, ranges expanded), `retired` (the bold
D-numbers in the retired-seam section), and the headline claims. Exit 0
means all three derived counts equal the headline; exit 1 names the
mismatch and is a gate failure, not a cosmetic issue. Update the headline and
re-run until the derived counts agree.

### Step 8 — Run post-rebase cleanup

`git merge upstream/main` can restore files zed-kask deliberately deleted under
D7/D16 (icons, `.desktop` templates, `script/bundle-mac`, Flatpak/Snap resources,
release workflows). `kask/scripts/build/check-zed-isolation.sh` is the enforcement
point — it enumerates every forbidden path and is wired into CI
(`.github/workflows/kask-invariants.yml`). Running it locally
closes a fast loop (seconds) instead of waiting for the CI round-trip.

1. `bash kask/scripts/build/check-zed-isolation.sh`
2. If it fails, it names the offending path — re-delete that path and re-run.
3. Repeat until it passes. Bound: max 3 sweep rounds; a fourth failure means
   the merge restored something structural — halt and report instead of
   re-deleting.

Do not re-list the forbidden paths here — the script is the authority and its
list updates independently of this skill. Note: `// zed-kask:` removal comments
in `title_bar.rs` or `main.rs` must describe the removal conceptually rather
than echoing literal forbidden identifiers that `check-zed-isolation.sh` greps
for (C22).

### Step 9 — Reflect and amend this skill

After the merge commit exists and before closing the task, render
`upstream-rebase/reflect` with the merge commit, the seam decisions, and a
log of what actually happened (commands that failed, surprises, operator
corrections, time lost). It compares that log against what this skill told
the agent to do and returns:

- **Deviations** — each place the skill was wrong, silent, or ignored, with
  the evidence (commit, command, or operator message).
- **Amendments** — one concrete edit per deviation to `SKILL.md`, a template,
  or `upstream-rebase-process.md`, each tied to a falsifiable case
  ("on merge N, an agent following the old text would do X; the new text makes
  it do Y").
- **Held-out case** — the case from this merge the amended skill must pass on
  the next sync.

Present the amendments to the operator; apply only the accepted ones, in a
commit separate from the merge. Record the held-out cases in
`kask/docs/reference/upstream-rebase-process.md` §10 so the next sync starts
by checking them. A lesson that no case can falsify is not an amendment.

## Verification gate (before committing)

0. Compare the merged tree against **both** parents. For every path changed on
   both sides, the merged blob must not equal the fork parent's blob unless
   Step 0 retired upstream's change deliberately, and upstream-added functions
   and tests must be present or accounted for (renamed, retired, or replaced).
   `-X ours`, `checkout --ours`, and marker-free indexes can silently drop
   upstream work. Mechanical procedure, upstream side:
   `git diff --name-only <base> <upstream> | sort` minus
   `git diff --name-only <base> <fork-head> | sort` (`comm -23`) gives the
   upstream-only files; `git diff <upstream> -- <that list>` (against the
   WORKING TREE, never `HEAD`, which mid-merge still names the pre-merge
   commit — observed 2026-10-27: against HEAD every one of 409 files read as
   differing; against the worktree, 3) must be
   empty except files carrying a recorded re-home (2026-10-12: 587/588
   identical; the one exception the D89 re-home). The both-changed remainder
   is checked against the Step 0 records file-by-file.
1. `cargo check -p <crate>` — the file compiles.
2. `cargo test -p <crate> -- <pinning tests>` — all pinning tests pass.
3. `bash kask/scripts/check-hkask-no-zed-deps.sh` — §13.1 invariant holds.
4. `grep -c "// zed-kask:" <file>` — marker count matches the functional unit
   count. Capture `markers_before` before Step 5's first edit and
   `markers_after` after its last edit; the caller computes `markers_added`
   from those two printed counts, never from the executor's narrative.
5. `git diff upstream/main -- <file>` — no upstream line is modified except under a live D-row (retire/simplify work may remove fork lines).
6. Run `lisp_eval` gate `UR-3` over the measured results. Run steps 1–4 so each prints its exit code — `cargo check -p <crate>; echo "check_exit=$?"`, the pinning-test run with `echo "test_exit=$?"`, the isolation script with `echo "invariant_exit=$?"`, and `grep -c "// zed-kask:" <file>` — and pass those printed values, the `map.j2` render's `functional_units` and the file's `UR-1` strategy; `execute.j2` never types them:
   - form: `(begin (define text-of (lambda (row key) (if (stringp (assoc key row)) (assoc key row) ""))) (define units (if (listp functional_units) (length functional_units) 0)) (define exits (list check_exit test_exit invariant_exit)) (define numeric (lambda (xs) (if (is_null xs) t (and (numberp (car xs)) (numeric (cdr xs)))))) (define valid-strategy (and (stringp strategy) (or (string= strategy "git-merge") (string= strategy "mapped-reapplication")))) (define mapped (and (stringp strategy) (string= strategy "mapped-reapplication"))) (define problems (if (not (and (numeric exits) (numberp marker_count) valid-strategy)) (list "results_not_measured") (append (if (= check_exit 0) (list) (list "cargo_check_failed")) (if (= test_exit 0) (list) (list "pinning_tests_failed")) (if (= invariant_exit 0) (list) (list "no_zed_deps_invariant_failed")) (if (or (not mapped) (= marker_count units)) (list) (list "marker_count_differs_from_units"))))) (list (list "verdict" (if (is_null problems) "pass" "return_to_step_5")) (list "problems" problems) (list "strategy" (if (stringp strategy) strategy "")) (list "marker_count" marker_count) (list "unit_count" units)))`
   - env: `{ "check_exit": <printed exit>, "test_exit": <printed exit>, "invariant_exit": <printed exit>, "marker_count": <the grep count>, "functional_units": <the render's functional_units>, "strategy": <the file's UR-1 result: "git-merge" or "mapped-reapplication"> }`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"UR-3","case":"pass","env":{"check_exit":0,"test_exit":0,"invariant_exit":0,"marker_count":2,"functional_units":[{"id":"u1"},{"id":"u2"}],"strategy":"mapped-reapplication"},"expected":{"verdict":"pass","problems":[],"strategy":"mapped-reapplication","marker_count":2,"unit_count":2}}
     {"gate":"UR-3","case":"marker-count-differs","env":{"check_exit":0,"test_exit":0,"invariant_exit":0,"marker_count":1,"functional_units":[{"id":"u1"},{"id":"u2"}],"strategy":"mapped-reapplication"},"expected":{"verdict":"return_to_step_5","problems":["marker_count_differs_from_units"],"strategy":"mapped-reapplication","marker_count":1,"unit_count":2}}
     {"gate":"UR-3","case":"git-merge-marker-ignored","env":{"check_exit":0,"test_exit":0,"invariant_exit":0,"marker_count":1,"functional_units":[{"id":"u1"},{"id":"u2"}],"strategy":"git-merge"},"expected":{"verdict":"pass","problems":[],"strategy":"git-merge","marker_count":1,"unit_count":2}}
     {"gate":"UR-3","case":"check-and-invariant-failed","env":{"check_exit":101,"test_exit":0,"invariant_exit":1,"marker_count":2,"functional_units":[{"id":"u1"},{"id":"u2"}],"strategy":"mapped-reapplication"},"expected":{"verdict":"return_to_step_5","problems":["cargo_check_failed","no_zed_deps_invariant_failed"],"strategy":"mapped-reapplication","marker_count":2,"unit_count":2}}
     {"gate":"UR-3","case":"pinning-tests-failed","env":{"check_exit":0,"test_exit":1,"invariant_exit":0,"marker_count":2,"functional_units":[{"id":"u1"},{"id":"u2"}],"strategy":"git-merge"},"expected":{"verdict":"return_to_step_5","problems":["pinning_tests_failed"],"strategy":"git-merge","marker_count":2,"unit_count":2}}
     {"gate":"UR-3","case":"typed-exit-not-measured","env":{"check_exit":true,"test_exit":0,"invariant_exit":0,"marker_count":2,"functional_units":[{"id":"u1"},{"id":"u2"}],"strategy":"mapped-reapplication"},"expected":{"verdict":"return_to_step_5","problems":["results_not_measured"],"strategy":"mapped-reapplication","marker_count":2,"unit_count":2}}
     {"gate":"UR-3","case":"text-marker-count","env":{"check_exit":0,"test_exit":0,"invariant_exit":0,"marker_count":"2","functional_units":[{"id":"u1"},{"id":"u2"}],"strategy":"mapped-reapplication"},"expected":{"verdict":"return_to_step_5","problems":["results_not_measured"],"strategy":"mapped-reapplication","marker_count":"2","unit_count":2}}
     {"gate":"UR-3","case":"bogus-strategy-not-measured","env":{"check_exit":0,"test_exit":0,"invariant_exit":0,"marker_count":1,"functional_units":[{"id":"u1"},{"id":"u2"}],"strategy":"bogus"},"expected":{"verdict":"return_to_step_5","problems":["results_not_measured"],"strategy":"bogus","marker_count":1,"unit_count":2}}
     {"gate":"UR-3","case":"decide-vocabulary-not-measured","env":{"check_exit":0,"test_exit":0,"invariant_exit":0,"marker_count":1,"functional_units":[{"id":"u1"},{"id":"u2"}],"strategy":"full-reapplication"},"expected":{"verdict":"return_to_step_5","problems":["results_not_measured"],"strategy":"full-reapplication","marker_count":1,"unit_count":2}}
     ```
   - `pass`, or `return_to_step_5` with `problems` (`cargo_check_failed`,
     `pinning_tests_failed`, `no_zed_deps_invariant_failed`,
     `marker_count_differs_from_units` — checked only for mapped re-application,
     where each unit was re-applied under a marker; `results_not_measured` when
     an exit or count is not a number, or when `strategy` is not one of UR-1's
     two values — a typo or a `decide.j2` value such as `full-reapplication`
     must not silently take the git-merge branch).

   After UR-3, the caller assembles the typed `verification_result` that
   `document.j2` requires, from the measured values above and UR-1's measured
   `sites`:

   - `compiled` = `check_exit == 0`; `tests_passed` = `test_exit == 0`;
     `invariant_holds` = `invariant_exit == 0`.
   - `marker_count` = the post-edit `grep -c` count; `markers_before` and
     `markers_after` = the Step 5 before/after counts.
   - `call_site_count` = the `sites` input to UR-1 (it is not a new UR-3 input
     and is never typed by the model).
   - `ur3` = the verbatim UR-3 result.

   `execute.j2` supplies none of these fields; the caller measures or derives
   them and passes the object to `document.j2`.

If any gate fails, return to Step 5 for that file with the failing command's output. At most 2 returns per file; a third failure halts the merge and goes to the operator with the failing output.

## Post-merge test-fallout triage

The verification gate surfaces fallout; this section diagnoses it. Check the
failing test against these merge-recurrent classes before debugging production code:

| Class | Signature | First check |
| --- | --- | --- |
| Fake snapshot semantics | Capacity/thinking arithmetic implying default capabilities (a pre-shrink panic reporting ~1M-token windowing; `thinking_allowed` false where the fork set it true) | `fake.model()` returns a clone — capture `update_model`'s return instead of mutating after capture |
| Background-request races | A test hangs, the turn never completing | Mid-turn title generation races follow-ups on the registered fake — select requests by `CompletionIntent`, never list position |
| Dropped fork setup blocks | A fork test fails on behavior its own comment says it pins | Diff the test body against the fork parent — fake-API migration drops load-bearing setup (settings blocks, parent-side `add_tool`) |
| Merge-dedup collisions | A fork test fails while its sibling passes | Same-named helpers from both parents — check which body kept the name |
| Upstream helpers × fork environment | Scheduler determinism panics naming async-std/keychain | Upstream `sign_in` helpers persist through the fork's always-keychain provider — install a test credentials-provider global first |
| Environment-dependent test | Passes isolated/CI but fails on a dev machine; a `tempfile::tempdir_in(paths::…)` call takes a success branch because the real directory exists, or a proxy/coreutils path differs | Check whether the test touches the real filesystem or host network; make the data dir hermetic (per-process `paths::set_custom_data_dir`) or document the environment dependency |
| Unregistered fake instance | Empty pending state on a fresh `FakeLanguageModelProvider::default()` | Bind to the registered provider instance |

Techniques: hangs block the harness's panic output — re-run with
`--skip <hang-names>` to harvest the other panics; then run the hang isolated
with `RUST_LOG=agent=debug -- --nocapture` and read the last log lines before
hypothesizing. For any failing test, identify its parent-of-record first:
diff the test against both parents — a test byte-identical to upstream's
means the fork's code side is the suspect; a fork test's oracle is the fork
parent.

## Composed Skills

| Skill               | Role                                                                                          | When Invoked  |
| ------------------- | --------------------------------------------------------------------------------------------- | ------------- |
| `grep` + manual analysis     | Code-graph extraction (manual)                                    | Steps 1-2     |
| `essentialist`      | Deletion test: is full re-application necessary, or is surgical marking + pinning sufficient? | Before Step 5 |
| `coding-guidelines` | Surgical re-application guardrails                                                            | Step 5        |
| `task-breakdown`    | Slice the re-application into vertical tasks                                                  | Step 5        |

## Ontological Anchors

- **PKO / P-Plan**: the re-application is a `pko:Procedure`
  (specification → execution → verification). Each planned functional unit is
  a `pplan:Step`; the DAG is the `pko:StepExecution` order; the pinning test is
  the `pko:StepVerification`. `pko:Step` returns `resolution: null` under the
  current resolver, so it is not used as the step anchor and no substitute
  concept is invented.
- **Pragmatic-semantics**: constraint-force classification (Prohibition/Guardrail/Guideline) determines which units are load-bearing.
- **Cybernetics**: the verification gate is a feedback loop (compile → test → invariant check → marker count).

## Process Document

The full process, with the `main.rs` functional inventory (28 units), DAG, and constraint-force classification, is in `kask/docs/reference/upstream-rebase-process.md`.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `map.j2` | Extract the functional inventory (F1, F2, ...), classify each unit by constraint force, and build the dependency DAG. |
| `decide.j2` | Reconcile the file's seams against Step 0's operator-confirmed survival records (deciding fresh only when Step 0 was skipped) and apply the essentialist deletion test (G1). Consumes `survival_records`, `assessment_result` (`UR-1`), and `inventory_result` (`map.j2`); emits `operator_confirmation`, which `execute.j2` requires. |
| `execute.j2` | Execute the chosen strategy after `decision_result.operator_confirmation` is non-empty: add markers + pinning tests (surgical), or re-apply onto clean upstream in topological order. Emits only `tests_added` and `files_touched`; measured counts and exit codes stay with the caller. |
| `document.j2` | Update DIVERGENCE.md and produce the final report from the typed `verification_result` (`compiled`, `tests_passed`, `invariant_holds`, `marker_count`, `call_site_count`, `markers_before`, `markers_after`, `ur3`); Jinja computes unit/marker counts and marker density. |
| `reflect.j2` | After the merge commit: compare what happened against this skill, and propose amendments each tied to a falsifiable held-out case. |

To render a template, call the `render_template` tool with the template ref (e.g., `upstream-rebase/map`) and `context` as a JSON text string encoding an object with the required variables. Pass complete JSON text such as `"{\"task\":\"simplify\",\"items\":[1,2]}"`, not a wire-format object.
- `map.j2`: `target_file`, `upstream_ref`, `assessment_result`, `task`
- `decide.j2`: `target_file`, `survival_records`, `assessment_result`, `inventory_result`, `task`
- `execute.j2`: `target_file`, `upstream_ref`, `inventory_result`, `decision_result`, `task`
- `document.j2`: `target_file`, `inventory_result`, `decision_result`, `execution_result`, `verification_result`, `task`
- `reflect.j2`: `merge_commit`, `seam_decisions`, `execution_log`, `prior_held_out_cases`, `task`

Run verification gates (cargo check/test, isolation script) with `terminal` and deterministic checks (`UR-1`, `UR-2`, `UR-3`) with `lisp_eval`. Template order: Step 0's all-rows survival review (`survival_records`, each full record carrying `survival_confirmation`), `UR-1`'s per-file shell metrics + `lisp_eval` strategy rule (`assessment_result`), and Step 4's insertion-point mapping are direct agent work; then, per surviving seam file, `map` (`inventory_result`, checked by `UR-2`) → `decide` (`decision_result`, whose `operator_confirmation` the operator supplies) → `execute` (`execution_result`; the caller then MEASURES `compiled`/`tests_passed`/`invariant_holds`/`marker_count`/`markers_before`/`markers_after` from the commands above, takes `call_site_count` from UR-1's `sites`, and feeds the exits, counts, and `map.j2` inventory to the Verification gate + `UR-3`, whose result is `verification_result.ur3`) → `document`, then `reflect` after the merge commit. Step 7's `bash kask/scripts/upstream-rebase-preflight.sh --divergence-counts` must exit 0 before the merge is committed. `decide.j2` returns `strategy`; the caller derives `full_reapplication` as `(strategy == "full-reapplication")`.

## Regression case

All receipts executed live through `lisp_eval` (2026-10-01, backfill pass),
over the per-file strategy decision rule — all five documented cases
reproduce exactly:

- 100/100/5/10 → `[0.5, "git-merge"]`.
- 100/100/4/10 → `[0.4, "mapped-reapplication"]` (marker density below
  0.5).
- 201/100/10/10 → `[1.0, "mapped-reapplication"]` (fork more than twice
  upstream).
- 50/100/0/0 → `[1, "git-merge"]` (no call sites: density defaults to
  1, small fork).
- 250/100/0/0 → `[1, "mapped-reapplication"]` (no call sites, large
  fork).

`bash kask/scripts/check-skill-lisp-forms.sh` evaluates the authored `UR-2` and `UR-3` (their `lisp-receipts` blocks beside the forms): `UR-2` over a two-unit render in order (pass), a unit missing from the order, an order naming an unknown unit, a unit without a force beside a bare prohibition, a mis-cased force, no units, and a duplicated id; `UR-3` over three zero exits with markers equal to units under mapped re-application (pass), markers short by one under mapped (return) and under git-merge (pass), a failing check and invariant, a boolean where an exit code belongs, and a strategy outside UR-1's vocabulary (`bogus`, `full-reapplication`) returning `results_not_measured`.

## Constraints

- Do NOT modify any upstream file outside the D-seam surface. Consult `DIVERGENCE.md`'s divergence-surface table for the current D-seam rows — the table is authoritative; do not rely on a hardcoded range label (the count drifts as seams are added). If an upstream edit seems necessary, propose a new D-seam entry in `DIVERGENCE.md`.
- Do NOT rename or reformat upstream files to "fix" them.
- Every retained or simplified seam must have a behavior test at the smallest meaningful boundary (Step 6); retired seams lose their pins.
- The re-application order must be a topological sort of the dependency DAG (no use-before-def).
- Prefer surgical marking + pinning over full re-application when the fork's file already compiles and is correctly ordered (essentialist G1: identical end state, lower risk).

## Merge & rebase protocol

### Fetch & merge strategy

The project convention is **merge, not rebase** (`DIVERGENCE.md` "Upstream-sync runbook" step 1: `git fetch upstream && git merge upstream/main`). A long-lived fork tracking
upstream `main` merges — rebasing would rewrite fork history and force-push,
breaking collaborator branches. Preserve upstream history; do not squash.

#### Upstream history rewrite (verified 2026-10-27)

If `git fetch upstream` reports a **forced update** of `upstream/main`, do NOT
merge yet. Check the merge base: `git merge-base main upstream/main`. When it
resolves to something far older than the last recorded sync's upstream tip
(read DIVERGENCE.md's Upstream-sync history), the upstream history was
rewritten and a plain merge computes against a years-old tree. Verify content
faithfulness before re-linking: find the new-history commit corresponding to
the previously merged upstream tip (match by commit subject, then compare
`git rev-parse <old-tip>^{tree}` with `git rev-parse <new-equivalent>^{tree}` —
they must be byte-identical). Re-link in two steps, committing both as
ordinary merge commits: first `git merge -s ours <new-equivalent>` — a
tree-unchanged ancestry adoption that loses nothing precisely BECAUSE the
trees are identical (never use `-s ours` against a non-identical point); then
the normal `git merge upstream/main`, whose merge base is now the content point
and whose delta is the real upstream development. Name the recovery in the
re-link commit message. Observed live 2026-10-27: base collapsed to a 2021
commit; trees matched at `93d7456688` (≡ `d140451094`); 31 conflicts after the
re-link instead of a catastrophic full-tree merge.

### Post-resolution sweeps (before the gates)

Three sweeps close failure classes the unmerged-path list cannot see. First, the
manifest-and-deletion invariant sweep: clean auto-merges can replace
fork-pinned git dependencies with registry versions, drop fork-required
dependency features, remove `[patch.crates-io]` entries, and restore
fork-deleted action modules without any conflict marker. Before compiling,
assert the fork's manifest invariants (git deps and revs, dependency features,
patch entries, workspace members) and the D-row deletion surface against the
merged tree; a script that encodes these invariants is the enforcement point.
Then the two sweeps below (both observed live 2026-10-27):

1. **Tree-wide marker grep.** `git add` accepts files that still contain
   conflict markers — a staged-while-conflicted file drops off the unmerged
   list and the first symptom is a `mismatched closing delimiter` compile
   error. After resolving the last unmerged path, grep the WHOLE tree, not
   the status list:
   `grep -rln '^<<<<<<< HEAD$' --include='*' . | grep -v './target\|./.git'`.
2. **Sibling symbol census.** The auto-merge can graft a fork body onto
   upstream's deleted/renamed structure, or drop a fork block that lived
   between two conflict hunks in the same file (observed: the fork's
   `KeychainCredentialsProvider` impl attached to upstream's deleted
   `DevelopmentCredentialsProvider`; a two-field construction silently
   reduced to upstream's single-arg form; an entire v1 trait impl vanished
   with no conflict marker). After resolving each conflicted file, census
   the symbols its resolution depended on — `grep -n 'fn <name>\|struct <name>'`
   over the file and its callers — and confirm every fork symbol that existed
   at the fork parent still exists. The compiler eventually catches the class,
   but late and in red-loop fragments; the census catches it reading.

### Conflict classes

The `DIVERGENCE.md` Upstream-sync runbook (step 2) names the conflict
surfaces: D-seam files, workspace `Cargo.toml` arrays, `Cargo.lock`
(regenerate from the merged manifests — do not hand-merge),
`kask/deny.toml` `allow-git` (add upstream's new git sources),
`typos.toml` (deleted under D46 — resolve by re-deleting), and
modify/delete conflicts (upstream restoring D7/D16 deletions). The table
below adds the resolution detail per class — cite the runbook's step, not
line numbers, when the doc evolves:

| Class | Resolution |
| --- | --- |
| **D-seam modify/modify** | Follow the decision rule (`SKILL.md` decision rule + Step 1 scope note). Git-merge if well-marked; mapped re-application if under-marked. |
| **Kask-additive no-conflict** | No action (runbook step 3: everything under `kask/` is additive). |
| **Workspace `Cargo.toml` arrays** | Hand-merge: keep both sides' kask members; take upstream's crate renames (a stale old-name member fails loudly at the next cargo run). Covers root `Cargo.toml` and `crates/zed/Cargo.toml`. Never drop a kask member. |
| **`Cargo.lock`** | Regenerate from the merged manifests (`cargo check --workspace` rewrites it) — never hand-merge. |
| **`kask/deny.toml` `allow-git`** | Add upstream's new git source URLs; verify with `cargo deny --config kask/deny.toml check`. |
| **`typos.toml`** | Deleted under D46 — resolve delete/modify conflicts by re-deleting. |
| **Modify/delete — upstream restores** | Run Step 8 (`check-zed-isolation.sh`); re-delete every path it names; re-run until pass. |
| **Modify/delete — upstream deletes a file zed-kask modifies** | Default (Hypothesis-tier, no instance yet): if the kask wiring is still load-bearing, re-add the file as a new D-seam row (move under `kask/` if possible). If obsolete, accept the deletion and remove the `DIV` row. Either way, add/update the pinning test in the same commit. |

### Commit hygiene

Follow `.rules` "Pull request hygiene": imperative PR title, no conventional-commit
prefix, `Release Notes:` as the final section with a blank line after the heading.
For a pure upstream sync: `- N/A`. Merge commit message: `Merge upstream/main
<upstream-sha> into zed-kask`. Do not squash — upstream's commit log is the audit
trail for what changed.

### Branch & PR strategy

**Convention (merge, not rebase):** upstream syncs land directly on `main` as
merge commits with the message `Merge upstream/main <sha> into zed-kask` —
`DIVERGENCE.md`'s "Upstream-sync runbook" grounds the practice; cite only
merge commits reachable in current history (`git log --merges`). The
2026-10-12 instance is orphaned by the 2026-10-27 upstream history rewrite
documented in this skill's "Upstream history rewrite" section — no
pre-rewrite merge hash is reachable, so never cite one as evidence. Do not
create a per-sync branch or PR unless the operator asks for reviewability.

### Verification gate ordering (merge-level, before pushing the PR)

The skill's per-file gate (above) is for a single re-applied D-seam file. The
merge-level gate below runs over the whole tree. Order: cheap Prohibition-class
invariants first, then compile, then tests.

1. `bash kask/scripts/build/check-zed-isolation.sh` — Zed-isolation + desktop
   no-collision (one script).
2. `bash kask/scripts/check-hkask-no-zed-deps.sh` — §13.1 invariant (DIVERGENCE.md's
   Governing invariant (§13.1) section; the rule itself is architecture plan
   §13.1).
3. `./script/clippy` — `.rules` build guidelines: "Use `./script/clippy` instead
   of `cargo clippy`." Runs under `--deny warnings` with `--all-targets
   --all-features`. When scoping, include every non-deleted both-changed crate
   reported by `bash kask/scripts/upstream-rebase-preflight.sh` (so upstream
   test-only regressions like D90 `title_bar` test helpers are caught before
   commit).
4. `cargo check -p kask_bridge -p hkask-types -p hkask-mcp-server` — `DIV`
   runbook step 5 (intent is
   "verify the bridge + foundation still compile").
5. `cargo deny --manifest-path Cargo.toml --config kask/deny.toml check` —
   verify upstream's new git sources, licenses, and newly published advisories
   before commit (C20).
6. `bash kask/scripts/check-docs-citation-drift.sh` — re-anchor any `@sym`
   citations in `kask/docs/` shifted by upstream edits before pushing (the
   pre-push hook enforces 0 `@sym` mismatches).
7. `cargo test -p <affected-crates>` — derive the crate set from the merge,
   never memorize it: the crates of every file in
   `git diff --name-only <base> <upstream-sha>` plus every seam file,
   deduplicated. Run their full suites, not only the Step 6 pins.

### Recovery

Before committing a long-running merge, re-check `git log` for commits that
landed on the branch while the merge was in progress. The merge commit's first
parent is the branch tip at commit time, so a concurrent commit can become a
parent without its changes being in the merge result. Verify each concurrent
commit's files are present in the merge tree (`git diff <concurrent> HEAD --
<its files>` is empty) before committing.

A resolved but uncommitted merge exists only in the index and worktree;
`git merge --abort` and `git reset --hard` destroy it. Before any of them:

1. Check who owns the in-flight work (`git status`, `git worktree list`). Do
   not abort or reset work you did not create.
2. Snapshot it with both parents: `git commit-tree $(git write-tree) -p HEAD -p MERGE_HEAD`
   (`git stash create` drops `MERGE_HEAD`) and pin the result under `refs/recovery/<date>/…`.
3. If it is already lost, search Zed's automatic `Checkpoint` commits and
   `git fsck --no-reflogs --unreachable` for commits whose tree differs from
   both parents, and pin any candidate before reporting what is and is not
   recoverable. A new merge is not a restoration.

- **Mid-merge, uncommitted:** `git merge --abort` only after `git rev-parse refs/recovery/<date>/…` shows the snapshot exists.
- **Merge committed, not pushed:** `git revert -m 1 <merge-sha>` — the same
  forward-restore used for `main` below. `git reset --hard` is prohibited in
  this shared tree: it has no pathspec form and sweeps every concurrent
  stream's in-flight work.
- **Mapped re-application in progress, merge already committed:** `git checkout
  -- <file>` discards one file's in-progress re-application; `git restore
  --source upstream/main -- <file>` restarts from clean upstream.
- **Merged to `main`:** do not force-push `main`. Revert with
  `git revert -m 1 <merge-sha>` and open a follow-up PR.
