---
name: code-simplifier
description: "Read-only, behavior-preserving simplification triage: translate Anthropic's code-simplifier agent into evidence-bounded scope, candidate and proposal ledgers, with deterministic lisp gates and explicit routing to user-authorized cleanup workflows. Never edits code."
audience: user
dependencies: [essentialist, refactor-architecture, idiomatic-rust, code-review, production-readiness, verification-compression, logic, falsifiability]
---

# Code Simplifier

Read-only simplification triage for behavior-preserving cleanup. The skill
translates Anthropic's `code-simplifier` agent into a zed-kask process whose
structural features are explicit: deterministic scope and evidence gates,
probabilistic classification and proposal steps, and no direct edit
authority. It finds candidate dead or malformed code and clarity
opportunities, records what would falsify each candidate, and routes an
authorized next step to exactly one existing workflow. It never applies a
simplification itself.

## Reference models

- Fowler, *Refactoring*, 2nd ed. (2018): a behavior-preserving structural
  change; `onto_anchor` → derived `software_refactoring` (exact alias), with
  Ousterhout's deletion test and change-amplification constituents. A
  simplification that changes observable behavior is not refactoring.
- `onto_anchor` → `cso:static_analysis` for compiler/lexical evidence and
  `cso:formal_verification` for the formal-proof boundary. `dead code`
  returned `resolution: null`; this skill uses that phrase only for the
  upstream/source taxonomy and compiler diagnostic kinds, and mints no
  ontology definition for it.
- Anthropic, `code-simplifier` plugin v1.0.0, an **agent prompt**, not a
  `SKILL.md`: `anthropics/claude-plugins-official` commit
  `ceb9b72b4c4c20ad39efce780edd0aabe80ebce3`, Apache-2.0. Addy Osmani's
  `code-simplification` skill (MIT) is a secondary process source, especially
  Chesterton's Fence and one-change-at-a-time verification. See
  `references/UPSTREAM.md` and the preserved licenses.
- RepoClean (Yuan et al., 2026, arXiv:2611.30350) is a caution about
  repository-level cleanup: its abstract reports low autonomous success and
  less removal when cleanup is not explicitly requested. It is benchmark
  evidence, not a pattern authority; transfer from Python to this Rust tree
  is inferential.
- `kask/scripts/check-no-new-dead-code-allows.sh` and
  `kask/scripts/dead-code-allow-baseline.txt` are the repository's
  `allow(dead_code)`/`expect(dead_code)` ratchet. The gate detects net-new
  suppressions, not dead code: a clean baseline is not evidence that no dead
  code exists, and an existing baseline entry is a blind spot to inspect,
  not a deletion verdict.
- The Pensero dead-code guide supplies a useful dead-vs-unreachable
  distinction and static/coverage/runtime/manual triangulation. It is vendor
  material; its numerical claims are not independently verified here.

## Initial and target condition

- **Initial condition:** the user's request, the repository's actual
  conventions, an explicit path/scope, raw compiler or checker output, any
  available semantic-reference evidence, lexical/source observations, and
  the user's authority statement. Current state is measured from the tree
  and tool output, never from a model-written candidate list alone.
- **Target condition:** `CSD-1` reports `scope_valid: true`, zero malformed
  candidates and opportunities, every candidate has raw evidence and named
  limitations, `execution_decision` is `analyze_only`, and `CSD-2` returns
  `analyze_only`, `await_human`, `route`, or `stop_and_report`. A `route` is
  not an edit authorization; the selected workflow establishes its own
  authority. The run writes no source file.

## Step types (D/P labelling)

`render_template` is **D** (deterministic render) feeding **P** (model
consumption). A Lisp gate is D over supplied records, not over the truth of
those records.

| Step | Type | Oracle / critique | Authority |
|------|------|-------------------|-----------|
| D0 Scope and snapshot | D | `git`, `sha256sum`, toolchain versions, `CSD-1` scope fields | Read only |
| D1 Candidate discovery | D for raw tool capture; P for classification | rustc/clippy JSON, native checkers, `grep` as candidate input only | Suggest only |
| D2 Evidence/reachability | D when `find_references` or another named oracle ran; P for dynamic-surface assessment | `CSD-1`; missing semantic evidence stays `unverified` | No promotion to deadness by assertion |
| D3 Simplification proposal | D render feeding P judgment | `code-simplifier/proposal` contract, independent test/review oracle, `logic` claim labels | Suggest one change; never apply |
| D4 Route/authority | D | `CSD-2`, human route selection, downstream workflow's own gates | Route only; `execution_authorizations` is 0 |

