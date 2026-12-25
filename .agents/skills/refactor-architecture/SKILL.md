---
name: refactor-architecture
description: "End-to-end architecture refactoring: discover friction, rank deepening candidates, walk the design tree, audit duplication, plan strangler-fig migration, and verify integrity. Composes tdd, coding-guidelines, pragmatic-semantics, deep-module."
audience: user
dependencies: [tdd, coding-guidelines, deep-module, pragmatic-semantics, code-simplifier]
---

# Refactor Architecture

End-to-end architecture refactoring skill. Merges the discovery phase (formerly improve-codebase-architecture) and the execution phase (formerly refactor-service-layer) into a single skill with a unified PDCA loop:

0. **Safety Net** (`ra-safety-net`) — Entry phase when the change point is untested: identify change points, pin observed behavior with characterization tests (quirks logged separately, never silently fixed), mutation-check the pins with production code left unchanged, and produce a Safety Net Map. `RA-SN-1` gates entry to exploration.
1. **Explore & Candidates** (`ra-explore`) — Freeze the crate inventory first (real package names enumerated from the tree, in-scope vs supporting), then walk the codebase to find architectural friction (shallow modules, tight coupling, missing locality, wide import surfaces, untestable code), apply the deletion test, and rank deepening candidates by leverage, locality, and testability for the user to select.
2. **Deepen** (`ra-deepen`) — Walk the design tree for the selected candidate: define the deepened module shape, identify seams and adapters, confirm the test surface.
3. **Route** (`RA-1` `lisp_eval`) — Deterministically route the user's explicit decision signal (`proceed_to_refactor`, `need_more_data`, `defer_or_reject`) to `ra-audit`, `diagnose`, or ADR recording.
4. **Audit** (`ra-audit`) — Audit duplication across surfaces (CLI, API, MCP) and across sibling instances of one surface, and classify each operation as Identical, Divergent, Surface-only, or Pass-through. Apply the deletion test.
5. **Strangle** (`ra-strangle`) — Plan and execute the strangler-fig migration for the selected domain: write failing tests, implement the service, wire adapters, delete duplicate logic. One domain per commit.
6. **Verify** (`ra-verify` + `RA-2` `lisp_eval`) — Verify surgical completeness: dependency direction, depth test, code-hygiene compliance (no stubs, no deprecation attributes, behavioral tests), clippy, test suite, surface adapter thinness, with `overall_status` derived deterministically via `RA-2`.