## When to Use

- You need a behavior-preserving simplification pass over recently modified
  or explicitly selected code, with every suggestion tied to evidence.
- You want dead, unreachable, unused, commented-out, suppressed, or malformed
  code candidates classified without turning zero references into a deletion
  verdict.
- You need a cleanup front door that chooses one authorized downstream
  workflow instead of running a fan-out of overlapping skills.
- You need deterministic, receipt-checked ledgers for scope, evidence,
  malformed records, and routing.

## When NOT to Use

- Applying edits, deleting code, or changing public API/behavior. This skill
  is read-only; use the routed workflow after its own authority gate.
- Proving Rust behavioral equivalence, global deadness, or public-API
  safety. Tests, compiler output, references, and Lisp gates do not establish
  those properties.
- Replacing `bug-hunt`'s complexity-hotspot precompute,
  `production-readiness`'s decision-linked `replaces` removal, or
  `verification-compression`'s tombstone protocol. They serve different
  scopes; this skill does not supersede them.
- A variant/efficacy comparison. Use `experimental-design`,
  `hypothesis-testing`, and the experimentation MCP; ordinary receipts are
  regression checks, not efficacy evidence.

## Instructions

### 1. Plan and freeze scope (Plan)

1. Read `.rules`, `AGENTS.md`, and the touched project's conventions. Resolve
   the actual task scope: recently modified files are the default only when
   the user did not name a broader scope.
2. Render `code-simplifier/scope` with `task`, `repository_context`,
   `conventions`, and `recent_changes`:

   ```json
   {
     "task": "<the user's request>",
     "repository_context": {"root": "<repo root>", "base": "<verified base or null>", "paths": ["<path>"]},
     "conventions": {"rules": ["<rule>"], "style": ["<observed convention>"]},
     "recent_changes": ["<path from git status/diff>"]
   }
   ```

3. From the render's plan and real tool output, build `scope` with:
   - `snapshot`: a nonblank revision/hash identifier you actually observed;
   - `source_edits`: `0` (this skill never edits);
   - `execution_authorized`: `false`;
   - `semantic_reference_status`: `available`, `unavailable`, or `unknown`,
     established by the `idiomatic-rust` LSP preflight;
   - `semantic_reference_basis`: the observed preflight result, never a
     placeholder.

   Record `git status --short` and the selected pathspec so other sessions'
   files are not swept into the run.

### 2. Discover candidates and opportunities (Do)

1. Capture the raw checker baseline. For Rust, follow `idiomatic-rust`'s
   preflight and use its compiler-facts path (`./script/clippy -p <crate>
   --message-format=json`, or the appropriate `cargo check`/clippy command).
   Also run `bash kask/scripts/check-no-new-dead-code-allows.sh` and record
   its result. Do not treat a clean result as proof of no dead code: lint
   suppressions, `pub`, features, macros, and generated code limit what the
   compiler sees, and the allow-ratchet detects only net-new suppressions.
2. Use `grep`/`read_file` for candidate generation and for dynamic-surface
   inspection (FFI, `no_mangle`, `export_name`, `macro_export`, serde,
   `include!`, build scripts, `#[used]`, registries, string lookups,
   `unsafe`, and feature/target gates). A grep no-match is not reference
   evidence.
3. For non-Rust artifacts, use the native checker: template render/callsite
   audits, Lisp receipt checks, or shell syntax/behavior checks. Do not
   extend Rust compiler claims to Bash, Jinja2, or Lisp.
4. Render `code-simplifier/triage` with `scope`, the raw observations, and
   the source/convention context:

   ```json
   {
     "scope": {"snapshot": "<observed snapshot>", "source_edits": 0, "execution_authorized": false, "semantic_reference_status": "<status>", "semantic_reference_basis": "<observed basis>"},
     "compiler_observations": [],
     "reference_observations": [],
     "lexical_observations": [],
     "source_context": {"files": [], "dynamic_surfaces": []},
     "conventions": {"rules": [], "style": []}
   }
   ```

   It returns `candidates`, `opportunities`, `observations`, and `claims`.
   A candidate is only a record to test. A `suppressed_dead_code` record is a
   blind spot, not a deadness finding.
5. Label the claims with `logic`: a deadness explanation is normally
   `["abductive", "plausible"]` or `["inductive", "probable"]`; only a
   consequence of the declared ledger rule can be `deductive/certain`. Run
   `logic`'s LOG-1 gate when asserting labels. When two live explanations
   remain (for example, dead code versus a dynamic registration edge), use
   `falsifiability` to design a discriminating observation; do not run it
   ritually for every compiler warning.

### 3. Check the ledger (Check)

Call `lisp_eval` with **CSD-1** over `scope`, `candidates`, and
`opportunities`. The gate recomputes all counts and promotions. An
`eligible_for_proposal` result is not a deadness verdict and never an edit
authorization.

- form:

  ```lisp
  (begin
    (define nonblank (lambda (s) (and (stringp s) (not (string= s "")))))
    (define boolp (lambda (x) (or (eq x true) (eq x false))))
    (define text-of (lambda (row key) (if (stringp (assoc key row)) (assoc key row) "")))
    (define ids-of (lambda (rows) (if (is_null rows) (list) (cons (text-of (car rows) "id") (ids-of (cdr rows))))))
    (define unique (lambda (xs) (if (is_null xs) true (and (not (member (car xs) (cdr xs))) (unique (cdr xs))))))
    (define kinds (list "dead_code" "unreachable_code" "unused_import" "commented_out" "suppressed_dead_code"))
    (define channels (list "rustc" "lsp_references" "grep" "source_inspection" "coverage" "human"))
    (define results (list "reported" "zero_references" "references_found" "matches" "no_matches" "complete" "incomplete"))
    (define opportunity-kinds (list "complexity" "naming" "duplication" "abstraction"))
    (define string-list (lambda (xs) (if (is_null xs) true (and (stringp (car xs)) (string-list (cdr xs))))))
    (define valid-evidence (lambda (e) (and (listp e) (member (assoc "channel" e) channels) (member (assoc "result" e) results))))
    (define all-valid-evidence (lambda (es) (if (is_null es) true (and (valid-evidence (car es)) (all-valid-evidence (cdr es))))))
    (define valid-candidate (lambda (c) (and (listp c)
      (nonblank (assoc "id" c))
      (member (assoc "kind" c) kinds)
      (nonblank (assoc "file" c))
      (numberp (assoc "line" c)) (>= (assoc "line" c) 1)
      (boolp (assoc "public" c))
      (boolp (assoc "surface_assessment_complete" c))
      (listp (assoc "dynamic_surfaces" c)) (string-list (assoc "dynamic_surfaces" c))
      (listp (assoc "evidence" c)) (not (is_null (assoc "evidence" c))) (all-valid-evidence (assoc "evidence" c)))))
    (define valid-opportunity (lambda (o) (and (listp o)
      (nonblank (assoc "id" o))
      (member (assoc "kind" o) opportunity-kinds)
      (nonblank (assoc "file" o))
      (numberp (assoc "line" o)) (>= (assoc "line" o) 1)
      (nonblank (assoc "evidence" o))
      (nonblank (assoc "convention" o))
      (member (assoc "behavior_risk" o) (list "low" "medium" "high"))
      (nonblank (assoc "proposal" o)))))
    (define invalid-opportunities (lambda (os) (if (is_null os) 0 (+ (if (valid-opportunity (car os)) 0 1) (invalid-opportunities (cdr os))))))
    (define compiler-any (lambda (es) (if (is_null es) false (or (and (string= (assoc "channel" (car es)) "rustc") (string= (assoc "result" (car es)) "reported")) (compiler-any (cdr es))))))
    (define lsp-clear (lambda (es) (if (is_null es) false (or (and (string= (assoc "channel" (car es)) "lsp_references") (string= (assoc "result" (car es)) "zero_references")) (lsp-clear (cdr es))))))
    (define promotion-of (lambda (c status) (cond
      ((not (valid-candidate c)) "invalid")
      ((not (eq (assoc "public" c) false)) "unverified")
      ((not (eq (assoc "surface_assessment_complete" c) true)) "unverified")
      ((not (is_null (assoc "dynamic_surfaces" c))) "unverified")
      ((not (string= status "available")) "unverified")
      ((not (compiler-any (assoc "evidence" c))) "unverified")
      ((not (lsp-clear (assoc "evidence" c))) "unverified")
      (t "eligible_for_proposal"))))
    (define promotions-of (lambda (cs status) (if (is_null cs) (list) (cons (list (assoc "id" (car cs)) (promotion-of (car cs) status)) (promotions-of (cdr cs) status)))))
    (define count-promotion (lambda (cs status wanted) (if (is_null cs) 0 (+ (if (string= (promotion-of (car cs) status) wanted) 1 0) (count-promotion (cdr cs) status wanted)))))
    (define candidates-list (if (listp candidates) candidates (list)))
    (define opportunities-list (if (listp opportunities) opportunities (list)))
    (define scope-valid (and
      (listp candidates)
      (listp opportunities)
      (unique (ids-of candidates-list))
      (unique (ids-of opportunities-list))
      (nonblank (assoc "snapshot" scope))
      (numberp (assoc "source_edits" scope)) (= (assoc "source_edits" scope) 0)
      (eq (assoc "execution_authorized" scope) false)
      (member (assoc "semantic_reference_status" scope) (list "available" "unavailable" "unknown"))
      (nonblank (assoc "semantic_reference_basis" scope))))
    (list
      (list "scope_valid" scope-valid)
      (list "candidate_count" (length candidates-list))
      (list "promotions" (if scope-valid (promotions-of candidates-list (assoc "semantic_reference_status" scope)) (list)))
      (list "unverified_count" (if scope-valid (count-promotion candidates-list (assoc "semantic_reference_status" scope) "unverified") 0))
      (list "eligible_count" (if scope-valid (count-promotion candidates-list (assoc "semantic_reference_status" scope) "eligible_for_proposal") 0))
      (list "invalid_count" (if scope-valid (count-promotion candidates-list (assoc "semantic_reference_status" scope) "invalid") 0))
      (list "opportunity_count" (length opportunities-list))
      (list "invalid_opportunity_count" (if scope-valid (invalid-opportunities opportunities-list) 0))
      (list "execution_decision" "analyze_only")
      (list "execution_authorizations" 0)))
  ```