Includes the migration-strategy phase (folded from the standalone strangler-fig skill). Composes `tdd` (ra-safety-net's characterization pins and ra-strangle's failing-then-passing seam tests), `coding-guidelines` (surgical change scope), `pragmatic-semantics` (the five-force constraint classification in ra-audit/ra-strangle), `deep-module` (the depth test and the deletion test applied throughout; the design tree is this skill's own — ra-deepen walks it), and `code-simplifier` (caller-owned candidate/opportunity evidence during exploration and residual cleanup during verification; it never selects the architecture or authorizes deletion) as methodological guidance.

## Reference models

- **Ousterhout, *A Philosophy of Software Design*** (via `deep-module`) — deep modules (small interface, large implementation), the deletion test (delete the module: does complexity vanish or reappear across callers), and shallow-module diagnosis.
- **Feathers, *Working Effectively with Legacy Code* (2004)** — characterization tests that pin observed behavior (including quirks, logged separately and never silently fixed), seams as places to alter behavior without editing in place, and the legacy-code premise that an untested change point needs a safety net before refactoring.
- **Fowler, *Refactoring: Improving the Design of Existing Code*, 2nd ed. (2018)** — the root authority for the named-refactoring catalog: each smell's named refactoring and its published mechanics.
- **Wondel, `working-with-legacy-code` and `refactoring-patterns`** (MIT; `refactoring-patterns` commit `436074a`) — implementation examples only for the safety-net and catalog steps; they illustrate, never override, Feathers and Fowler.
- **Fowler, "StranglerFigApplication"** (2004, martinfowler.com; cited at `kask/docs/architecture/core/MDS.md`'s fowler-strangler footnote) — introduce new alongside old, migrate one domain at a time, delete duplication only after both surfaces delegate.
- **Kruchten, Nord & Ozkaya, *Managing Technical Debt* (SEI/Addison-Wesley, 2019)** — separates debt **Principal** (remediation cost), **Interest** (recurring change friction), and **Interest Probability** (change frequency / hotspot activity) so exploration prioritizes high-interest friction over untouched static smells (`onto_anchor` → `cso:technical_debt`).
- **The five-force hierarchy** (via `pragmatic-semantics`) — Prohibition / Guardrail / Guideline / Evidence / Hypothesis constraint-force classification for design decisions.
- **The Magna Carta principles** (the project's first four architecture principles, `kask/docs/architecture/core/PRINCIPLES.md`) — the mapping target for classified decisions.

## Initial and target condition

- **Initial condition:** the selected friction's concrete reaching paths, current interfaces/callers, observed behavior and the user's stated reason to change it. When the change point is untested, the Safety Net Map is part of the initial condition: every change point pinned by characterization tests, quirks logged separately, mutation checks killed, production code unchanged, and any gap named. Exploration without a selected candidate remains advisory, not migration authority.
- **Target condition:** the same user-visible behavior reaches every affected surface through the agreed deeper interface; the selected friction is measurably reduced (locality, leverage or testability), dependency direction holds and duplicate business logic is gone. The safety net stays green throughout, commits separate structure from behavior (zero mixed commits), and the Safety Net Map's pins still pass after the refactor. Tests and builds are necessary checks, not proof the original friction disappeared.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|------|------|-------------------|
| ra-safety-net | D | characterization tests, mutation checks, the production-diff check, and `RA-SN-1` `lisp_eval` |
| ra-explore, ra-deepen, ra-audit | P | the user's candidate selection; ra-verify's observed outputs; caller-owned `code-simplifier` triage supplies candidate evidence, not the selection |
| RA-1 decision router | D (`lisp_eval` over the operator's explicit `decision` string) | the user's explicit decision signal |
| RA-CS-1 commit separation | D (`lisp_eval` over the observed commit classification) | commit log inspection and test runs between commits |
| ra-strangle tests and builds; ra-verify + RA-2 `overall_status` | D | the failing-then-passing tests, `cargo check`, `cargo test`, `./script/clippy`, and `RA-2` `lisp_eval`; caller-owned `code-simplifier` triage supplies residual-candidate evidence |

## When to Use

- When architectural friction is suspected in a codebase — shallow modules, tight coupling, missing locality, wide import surfaces, or code that is hard to test through its current interface.
- When you need to surface shallow modules and apply the deletion test to determine whether they are pass-throughs or earn their keep.
- When you want to propose deep modules with small interfaces and large implementations, ranked by recommendation strength and explained in terms of leverage and locality.
- When the change point is untested and you need a characterization-test safety net (quirks logged separately, pins mutation-checked, production code unchanged) before any refactoring begins.
- When a candidate has been selected and you need to walk the design tree to define the deepened module shape, identify seams and adapters, and confirm the test surface.
- When duplicated domain operations exist across multiple surfaces (CLI, API, MCP) or repeat across sibling instances of one surface, and need to be audited, classified, and assessed for extraction.
- When planning a strangler-fig migration to extract a shared service layer from duplicated surface logic for a specific domain.
- When verifying surgical completeness after a domain migration or full extraction to ensure dependency direction, module depth, and code-hygiene compliance (no stubs, no deprecation attributes, behavioral tests).

## When NOT to Use

- Reviewing a change against its stated spec — use `code-review`.
- Diagnosing a specific bug or regression — use `diagnose`; refactoring presupposes working code.
- Greenfield interface design — use `deep-module`'s design step; this skill deepens what exists.

## Instructions

### ra-safety-net

Entry phase when the selected change point is untested. If existing tests already pin the change point's observed behavior, record that evidence and enter at `ra-explore`; otherwise no refactoring begins until `RA-SN-1` passes.

1. Identify change points from the user's selected friction and the tree: each module and the observed behavior callers rely on that the refactor will touch. A change point is a module plus behavior, not a file count. Assign each a stable `id` (for example `module:behavior`) so two behaviors in one module cannot mask each other; the gate checks the `change_points` array in-form.
2. For each change point, find a seam (Feathers) and pin observed behavior with characterization tests — what the code actually does at that seam, including oddities. Log quirks separately in `quirks` with the observed behavior and why it looks suspicious; never silently fix a quirk during pinning. Production code is not edited in this phase.
3. Mutation-check every pin: apply one temporary mutation per pinned behavior, confirm the characterization test fails (the mutant is killed), then revert the mutation immediately. Record each check with the change point's `change_point_id`. Mutation checks are transient probes; the phase ends with no production diff. A pin that survives its mutation does not pin the behavior — strengthen the test, at most two attempts per change point, then stop with the named gap.
4. Run the characterization tests and record `tests_passed`. Verify production code is unchanged (for example `git diff -- <production paths>` shows no change attributable to this phase) and record `production_unchanged`.
5. Produce the Safety Net Map, one row per change point:

   | id | module | pinned behaviors | test files | gaps |
   |----|--------|------------------|------------|------|

   `gaps` names unpinned behavior, surviving mutants, or absent seams; `none` is a measured statement, not a default.
6. Route deterministically via `lisp_eval` `RA-SN-1` (do not self-report the gate). The gate requires a non-empty change-point set with unique non-empty ids, every change point pinned, every mutation check killed, every change point covered by a killed check naming its `change_point_id`, and every check naming a known id; `production_unchanged` and `tests_passed` are the agent's observed evidence, never render outputs:
   - form: `(begin (define cps (if (listp change_points) change_points (list))) (define mcs (if (listp mutation_checks) mutation_checks (list))) (define pinned (lambda (xs) (if (is_null xs) 0 (+ (if (eq (assoc "pinned" (car xs)) true) 1 0) (pinned (cdr xs)))))) (define killed (lambda (xs) (if (is_null xs) 0 (+ (if (eq (assoc "killed" (car xs)) true) 1 0) (killed (cdr xs)))))) (define same-id (lambda (a b) (and (stringp a) (stringp b) (string= a b)))) (define id-of (lambda (cp) (assoc "id" cp))) (define mc-id (lambda (mc) (assoc "change_point_id" mc))) (define valid-id (lambda (x) (and (stringp x) (not (string= x ""))))) (define all-valid-ids (lambda (xs) (if (is_null xs) true (and (valid-id (id-of (car xs))) (all-valid-ids (cdr xs)))))) (define id-known (lambda (id xs) (if (is_null xs) false (or (same-id id (id-of (car xs))) (id-known id (cdr xs)))))) (define unique-ids (lambda (xs) (if (is_null xs) true (and (not (id-known (id-of (car xs)) (cdr xs))) (unique-ids (cdr xs)))))) (define covered (lambda (cp xs) (if (is_null xs) false (if (and (same-id (mc-id (car xs)) (id-of cp)) (eq (assoc "killed" (car xs)) true)) true (covered cp (cdr xs)))))) (define all-covered (lambda (xs ys) (if (is_null xs) true (and (covered (car xs) ys) (all-covered (cdr xs) ys))))) (define known (lambda (mc xs) (if (is_null xs) false (if (same-id (mc-id mc) (id-of (car xs))) true (known mc (cdr xs)))))) (define all-known (lambda (xs ys) (if (is_null xs) true (and (known (car xs) ys) (all-known (cdr xs) ys))))) (and (listp change_points) (listp mutation_checks) (> (length cps) 0) (all-valid-ids cps) (unique-ids cps) (= (pinned cps) (length cps)) (= (killed mcs) (length mcs)) (all-covered cps mcs) (all-known mcs cps) (eq production_unchanged true) (eq tests_passed true)))`
   - env: `{ "change_points": [{"id": "<stable id>", "module": "<name>", "pinned": true}], "mutation_checks": [{"change_point_id": "<stable id>", "killed": true}], "production_unchanged": <bool>, "tests_passed": <bool> }`. Both arrays are required; JSON null and `[]` both decode to the empty list, while scalar non-list values fail closed.
   - receipts:
     ```lisp-receipts
     {"gate":"RA-SN-1","case":"pass","env":{"change_points":[{"id":"cp1","module":"a","pinned":true},{"id":"cp2","module":"b","pinned":true}],"mutation_checks":[{"change_point_id":"cp1","killed":true},{"change_point_id":"cp2","killed":true}],"production_unchanged":true,"tests_passed":true},"expected":true}
     {"gate":"RA-SN-1","case":"unpinned-change-point","env":{"change_points":[{"id":"cp1","module":"a","pinned":true},{"id":"cp2","module":"b","pinned":false}],"mutation_checks":[{"change_point_id":"cp1","killed":true}],"production_unchanged":true,"tests_passed":true},"expected":false}
     {"gate":"RA-SN-1","case":"surviving-mutant","env":{"change_points":[{"id":"cp1","module":"a","pinned":true}],"mutation_checks":[{"change_point_id":"cp1","killed":false}],"production_unchanged":true,"tests_passed":true},"expected":false}
     {"gate":"RA-SN-1","case":"no-mutation-checks","env":{"change_points":[{"id":"cp1","module":"a","pinned":true},{"id":"cp2","module":"b","pinned":true}],"mutation_checks":[],"production_unchanged":true,"tests_passed":true},"expected":false}
     {"gate":"RA-SN-1","case":"duplicate-check-masks-missing","env":{"change_points":[{"id":"cp1","module":"a","pinned":true},{"id":"cp2","module":"b","pinned":true}],"mutation_checks":[{"change_point_id":"cp1","killed":true},{"change_point_id":"cp1","killed":true}],"production_unchanged":true,"tests_passed":true},"expected":false}
     {"gate":"RA-SN-1","case":"unknown-change-point-check","env":{"change_points":[{"id":"cp1","module":"a","pinned":true}],"mutation_checks":[{"change_point_id":"cp1","killed":true},{"change_point_id":"typo","killed":true}],"production_unchanged":true,"tests_passed":true},"expected":false}
     {"gate":"RA-SN-1","case":"same-module-distinct-behaviors","env":{"change_points":[{"id":"cp1","module":"a","observed_behavior":"b1","pinned":true},{"id":"cp2","module":"a","observed_behavior":"b2","pinned":true}],"mutation_checks":[{"change_point_id":"cp1","killed":true}],"production_unchanged":true,"tests_passed":true},"expected":false}
     {"gate":"RA-SN-1","case":"duplicate-id-fails","env":{"change_points":[{"id":"cp1","module":"a","pinned":true},{"id":"cp1","module":"b","pinned":true}],"mutation_checks":[{"change_point_id":"cp1","killed":true}],"production_unchanged":true,"tests_passed":true},"expected":false}
     {"gate":"RA-SN-1","case":"no-change-points-fails","env":{"change_points":[],"mutation_checks":[],"production_unchanged":true,"tests_passed":true},"expected":false}
     {"gate":"RA-SN-1","case":"non-list-change-points-fails","env":{"change_points":"oops","mutation_checks":[],"production_unchanged":true,"tests_passed":true},"expected":false}
     {"gate":"RA-SN-1","case":"production-code-touched","env":{"change_points":[{"id":"cp1","module":"a","pinned":true}],"mutation_checks":[{"change_point_id":"cp1","killed":true}],"production_unchanged":false,"tests_passed":true},"expected":false}
     ```
   A `false` gate means the safety net is incomplete: continue pinning within the bound above, or stop with the named gap. Do not enter `ra-explore` on a false gate.

### ra-explore

1. Freeze the crate inventory before exploring or ranking: enumerate the real package names from the tree — the root `Cargo.toml` workspace members, then each member's own manifest for its package name — and classify every crate as in-scope or supporting for this run. The walk, the candidates, and every later audit are scoped to this frozen inventory; without the freeze the review set is unbounded or silently narrowed. Re-freeze only on the user's direction.
2. Walk the codebase organically to find architectural friction — note where you experience difficulty understanding, navigating, or testing rather than applying rigid heuristics.
3. Classify each friction point by signal: understanding one concept requires bouncing between many small modules; interface nearly as complex as the implementation; pure functions extracted for testability while real bugs hide in how they are called; tightly-coupled modules leaking across seams; untestable code through the current interface; wide import surfaces or circular dependencies.
4. Apply the deletion test to suspected shallow modules — if complexity vanishes, the module was a pass-through; if complexity reappears across N callers, it earns its keep.
5. Run a `code-simplifier` **caller-owned handoff** over the frozen scope with `caller: "refactor-architecture"`, the raw compiler/reference/lexical observations, and the frozen crate inventory as `authority_context`. Include its ledger in `code_context.simplification_triage` for `ra-explore`. Use candidates and opportunities as evidence for the friction signals and deletion test; do not let them select the architecture candidate, authorize an edit, or invoke the simplifier's route step.
6. Propose deepening candidates from the observed friction points and shallow modules: specify `files`, `problem`, `solution`, `benefits` (`locality`, `leverage`, `testability`), `debt_economics` (`principal` as `S|M|L`, `interest` narrative, `interest_probability` as `high|medium|low|unmeasured` — MUST be `"unmeasured"` unless churn was actually observed via `code_context.hotspots` or a `git log` check), `recommendation` (`Strong`, `Worth exploring`, or `Speculative`), and `adr_conflict`.
7. Rank the candidates by Interest × Interest Probability relative to Principal (do not recommend a `Strong` rating for an untouched/low-churn module unless it carries a Prohibition/safety hazard), state `top_recommendation`, and ask the user which candidate to explore (`question_for_user`).
8. Defer concrete public interface items (`pub fn` / `trait` / `type` signatures) to `ra-deepen` until the user selects a candidate.

### ra-deepen

1. Walk the design tree for the selected candidate through each decision in sequence.
2. Define the deepened module shape: specify the public interface items and what complexity the implementation now hides.
3. Design the seam: identify where the interface lives and what adapters satisfy it (production, test, or mock).
4. Confirm the test surface: identify what the module looks like from the outside, which tests survive a refactor, and which tests become easier.
5. Use domain vocabulary in every public interface item — not implementation jargon.
6. Add new glossary terms when naming a deepened module after a concept not yet in the glossary; update the glossary when sharpening a fuzzy term.
7. Propose ADRs sparingly — only when the decision is hard to reverse, surprising without context, and the result of a real trade-off.
8. Offer to record an ADR when the user rejects a candidate with a load-bearing reason that a future explorer would need.

### RA-1 — Decision Routing (`lisp_eval`)

1. Route the user's explicit `decision` signal deterministically via `lisp_eval` `RA-1` (do not use an LLM template to route a 3-way enum):
   - form: `(cond ((string= decision "proceed_to_refactor") (list "proceed_to_refactor" "ra-audit")) ((string= decision "need_more_data") (list "need_more_data" "diagnose")) ((string= decision "defer_or_reject") (list "defer_or_reject" "record_adr")) (true (list "invalid" "ask_operator")))`
   - env: `{ "decision": <user decision string> }`
   - receipts:
     ```lisp-receipts
     {"gate":"RA-1","case":"proceed-to-refactor","env":{"decision":"proceed_to_refactor"},"expected":["proceed_to_refactor","ra-audit"]}
     {"gate":"RA-1","case":"need-more-data","env":{"decision":"need_more_data"},"expected":["need_more_data","diagnose"]}
     {"gate":"RA-1","case":"defer-or-reject","env":{"decision":"defer_or_reject"},"expected":["defer_or_reject","record_adr"]}
     {"gate":"RA-1","case":"unknown-string-asks-operator","env":{"decision":"maybe"},"expected":["invalid","ask_operator"]}
     {"gate":"RA-1","case":"null-decision-asks-operator","env":{"decision":null},"expected":["invalid","ask_operator"]}
     ```
2. If `"proceed_to_refactor"`: continue to the audit phase (`ra-audit`) to classify duplication and plan the strangler-fig migration.
3. If `"need_more_data"`: recommend the `diagnose` skill, and specify what measurements are needed, how to instrument, and what thresholds would confirm or refute the hypothesis.
4. If `"defer_or_reject"`: produce a decision summary with reasoning, and if a load-bearing reason was given, recommend recording it as an ADR with a suggested title and body.
5. If `"invalid"`: do not infer rejection or proceed — ask the user for an explicit decision.

### ra-audit

1. Find every domain operation that exists in more than one surface (CLI commands, API routes, MCP servers) and every operation repeated across N sibling instances of one surface (e.g. per-server bootstrap across sibling MCP servers) — both scopes are the duplication hunt.
2. Classify the duplication for each operation as Identical, Divergent, Surface-only, or Pass-through.
3. Assess whether extraction is justified by applying the deletion test to each candidate.
4. Produce RDF triples referencing actual file paths, a classification table, and a mermaid entity-relationship diagram of the duplication landscape.
5. Classify design decisions using the five-force hierarchy and map them to Magna Carta principles where applicable.
6. Provide a top recommendation for which domain to migrate first and why.

### ra-strangle

1. Discover the real service and surface packages/paths before rendering `ra-strangle`, passing the selected `target_condition` alongside the observed paths. Write one failing test per service operation at the confirmed seam with an independent oracle; use only the service's existing dependency/context API.
2. Implement the minimal code to pass the test, calling domain crates directly and returning domain types.
3. Wire the CLI adapter to call the service operation and format terminal output, keeping the previous logic reachable until the shared behavior is verified.
4. Wire the API adapter to call the same service operation and serialize to JSON; verify both surfaces delegate without changing their behavior.
5. Only after both adapters pass their behavioral checks, delete duplicated business logic from both surfaces so they contain only I/O framing.
6. Verify affected packages and the workspace with `cargo check`, `cargo test`, and `./script/clippy`; use real package names discovered from the tree, not presumed CLI/API/service crates.
7. Enforce one-domain-per-commit discipline, surgical change scope, and inviolable dependency direction throughout the migration.
8. Separate structure from behavior at commit time and gate the separation via `RA-CS-1`: structure-only commits keep tests green and assertions unchanged; behavior changes go in separate commits with their own evidence. A red test mid-refactor means revert to the last green commit, not debug.

### RA-CS-1 — Structure/Behavior Commit Separation (`lisp_eval`)

1. Classify every commit in the refactor as structure-only (behavior-preserving: tests green before and after, test assertions unchanged), behavior-changing (a separate commit with its own evidence), or mixed. The gate requires a non-empty commit list with a valid `kind` on every entry and counts `mixed` entries in-form; `tests_green_between` is the agent's observed evidence. Route deterministically via `lisp_eval`:
   - form: `(begin (define cs (if (listp commits) commits (list))) (define kind-is (lambda (c target) (let ((k (assoc "kind" c))) (and (stringp k) (string= k target))))) (define valid-kind (lambda (c) (or (kind-is c "structure") (kind-is c "behavior") (kind-is c "mixed")))) (define all-valid (lambda (xs) (if (is_null xs) true (and (valid-kind (car xs)) (all-valid (cdr xs)))))) (define mixed (lambda (xs) (if (is_null xs) 0 (+ (if (kind-is (car xs) "mixed") 1 0) (mixed (cdr xs)))))) (and (listp commits) (> (length cs) 0) (all-valid cs) (= (mixed cs) 0) (eq tests_green_between true)))`
   - env: `{ "commits": [{"kind": "structure"}, {"kind": "behavior"}], "tests_green_between": <bool> }`. `commits` must be an array; JSON null and `[]` both decode to the empty list, while scalar non-list values fail closed.
   - receipts:
     ```lisp-receipts
     {"gate":"RA-CS-1","case":"pass","env":{"commits":[{"kind":"structure"},{"kind":"structure"},{"kind":"behavior"}],"tests_green_between":true},"expected":true}
     {"gate":"RA-CS-1","case":"mixed-commit","env":{"commits":[{"kind":"structure"},{"kind":"mixed"}],"tests_green_between":true},"expected":false}
     {"gate":"RA-CS-1","case":"red-test-between-commits","env":{"commits":[{"kind":"structure"}],"tests_green_between":false},"expected":false}
     {"gate":"RA-CS-1","case":"empty-commits-fails","env":{"commits":[],"tests_green_between":true},"expected":false}
     {"gate":"RA-CS-1","case":"malformed-kind-fails","env":{"commits":[{}],"tests_green_between":true},"expected":false}
     {"gate":"RA-CS-1","case":"non-list-commits-fails","env":{"commits":"oops","tests_green_between":true},"expected":false}
     ```
2. A red test between commits stops the refactor: revert to the last green commit and re-plan; do not debug a mixed or red commit into shape.

### ra-verify

1. Verify dependency direction to ensure CLI/API route to services, services route to domain crates, and no circular dependencies exist.
2. Apply the depth test to each module in the service crate by deleting it mentally and checking if complexity vanishes or reappears across callers.
3. Check code-hygiene compliance: no `todo!()`/`unimplemented!()` stubs, no new `#[deprecated]` attributes (prefer deletion over deprecation), and all tests at the selected seam verify stated behavioral properties, not implementation structure.
4. Run a `code-simplifier` **caller-owned handoff** over the changed paths with `caller: "refactor-architecture"`, the raw observations, and the migration's initial/target conditions as `authority_context`. Include the ledger in `code_context.simplification_triage` for `ra-verify`. Every residual dead or malformed candidate in scope needs a disposition: fixed or rejected with evidence may be `done`; deferred with reason is unresolved and must be `not_done`; an unexamined candidate is `not_done`, and missing triage evidence is `unmeasured`. Do not let the handoff authorize deletion or invoke its route step.
5. Run clippy and the test suite across the service, CLI, API, and workspace crates.
6. Verify surface adapter thinness by ensuring CLI and API adapters contain only service calls, formatting, and error mapping.
7. Produce a structured report with observed command outputs and file:line evidence. Missing evidence is `unmeasured`, not a pass. Compute `overall_status` (`"pass"`, `"fail"`, or `"partial"`) deterministically via `lisp_eval` `RA-2` from `target_condition_status` (`"met"`, `"unmet"`, `"unmeasured"`) and the `checklist` statuses (`"done"`, `"not_done"`, `"unmeasured"`):
   - form: `(begin (define status-of (lambda (row) (if (listp row) (assoc "status" row) nil))) (define count-status (lambda (rows v) (if (is_null rows) 0 (+ (if (string= (status-of (car rows)) v) 1 0) (count-status (cdr rows) v))))) (define rows (if (listp checklist) checklist (list))) (define target (if (and (listp verification_report) (stringp (assoc "target_condition_status" verification_report))) (assoc "target_condition_status" verification_report) "unmeasured")) (define n (length rows)) (define done (count-status rows "done")) (define not-done (count-status rows "not_done")) (list (list "overall_status" (cond ((= n 0) "partial") ((or (string= target "unmet") (> not-done 0)) "fail") ((and (string= target "met") (= done n)) "pass") (t "partial"))) (list "target_condition_status" target) (list "checklist_items" n) (list "done" done) (list "not_done" not-done) (list "unmeasured" (- n (+ done not-done)))))`
   - env: `{ "verification_report": <the ra-verify render's verification_report object>, "checklist": <the ra-verify render's checklist array — the item objects as rendered, each carrying status and evidence> }` — the form reads `target_condition_status` and every row's `status` itself (never a model-projected list of status strings) and returns `{overall_status, target_condition_status, checklist_items, done, not_done, unmeasured}`. An empty or absent checklist, an absent report, or a row whose status is missing or outside `done|not_done|unmeasured` is `partial`, never `pass`.
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
{"gate":"RA-2","case":"overall_status","env":{"verification_report":{"domain":"d","phase":"verify","target_condition_status":"met"},"checklist":[{"item":"red seam test","status":"done","evidence":"x"},{"item":"tests","status":"done","evidence":"y"}]},"expected":{"overall_status":"pass","target_condition_status":"met","checklist_items":2,"done":2,"not_done":0,"unmeasured":0}}
{"gate":"RA-2","case":"overall_status-2","env":{"verification_report":{"domain":"d","phase":"verify","target_condition_status":"met"},"checklist":[{"item":"red seam test","status":"done","evidence":"x"},{"item":"tests","status":"not_done","evidence":"y"}]},"expected":{"overall_status":"fail","target_condition_status":"met","checklist_items":2,"done":1,"not_done":1,"unmeasured":0}}
{"gate":"RA-2","case":"overall_status-3","env":{"verification_report":{"target_condition_status":"unmeasured"},"checklist":[{"status":"done"},{"status":"done"},{"status":"unmeasured"}]},"expected":{"overall_status":"partial","target_condition_status":"unmeasured","checklist_items":3,"done":2,"not_done":0,"unmeasured":1}}
{"gate":"RA-2","case":"overall_status-4","env":{"verification_report":{"target_condition_status":"unmet"},"checklist":[{"status":"done"}]},"expected":{"overall_status":"fail","target_condition_status":"unmet","checklist_items":1,"done":1,"not_done":0,"unmeasured":0}}
{"gate":"RA-2","case":"overall_status-5","env":{"verification_report":{"domain":"d","phase":"verify","target_condition_status":"met"},"checklist":[]},"expected":{"overall_status":"partial","target_condition_status":"met","checklist_items":0,"done":0,"not_done":0,"unmeasured":0}}
{"gate":"RA-2","case":"overall_status-6","env":{"verification_report":{"domain":"d","phase":"verify","target_condition_status":"met"},"checklist":[{"item":"tests"}]},"expected":{"overall_status":"partial","target_condition_status":"met","checklist_items":1,"done":0,"not_done":0,"unmeasured":1}}
{"gate":"RA-2","case":"overall_status-7","env":{"verification_report":{"domain":"d","phase":"verify","target_condition_status":"met"},"checklist":[{"status":"done"},{"status":"passed"}]},"expected":{"overall_status":"partial","target_condition_status":"met","checklist_items":2,"done":1,"not_done":0,"unmeasured":1}}
{"gate":"RA-2","case":"unmeasured","env":{"verification_report":{"domain":"d","phase":"verify","target_condition_status":"met"},"checklist":[{"status":"done"},{"status":"passed"}]},"expected":{"overall_status":"partial","target_condition_status":"met","checklist_items":2,"done":1,"not_done":0,"unmeasured":1}}
{"gate":"RA-2","case":"overall_status-8","env":{"verification_report":null,"checklist":null},"expected":{"overall_status":"partial","target_condition_status":"unmeasured","checklist_items":0,"done":0,"not_done":0,"unmeasured":0}}
{"gate":"RA-2","case":"overall_status-9","env":{"verification_report":{"target_condition_status":"met"},"checklist":[{"status":"done"},{"status":"unmeasured"}]},"expected":{"overall_status":"partial","target_condition_status":"met","checklist_items":2,"done":1,"not_done":0,"unmeasured":1}}
{"gate":"RA-2","case":"overall_status-10","env":{"verification_report":{"target_condition_status":"unmeasured"},"checklist":[{"status":"not_done"}]},"expected":{"overall_status":"fail","target_condition_status":"unmeasured","checklist_items":1,"done":0,"not_done":1,"unmeasured":0}}
{"gate":"RA-2","case":"overall_status-11","env":{"verification_report":{"target_condition_status":"unmeasured"},"checklist":[{"status":"done"},{"status":"done"}]},"expected":{"overall_status":"partial","target_condition_status":"unmeasured","checklist_items":2,"done":2,"not_done":0,"unmeasured":0}}
{"gate":"RA-2","case":"overall_status-12","env":{"verification_report":null,"checklist":[{"status":"done"}]},"expected":{"overall_status":"partial","target_condition_status":"unmeasured","checklist_items":1,"done":1,"not_done":0,"unmeasured":0}}
{"gate":"RA-2","case":"overall_status-13","env":{"verification_report":{"domain":"d"},"checklist":[{"status":"done"}]},"expected":{"overall_status":"partial","target_condition_status":"unmeasured","checklist_items":1,"done":1,"not_done":0,"unmeasured":0}}
{"gate":"RA-2","case":"overall_status-14","env":{"verification_report":{"target_condition_status":"met"},"checklist":[{"status":"done"},{"item":"no status"}]},"expected":{"overall_status":"partial","target_condition_status":"met","checklist_items":2,"done":1,"not_done":0,"unmeasured":1}}
     ```
7. Verify commit separation via `RA-CS-1`: structure-only commits kept tests green and assertions unchanged; behavior changes are in separate commits. Supply the observed `commits` array (each entry `{"kind": "structure"|"behavior"|"mixed"}`) and `tests_green_between`; the gate counts `mixed` entries in-form and requires zero, with `tests_green_between` true. A red test observed mid-refactor was handled by revert, not debugging. Missing commit evidence is `unmeasured`, never a pass.
8. Compare the result to the initial and target conditions, not only a checklist. Before a migration, pass both as top-level context to `ra-verify`; require observed evidence that the selected friction decreased while all affected surfaces still satisfy the user's behavioral expectation. A passing build with persistent friction is `continue`, not `done`. On a failing check, fix the identified cause and re-verify at most twice for this domain; a third failure stops with its evidence. When the target passes, stop this domain. Explore another only on a new user-selected target, never automatically.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `ra-safety-net.j2` | Identify change points, pin observed behavior with characterization tests, mutation-check the pins, keep production code unchanged, and produce a Safety Net Map before refactoring untested code. |
| `refactoring-catalog.j2` | Recommend named refactorings for a code smell with mechanics and an oracle, citing Fowler's catalog and Wondel's refactoring-patterns as implementation examples. |
| `ra-explore.j2` | Explore the codebase for architectural friction (shallow modules, tight coupling, missing locality, wide import surfaces, untested code), apply the deletion test, and rank deepening candidates with benefits (leverage, locality, testability) for the user to select. |
| `ra-deepen.j2` | Grill loop for a selected candidate: walk the design tree, define the deepened module shape, identify seams and adapters, confirm test surface. Update glossary and ADRs inline as decisions crystallize. |
| `ra-audit.j2` | Audit and classify all duplicated operations across CLI, API, and MCP surfaces and across sibling instances of one surface. Apply the deletion test to each candidate. Produce RDF triples, classification table, and mermaid entity-relationship diagram of the duplication landscape. |
| `ra-strangle.j2` | Plan the strangler-fig migration for a selected domain: define the new service operation, design CLI/API adapters, identify duplication to delete, and list verification steps. Enforces one-domain-per-commit discipline, dependency direction checks, and surgical change scope. |
| `ra-verify.j2` | Verify surgical completeness after a domain migration or full extraction: dependency direction, depth test, code-hygiene compliance (no stubs, no deprecation attributes, behavioral tests), clippy, test suite, deletion test on service modules; `overall_status` derived via `RA-2` `lisp_eval`. |

To render a template, call the `render_template` tool with the template ref (e.g., `refactor-architecture/ra-explore`) and `context` as a JSON text string encoding an object with the required variables. Pass complete JSON text such as `"{\"task\":\"simplify\",\"items\":[1,2]}"`, not a wire-format object.

Copyable `render_template` context blocks (field names and types from each template's `[inference]` contract):

`refactor-architecture/ra-safety-net`:
```json
"{\"focus_area\": \"<focus area>\", \"code_context\": {}, \"known_adrs\": [], \"suspected_change_points\": []}"
```

`refactor-architecture/refactoring-catalog`:
```json
"{\"smell\": \"<smell>\"}"
```

`refactor-architecture/ra-explore`:
```json
"{\"focus_area\": \"<focus area>\", \"code_context\": {}, \"known_adrs\": []}"
```

`refactor-architecture/ra-deepen`:
```json
"{\"selected_candidate\": {}, \"focus_area\": \"<focus area>\", \"known_adrs\": [], \"glossary_terms\": []}"
```

`refactor-architecture/ra-audit`:
```json
"{\"focus_area\": \"<focus area>\", \"code_context\": {}, \"known_adrs\": [], \"constraint_forces\": []}"
```

`refactor-architecture/ra-strangle`:
```json
"{\"domain\": \"<domain>\", \"target_condition\": {}, \"service_module_name\": \"<service module>\", \"current_cli_path\": \"<cli path>\", \"current_api_path\": \"<api path>\", \"known_adrs\": [], \"constraint_forces\": []}"
```

`refactor-architecture/ra-verify`:
```json
"{\"domain\": \"<domain>\", \"migration_phase\": \"<phase>\", \"initial_condition\": {}, \"target_condition\": {}, \"code_context\": {}, \"known_adrs\": []}"
```

## Regression case

Receipts executed live through `lisp_eval` and `render_template`:
- `RA-1` decision router (`lisp_eval`): `decision = "proceed_to_refactor"` → `["proceed_to_refactor", "ra-audit"]`; `decision = "need_more_data"` → `["need_more_data", "diagnose"]`; `decision = "defer_or_reject"` → `["defer_or_reject", "record_adr"]`; `decision = "maybe"` → `["invalid", "ask_operator"]`.
- `RA-SN-1` safety net (`lisp_eval`): array inputs, a non-empty change-point set with unique non-empty ids, all change points pinned, every change point covered by a killed mutation check naming its `change_point_id`, no unknown check targets, production unchanged and tests passing → `true`; one unpinned change point → `false`; one surviving mutant → `false`; no mutation checks for pinned change points → `false`; duplicate checks that leave a change point uncovered → `false`; two behaviors in one module with only one checked → `false`; duplicate ids → `false`; no change points → `false`; non-list inputs → `false`; production code touched → `false`.
- `RA-CS-1` commit separation (`lisp_eval`): a non-empty commit list with valid `kind` values, zero mixed commits and green tests between → `true`; one mixed commit → `false`; a red test between commits → `false`; an empty commit list → `false`; a malformed `kind` → `false`; a non-list `commits` value → `false`.
- `RA-2` verification status (`lisp_eval`) — receipts over the ra-verify render's real shape (`verification_report.target_condition_status` + `checklist[].status`), executed 2026-11-13 through the `hkask_lisp` evaluator and re-evaluated by `~/Documents/zk-data/skills/refactor-architecture/2026-11-13-ra2-repair/receipts.sh` — now the `lisp-receipts` block beside the form, evaluated by `check-skill-lisp-forms.sh`:

  | target_condition_status | checklist statuses | overall_status | why |
  |---|---|---|---|
  | met | done, done | pass | the only passing shape |
  | met | done, not_done | fail | any not_done fails |
  | unmeasured | done, done, unmeasured | partial | a build-only pass leaves the target unmeasured |
  | unmeasured | done, done | partial | all done is not enough without a met target |
  | unmet | done | fail | an unmet target fails regardless of the checklist |
  | unmeasured | not_done | fail | not_done outranks unmeasured |
  | met | (empty) | partial | an unrun verify render is not a pass (the old form returned pass on `[]`) |
  | met | (one row without a status) | partial | a missing status is unmeasured |
  | met | done, passed | partial | a status outside the vocabulary is unmeasured, never done |
  | (report absent or without the field) | done | partial | no target status is unmeasured |

  Before this repair the form took `checklist_statuses` as a model-projected list of strings; passing the render's checklist objects was a type error, and an empty list with a met target returned `pass`.
- `render_template` `refactor-architecture/ra-verify` with a domain/migration context renders the verification checklist whose discipline is unmeasured-never-pass; the cargo commands (`cargo check`, `cargo test`, `./script/clippy`) are run at use time.

## Constraints

- Exploration without a selected candidate remains advisory, never migration authority; the user's explicit signal (`RA-1`) gates any refactor.
- An untested change point gets the safety net before any refactor: characterization tests pin observed behavior, quirks are logged separately and never silently fixed, mutation checks must kill every mutant and cover every change point, and production code stays unchanged during pinning. `RA-SN-1` is the entry gate.
- One domain per commit, surgical change scope: every changed line traces to the extraction; no cross-domain refactors, no style changes.
- Structure and behavior never share a commit: structure-only commits keep tests green with assertions unchanged; behavior changes go in separate commits; a red test mid-refactor means revert, not debug. `RA-CS-1` requires zero mixed commits.
- Dependency direction is inviolable: CLI/API route to services, services route to domain crates, no circular dependencies.
- Duplicate business logic is deleted only after both adapters pass their behavioral checks — never while the previous logic is still the verified path.
- Verification is evidence-based: missing command output is `unmeasured`, never a pass; a passing build with persistent friction is `continue`, not `done`. Re-verify at most twice per domain; a third failure stops with its evidence.
- The PDCA loop stays bounded and tool-oracled: at most two pinning attempts per change point, one mutation per pinned behavior, and the existing two re-verifications per domain; every gate is deterministic (`RA-SN-1`, `RA-1`, `RA-CS-1`, `RA-2`).
- `code-simplifier` is a caller-owned evidence source in exploration and verification. It never selects the architecture candidate, authorizes deletion, or routes back into this skill during a handoff; deferred or unexamined residual candidates keep the residual-triage checklist row `not_done`, so RA-2 returns `fail` (or `partial` when evidence is missing), never `pass`.
- Findings gathered by delegated agents are unverified until the filing agent quote-spot-checks them by grep before filing: a delegated citation, quoted expression, or audit row enters no candidate list, RDF triple, or report without its quote confirmed at the cited file:line in the tree. When a quoted expression spans a line break, grep a fragment from one side of the break or read the span; an exact-substring grep of the full quote false-negatives across the wrap.
- Real package names from the tree, never presumed CLI/API/service crates; the deletion test decides whether a module earns its keep.