- env: `{ "scope": <step 1 scope>, "candidates": <triage candidates>, "opportunities": <triage opportunities> }`.
  `scope_valid` is false when the scope is not read-only. A candidate is
  `invalid` when malformed; otherwise it remains `unverified` unless it is
  private, its surface assessment is complete, it has no dynamic surfaces,
  semantic references are available with a zero-reference result, and a
  compiler reported it. Even then it is only `eligible_for_proposal`.
- receipts:

  ```lisp-receipts
  {"gate":"CSD-1","case":"semantic-unavailable-stays-unverified","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":false,"semantic_reference_status":"unavailable","semantic_reference_basis":"no language server"},"candidates":[{"id":"dead_private","kind":"dead_code","file":"fixture.rs","line":10,"public":false,"surface_assessment_complete":true,"dynamic_surfaces":[],"evidence":[{"channel":"rustc","result":"reported","code":"dead_code"}]}],"opportunities":[]},"expected":{"scope_valid":true,"candidate_count":1,"promotions":{"dead_private":"unverified"},"unverified_count":1,"eligible_count":0,"invalid_count":0,"opportunity_count":0,"invalid_opportunity_count":0,"execution_decision":"analyze_only","execution_authorizations":0}}
  {"gate":"CSD-1","case":"complete-private-promotes-but-analyze-only","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":false,"semantic_reference_status":"available","semantic_reference_basis":"synthetic gate case"},"candidates":[{"id":"c1","kind":"dead_code","file":"fixture.rs","line":10,"public":false,"surface_assessment_complete":true,"dynamic_surfaces":[],"evidence":[{"channel":"rustc","result":"reported","code":"dead_code"},{"channel":"lsp_references","result":"zero_references"}]}],"opportunities":[]},"expected":{"scope_valid":true,"candidate_count":1,"promotions":{"c1":"eligible_for_proposal"},"unverified_count":0,"eligible_count":1,"invalid_count":0,"opportunity_count":0,"invalid_opportunity_count":0,"execution_decision":"analyze_only","execution_authorizations":0}}
  {"gate":"CSD-1","case":"public-api-stays-unverified","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":false,"semantic_reference_status":"available","semantic_reference_basis":"synthetic gate case"},"candidates":[{"id":"pub","kind":"dead_code","file":"fixture.rs","line":1,"public":true,"surface_assessment_complete":true,"dynamic_surfaces":[],"evidence":[{"channel":"rustc","result":"reported"},{"channel":"lsp_references","result":"zero_references"}]}],"opportunities":[]},"expected":{"scope_valid":true,"candidate_count":1,"promotions":{"pub":"unverified"},"unverified_count":1,"eligible_count":0,"invalid_count":0,"opportunity_count":0,"invalid_opportunity_count":0,"execution_decision":"analyze_only","execution_authorizations":0}}
  {"gate":"CSD-1","case":"dynamic-surface-stays-unverified","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":false,"semantic_reference_status":"available","semantic_reference_basis":"synthetic gate case"},"candidates":[{"id":"dyn","kind":"dead_code","file":"fixture.rs","line":2,"public":false,"surface_assessment_complete":true,"dynamic_surfaces":["serde"],"evidence":[{"channel":"rustc","result":"reported"},{"channel":"lsp_references","result":"zero_references"}]}],"opportunities":[]},"expected":{"scope_valid":true,"candidate_count":1,"promotions":{"dyn":"unverified"},"unverified_count":1,"eligible_count":0,"invalid_count":0,"opportunity_count":0,"invalid_opportunity_count":0,"execution_decision":"analyze_only","execution_authorizations":0}}
  {"gate":"CSD-1","case":"grep-only-stays-unverified","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":false,"semantic_reference_status":"available","semantic_reference_basis":"synthetic gate case"},"candidates":[{"id":"grep","kind":"dead_code","file":"fixture.rs","line":3,"public":false,"surface_assessment_complete":true,"dynamic_surfaces":[],"evidence":[{"channel":"grep","result":"no_matches"}]}],"opportunities":[]},"expected":{"scope_valid":true,"candidate_count":1,"promotions":{"grep":"unverified"},"unverified_count":1,"eligible_count":0,"invalid_count":0,"opportunity_count":0,"invalid_opportunity_count":0,"execution_decision":"analyze_only","execution_authorizations":0}}
  {"gate":"CSD-1","case":"malformed-candidate-invalid","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":false,"semantic_reference_status":"available","semantic_reference_basis":"synthetic gate case"},"candidates":[{"id":"bad","kind":"dead_code","file":"fixture.rs","line":0,"public":false,"surface_assessment_complete":true,"dynamic_surfaces":[],"evidence":[]}],"opportunities":[]},"expected":{"scope_valid":true,"candidate_count":1,"promotions":{"bad":"invalid"},"unverified_count":0,"eligible_count":0,"invalid_count":1,"opportunity_count":0,"invalid_opportunity_count":0,"execution_decision":"analyze_only","execution_authorizations":0}}
  {"gate":"CSD-1","case":"invalid-opportunity-counted","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":false,"semantic_reference_status":"unavailable","semantic_reference_basis":"test"},"candidates":[],"opportunities":[{"id":"o1","kind":"complexity","file":"fixture.rs","line":2,"evidence":"nested condition","convention":"guard clauses","behavior_risk":"low"}]},"expected":{"scope_valid":true,"candidate_count":0,"promotions":[],"unverified_count":0,"eligible_count":0,"invalid_count":0,"opportunity_count":1,"invalid_opportunity_count":1,"execution_decision":"analyze_only","execution_authorizations":0}}
  {"gate":"CSD-1","case":"execution-authorized-scope-invalid","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":true,"semantic_reference_status":"available","semantic_reference_basis":"synthetic gate case"},"candidates":[],"opportunities":[]},"expected":{"scope_valid":false,"candidate_count":0,"promotions":[],"unverified_count":0,"eligible_count":0,"invalid_count":0,"opportunity_count":0,"invalid_opportunity_count":0,"execution_decision":"analyze_only","execution_authorizations":0}}
  {"gate":"CSD-1","case":"duplicate-candidate-id-invalidates-scope","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":false,"semantic_reference_status":"available","semantic_reference_basis":"test"},"candidates":[{"id":"dup","kind":"dead_code","file":"fixture.rs","line":1,"public":false,"surface_assessment_complete":true,"dynamic_surfaces":[],"evidence":[{"channel":"rustc","result":"reported"},{"channel":"lsp_references","result":"zero_references"}]},{"id":"dup","kind":"dead_code","file":"fixture.rs","line":2,"public":false,"surface_assessment_complete":true,"dynamic_surfaces":[],"evidence":[{"channel":"rustc","result":"reported"},{"channel":"lsp_references","result":"zero_references"}]}],"opportunities":[]},"expected":{"scope_valid":false,"candidate_count":2,"promotions":[],"unverified_count":0,"eligible_count":0,"invalid_count":0,"opportunity_count":0,"invalid_opportunity_count":0,"execution_decision":"analyze_only","execution_authorizations":0}}
  {"gate":"CSD-1","case":"non-list-candidates-fail-closed","env":{"scope":{"snapshot":"sha256:test","source_edits":0,"execution_authorized":false,"semantic_reference_status":"available","semantic_reference_basis":"test"},"candidates":"oops","opportunities":[]},"expected":{"scope_valid":false,"candidate_count":0,"promotions":[],"unverified_count":0,"eligible_count":0,"invalid_count":0,"opportunity_count":0,"invalid_opportunity_count":0,"execution_decision":"analyze_only","execution_authorizations":0}}
  ```

If `invalid_count` or `invalid_opportunity_count` is nonzero, fix the
records and re-run. At most two re-entries; then stop with the named
malformed records. Unverified candidates are not retried without new
evidence.

### 4. Propose at most one simplification (Do)

For one `opportunities` row only, render `code-simplifier/proposal` with the
row, exact source context, conventions, test context, and scope:

```json
{
  "opportunity": {"id": "<id>", "kind": "<kind>", "file": "<path>", "line": 1, "evidence": "<verbatim>", "convention": "<convention>", "behavior_risk": "low|medium|high", "proposal": "<proposal>"},
  "source_context": {"before": "<exact text>", "after": "<exact text>"},
  "conventions": {"rules": [], "style": []},
  "test_context": {"existing_tests": [], "baseline": "<observed baseline>"},
  "scope": {"snapshot": "<observed snapshot>", "source_edits": 0, "execution_authorized": false, "semantic_reference_status": "<status>", "semantic_reference_basis": "<observed basis>"}
}
```

The proposal must preserve behavior, name an independent oracle and a
falsifier, and fit the surrounding conventions. It is a review artifact,
not an edit. Removal candidates do not get a direct-edit proposal here;
they route to a workflow that can establish behavior and authority.

### 5. Route once (Act)

Call `lisp_eval` with **CSD-2**. `selected_workflow` is the user's explicit
choice from `essentialist`, `refactor-architecture`, `code-review`,
`production-readiness`, `verification-compression`, or `analyze_only`;
`user_authorized` records only that explicit route choice.

- form:

  ```lisp
  (begin
    (define routes (list "essentialist" "refactor-architecture" "code-review" "production-readiness" "verification-compression"))
    (define boolp (lambda (x) (or (eq x true) (eq x false))))
    (define valid-counts (and (numberp invalid_count) (>= invalid_count 0) (numberp invalid_opportunity_count) (>= invalid_opportunity_count 0) (numberp reentries) (>= reentries 0) (<= reentries 2) (stringp selected_workflow) (boolp user_authorized)))
    (define issues (if (and (numberp invalid_count) (numberp invalid_opportunity_count)) (+ invalid_count invalid_opportunity_count) -1))
    (cond
      ((not (eq scope_valid true)) (list "fix_inputs" "scope"))
      ((not valid-counts) (list "fix_inputs" "counts"))
      ((> issues 0) (if (>= reentries 2) (list "stop_and_report" "invalid_inputs") (list "fix_inputs" "ledger")))
      ((string= selected_workflow "analyze_only") (list "analyze_only" "none"))
      ((not (member selected_workflow routes)) (list "await_human" "choose_workflow"))
      ((not (eq user_authorized true)) (list "await_human" "authorize_route"))
      (t (list "route" selected_workflow))))
  ```

- env: `{ "scope_valid": <CSD-1 scope_valid>, "invalid_count": <CSD-1 invalid_count>, "invalid_opportunity_count": <CSD-1 invalid_opportunity_count>, "reentries": <0..2>, "selected_workflow": <user choice>, "user_authorized": <bool> }`.
- receipts:

  ```lisp-receipts
  {"gate":"CSD-2","case":"analyze-only","env":{"scope_valid":true,"invalid_count":0,"invalid_opportunity_count":0,"reentries":0,"selected_workflow":"analyze_only","user_authorized":false},"expected":["analyze_only","none"]}
  {"gate":"CSD-2","case":"route-needs-explicit-choice","env":{"scope_valid":true,"invalid_count":0,"invalid_opportunity_count":0,"reentries":0,"selected_workflow":"essentialist","user_authorized":false},"expected":["await_human","authorize_route"]}
  {"gate":"CSD-2","case":"authorized-route","env":{"scope_valid":true,"invalid_count":0,"invalid_opportunity_count":0,"reentries":0,"selected_workflow":"essentialist","user_authorized":true},"expected":["route","essentialist"]}
  {"gate":"CSD-2","case":"invalid-scope-fixes-input","env":{"scope_valid":false,"invalid_count":0,"invalid_opportunity_count":0,"reentries":0,"selected_workflow":"analyze_only","user_authorized":false},"expected":["fix_inputs","scope"]}
  {"gate":"CSD-2","case":"invalid-ledger-reenters","env":{"scope_valid":true,"invalid_count":1,"invalid_opportunity_count":0,"reentries":0,"selected_workflow":"essentialist","user_authorized":true},"expected":["fix_inputs","ledger"]}
  {"gate":"CSD-2","case":"invalid-ledger-stops-at-bound","env":{"scope_valid":true,"invalid_count":1,"invalid_opportunity_count":0,"reentries":2,"selected_workflow":"essentialist","user_authorized":true},"expected":["stop_and_report","invalid_inputs"]}
  {"gate":"CSD-2","case":"malformed-count-types-fix-input","env":{"scope_valid":true,"invalid_count":"oops","invalid_opportunity_count":0,"reentries":0,"selected_workflow":"essentialist","user_authorized":false},"expected":["fix_inputs","counts"]}
  ```

`route` names one workflow and stops this skill; it is not permission to
edit. `await_human` asks the named question. `fix_inputs` re-enters step 1
(scope) or step 3 (ledger). `stop_and_report` reports the remaining malformed
records. Never fan out to multiple downstream skills in one run.

### 6. Report (Act)

Report the upstream source and commit, scope, raw checker/reference
limitations, candidate statuses, opportunities, the optional single
proposal, the CSD-1/CSD-2 results, and the route or stop reason. State
plainly that no source file changed. Distinguish compiler facts, semantic
reference evidence, lexical observations, model judgments, and unverified
unknowns. A candidate with no references is not thereby dead; a green test
suite is not thereby behavior preservation.

## Source-step translation ledger

The six source process steps are mapped in source order; unresolved concepts
are separate annotations and do not count as step coverage.

| Source step | Status | zed-kask target |
|-------------|--------|-----------------|
| S1 Identify recently modified code sections | mapped | Step 1: scope/snapshot |
| S2 Analyze opportunities to improve elegance and consistency | mapped | Step 2: candidate/opportunity discovery + triage |
| S3 Apply project-specific best practices and coding standards | mapped | Steps 1–2: `.rules`/`AGENTS.md`/observed conventions |
| S4 Ensure all functionality remains unchanged | mapped | Steps 3–4: evidence gate + proposal oracle; execution remains downstream |
| S5 Verify the refined code is simpler and more maintainable | mapped | Step 5: route to the workflow with the real verification oracle |
| S6 Document only significant changes that affect understanding | mapped | Step 6: evidence/change report; no change is applied here |

Unresolved concepts:

- `[unresolved: no kask equivalent for model: opus runtime selection]` —
  runtime model selection belongs to agent configuration, not this skill.
- `[unresolved: no kask equivalent for autonomous proactive edit authority]`
  — the source's proactive edit stance is deliberately not translated into
  authority; zed-kask requires explicit user delegation.
- `[unresolved: no kask equivalent for ES-module/React-specific examples]`
  — the target is Rust-first and project-convention driven; examples are not
  universal rules.

The source's `CLAUDE.md` convention source is translated to `.rules`,
`AGENTS.md`, and observed local conventions. The source's "recently
modified" default is retained only as a scope default, never as edit
authorization.

## Where the other methods earn their place

- **Logic:** bounds the certainty of candidate claims; LOG-1 rejects a
  deadness claim labeled `certain` from inductive or abductive evidence.
- **Falsifiability:** used only for a contested candidate with two or more
  live explanations and an available discriminating observation.
- **Lean:** `not_applicable` in this version. A Lean proof of a finite gate
  model would not establish Rust reachability, behavior preservation, public
  API compatibility, or human authority. Invoke `lean-prover` only if a
  future finite state-machine invariant is precise enough that its proof
  changes the design, and keep the production gate matched to that model.
- **Task breakdown / kata / skill maintenance:** authoring and later
  improvement use vertical slices, predeclared checks, and measured PDCA
  cycles. A structural or functional check is not an efficacy experiment;
  variant comparisons use the experimentation MCP lifecycle.

## Run-output contract

Write run output to the effective
`{artifacts_dir}/skills/code-simplifier/{date}-{run}/` with a
`manifest.json` containing the scope, raw tool provenance, candidate and
opportunity ledgers, CSD-1/CSD-2 results, proposal (if any), route, and
limitations. Keep transient captures there and remove them when the report
is complete; retain only evidence the report references. Follow
`kask/docs/architecture/standardized-artifact-storage.md`; never write run
output into `.agents/skills/` or `kask/registry/templates/`.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `scope.j2` | Plan one read-only simplification scope: identify recently modified or explicitly selected code, freeze the snapshot and conventions, record the build/API/authority matrix and unknowns, and emit the scope-plan inputs for the ledger gate. |
| `triage.j2` | Classify raw compiler, reference, lexical and source observations into candidate and simplification-opportunity records with provenance, dynamic-surface assessment and claim labels; never emit a deadness verdict or execution authorization. |
| `proposal.j2` | Turn one triaged simplification opportunity into a single reviewable, behavior-preserving proposal with project-convention fit, an independent oracle and a falsifier; do not apply it. |

Render with `render_template` using the template ref
`code-simplifier/<name>` and the complete context block at the call point.

## Regression case

- `bash kask/scripts/check-skill-lisp-forms.sh` evaluates the CSD-1 and
  CSD-2 receipts above. The cases cover unavailable semantic references,
  complete private evidence, public API, dynamic surfaces, grep-only
  evidence, malformed candidates/opportunities, read-only scope, route
  authorization, and the two-re-entry bound.
- The predeclared functional trial is `references/trial-fixture.rs` with
  `references/trial-expected.json`: compile the fixture with
  `rustc --edition=2021 --crate-type=lib --emit=metadata -D warnings`, then
  run CSD-1 over the ledger and CSD-2 with `selected_workflow` set to
  `analyze_only`. The observed result is three compiler diagnostics (one
  `dead_code` for `dead_private`, one for `unreachable_private`, and one
  `unreachable_code`), both candidates `unverified` while `find_references`
  is unavailable, no source-file change, and `analyze_only` with zero
  execution authorizations. This is a functional check of fail-closed
  behavior, not a cleanup efficacy claim.
- Structural checks: `bash kask/scripts/check-skill-artifact-hygiene.sh`,
  `bash kask/scripts/audit/skill-corpus-prescreen.sh`,
  `bash kask/scripts/audit/skill-corpus-contract-audit.sh`,
  `bash kask/scripts/audit/skill-corpus-callsite-audit.sh`,
  `bash kask/scripts/audit/skill-corpus-s9-s10-sweep.sh`,
  `bash kask/scripts/check-no-new-dead-code-allows.sh`, and
  `cargo test -p agent --lib corpus_`.

## Constraints

- Read-only: `source_edits` is 0, `execution_authorized` is false, and
  `execution_authorizations` is 0 in every run. This skill never edits code,
  tests, templates, configuration, or documentation.
- A compiler diagnostic, grep match, coverage hole, allow-baseline entry, or
  zero-reference result is candidate evidence, not a deletion verdict. Never
  substitute `grep` for `find_references`; unavailable semantic evidence
  stays `unverified`. Never add `#[allow(dead_code)]` or
  `#[expect(dead_code)]` to silence a candidate; baseline changes require
  their own justification and review.
- Public API, re-exports, FFI, macros, serde/persisted data, features,
  targets, build scripts, generated code, trait objects, test-only helpers,
  linker/registration attributes, runtime string registries, and `unsafe`
  require their own compatibility analysis. Unknown surfaces stay
  unverified.
- One primary downstream workflow per run. Never fan out delegates, merge
  their verdicts, or override a delegate's `blocked`, `unverified`, or
  `stop_bound` result.
- A proposal is not an edit. At most one simplification opportunity is
  elaborated per run, and removal candidates route without a direct-edit
  proposal.
- Two ledger re-entries is the bound. Missing evidence is not retried as
  though it were a malformed record.
- Lean is not a code-equivalence oracle; do not add a proof obligation just
  because the tool is available.
- No bug-hunt, production-readiness, or verification-compression surface is
  removed by this skill. If a later version truly supersedes one, remove it
  in that change with its tests and documentation, per `.rules` P5.5.
