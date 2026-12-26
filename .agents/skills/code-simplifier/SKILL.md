---
name: code-simplifier
description: "Read-only, behavior-preserving simplification triage: translate Anthropic's code-simplifier agent into evidence-bounded scope, candidate and proposal ledgers, with deterministic lisp gates and explicit routing to user-authorized cleanup workflows. Never edits code."
audience: user
dependencies: [essentialist, idiomatic-rust, logic, falsifiability, listening, skill-maintenance]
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
- `references/techniques.json` is the versioned technique registry: each
  source has provenance/version/license metadata, and each technique records
  its claim, applicability, oracle, limitations, status, review dates, and
  evidence. `CSD-3` checks registry integrity, not source truth. New sources
  enter as `candidate`; adoption requires local evidence and an
  operator-accepted `skill-maintenance` proposal.

## Initial and target condition

- **Initial condition:** the user's request, the repository's actual
  conventions, an explicit path/scope, raw compiler or checker output, any
  available semantic-reference evidence, lexical/source observations, and
  the user's authority statement. Current state is measured from the tree
  and tool output, never from a model-written candidate list alone.
- **Target condition:** `CSD-1` reports `scope_valid: true`, zero malformed
  candidates and opportunities, every candidate has raw evidence and named
  limitations, `execution_decision` is `analyze_only`, and `CSD-2` returns
  `analyze_only`, `await_human`, `route`, or `stop_and_report` (a fifth
  `fix_inputs` loops back to repair inputs). A `route` is
  not an edit authorization; the selected workflow establishes its own
  authority. A caller-owned handoff instead returns the ledger to its named
  caller with `execution_authorizations: 0`; it never routes. A technique
  refresh emits candidates only and leaves canonical files unchanged. The
  run writes no source file.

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
| D5 Caller handoff / technique refresh | D render feeding P judgment | `code-simplifier/handoff` and `technique-refresh` contracts; `CSD-3`; research ledger; `skill-maintenance` proposal | Return to caller; emit candidates only; never adopt or edit |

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
- A caller workflow (`production-readiness`, `refactor-architecture`, or
  `code-review`) needs a read-only simplification ledger without surrendering
  its own decision gate.
- A technique source needs to be evaluated for the registry; the refresh run
  emits candidates and a proposal, never a canonical edit.

## When NOT to Use

- Applying edits, deleting code, or changing public API/behavior. This skill
  is read-only; use the routed workflow after its own authority gate.
- Proving Rust behavioral equivalence, global deadness, or public-API
  safety. Tests, compiler output, references, and Lisp gates do not establish
  those properties.
- Simplifying performance-critical or hot-path code where a "simpler" form
  could regress allocations, latency, or throughput without benchmark
  evidence (use `gpui-bench` or profiling before proposing hot-path rewrites).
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
   evidence. Before classifying unusual code as a simplification or removal
   candidate, apply Chesterton's Fence: inspect `git --no-pager blame` /
   commit history to see whether it encodes a platform constraint,
   workaround, or performance requirement; if the original reason is unclear,
   record that unknown rather than assuming accidental complexity.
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

The proposal must preserve behavior, account for Chesterton's Fence (why the
current form exists), name an independent oracle and a falsifier (including
any existing test needing modification to pass, or a hot-path regression),
and fit the surrounding conventions. It is a review artifact, not an edit.
Removal candidates do not get a direct-edit proposal here; they route to a
workflow that can establish behavior and authority.

### 5. Route once (Act)

Call `lisp_eval` with **CSD-2**. `selected_workflow` is the user's explicit
choice from `essentialist`, `refactor-architecture`, `code-review`,
`production-readiness`, `verification-compression`, or `analyze_only`;
`user_authorized` records only that explicit route choice. Before routing,
confirm the selected workflow is installed; if a target is missing, report the
named gap and stop for the human (CSD-2 performs no installation check). Route
targets are runtime integrations,
not hard dependencies, so caller-owned consumers can depend on this skill
without a dependency cycle. A caller-owned handoff skips this step entirely.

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

### 7. Caller-owned handoff (Act)

When `production-readiness`, `refactor-architecture`, or `code-review`
invokes this skill with `caller-owned handoff for <caller>`:

1. Accept the caller's `scope`, raw compiler/reference/lexical observations,
   `authority_context`, and optional request for one proposal. The caller
   supplies the paths and authority; this skill does not widen scope.
2. Run steps 1–3 (scope, discovery, CSD-1) and, only when requested, step 4
   for one opportunity. Do **not** run step 5 or CSD-2. Do not invoke the
   caller or any other skill.
3. Render `code-simplifier/handoff` with `caller`, `scope`, the triage
   ledger, the CSD-1 result, `authority_context`, and the optional proposal:

   ```json
   {
     "caller": "production-readiness | refactor-architecture | code-review",
     "scope": {"snapshot": "<observed snapshot>", "source_edits": 0, "execution_authorized": false, "semantic_reference_status": "<status>", "semantic_reference_basis": "<observed basis>"},
     "triage": {"candidates": [], "opportunities": [], "observations": [], "claims": []},
     "csd1": {},
     "authority_context": {"caller_gate": "<the caller's decision rule>"},
     "proposal": null
   }
   ```

4. Return the handoff envelope and stop. `execution_authorizations` is 0
   and the handoff field is `return_to_caller`. The caller owns
   interpretation, action, and verdict. `eligible_for_proposal` is not a
   deadness verdict; a caller may not copy a candidate into its own gate
   without that gate's required evidence.

### 8. Refresh the technique registry (proposal-only)

Run this loop only on operator request, at gemba-walk cadence, or when a
registered source changes. It has no background scheduler and never edits a
canonical skill or registry.

1. Read `references/techniques.json`. Select at most five sources that are
   due for review, newly registered by the operator, or named by a
   `listening` session. A source's age alone is not evidence that it is
   stale or current.
2. Gather evidence with `listening` over operator-authorized posts, or open
   a research run and use `web_search`, `web_extract`, and `resolve_paper`.
   Record the run ID, source URL, version/commit, retrieval date, and
   license. Annotate the run's source verification states; do not treat a
   search snippet as a verified claim.
3. Render `code-simplifier/technique-refresh` with the source batch, current
   registry, repository context, fixed-task evidence, and review dates:

   ```json
   {
     "source_batch": [{"id": "<id>", "title": "<title>", "url": "<url>", "version": "<version>", "license": "<license or unknown>", "excerpt": "<relevant excerpt>", "retrieved_at": "<date>"}],
     "current_registry": {},
     "repo_context": {"languages": ["Rust"], "conventions": ["<observed convention>"]},
     "task_evidence": [{"task": "<fixed task>", "observation": "<observed result>", "oracle": "<oracle>"}],
     "review_dates": {"last_reviewed": "<date>", "review_after": "<date>"}
   }
   ```

4. Validate candidate records before filing. Write the refresh output to
   `<run>/refresh.json` and the current registry to
   `<run>/current-registry.json`, then run:

   ```bash
   jq -e 'all(.candidate_techniques[]; .status == "candidate") and
     all(.candidate_techniques[];
       (.applicability | length > 0) and (.evidence | length > 0))' \
     <run>/refresh.json
   jq -n --slurpfile current <run>/current-registry.json \
     --slurpfile refresh <run>/refresh.json \
     '$current[0]
       | .sources += $refresh[0].candidate_sources
       | .techniques += $refresh[0].candidate_techniques' \
     > <run>/merged-registry.json
   jq -c '{registry: .}' <run>/merged-registry.json > <run>/merged-env.json
   ```

   The first `jq` fails if a candidate is not `candidate`, has empty
   applicability, or has empty evidence. The merge fails later under
   **CSD-3** on duplicate source IDs, unknown source references, or a
   candidate source with missing metadata. `rejected_techniques` and
   `refresh_report.rejected_sources` preserve the rejection reasons.
   Anchor load-bearing domain terms with `onto_anchor`; a null resolution
   stays untagged. Missing version, license, or provenance blocks
   adoption, not candidacy.
5. Trial a candidate on fixed tasks before proposing adoption. Structural
   checks and fixtures are regression evidence, not efficacy evidence. Any
   variant/efficacy comparison uses `experimental-design`,
   `hypothesis-testing`, and the experimentation MCP lifecycle.
6. File a `skill-maintenance` proposal with the exact registry/skill diff,
   evidence, limits, and open falsifiers. The operator accepts or rejects it
   in the gemba walk; an accepted diff is applied and verified separately.
   Retire or supersede a technique in that same accepted change when it is
   replaced, with its evidence and guidance removed.

Bound: one source batch (at most five sources) and at most one proposal per
run. Stop on missing provenance, an unavailable oracle, or a source whose
claims cannot be checked.

**CSD-3 — technique registry integrity** (D; checks shape and references,
not source truth):

- form:

  ```lisp
  (begin
    (define nonblank (lambda (s) (and (stringp s) (not (string= s "")))))
    (define id-of (lambda (r) (if (listp r) (assoc "id" r) "")))
    (define ids-of (lambda (xs) (if (is_null xs) (list) (cons (id-of (car xs)) (ids-of (cdr xs))))))
    (define unique (lambda (xs) (if (is_null xs) true (and (not (member (car xs) (cdr xs))) (unique (cdr xs))))))
    (define strings (lambda (xs) (if (is_null xs) true (and (nonblank (car xs)) (strings (cdr xs))))))
    (define local-reference (lambda (s) (and (nonblank s) (not (starts-with "http://" s)) (not (starts-with "https://" s)) (not (starts-with "source-only:" s)))))
    (define local-references (lambda (xs) (if (is_null xs) true (and (local-reference (car xs)) (local-references (cdr xs))))))
    (define sources (if (and (listp registry) (listp (assoc "sources" registry))) (assoc "sources" registry) (list)))
    (define techniques (if (and (listp registry) (listp (assoc "techniques" registry))) (assoc "techniques" registry) (list)))
    (define source-ids (ids-of sources))
    (define technique-ids (ids-of techniques))
    (define known-source (lambda (id) (member id source-ids)))
    (define sources-known (lambda (xs) (if (is_null xs) true (and (known-source (car xs)) (sources-known (cdr xs))))))
    (define unknown-text (lambda (s) (or (not (nonblank s)) (starts-with "unknown" s) (starts-with "Unknown" s))))
    (define collect-unknown-metadata (lambda (ss) (if (is_null ss) (list) (let ((s (car ss))) (if (or (unknown-text (assoc "version" s)) (unknown-text (assoc "license" s))) (cons (id-of s) (collect-unknown-metadata (cdr ss))) (collect-unknown-metadata (cdr ss)))))))
    (define unknown-metadata-ids (collect-unknown-metadata sources))
    (define source-metadata-known (lambda (id) (not (member id unknown-metadata-ids))))
    (define sources-metadata-known (lambda (xs) (if (is_null xs) true (and (source-metadata-known (car xs)) (sources-metadata-known (cdr xs))))))
    (define valid-source (lambda (s)
      (if (not (listp s)) false
        (let ((id (id-of s))
              (title (assoc "title" s))
              (url (assoc "url" s))
              (version (assoc "version" s))
              (license (assoc "license" s)))
          (and (nonblank id) (nonblank title) (nonblank url)
               (nonblank version) (nonblank license))))))
    (define sources-ok (lambda (ss) (if (is_null ss) true (and (valid-source (car ss)) (sources-ok (cdr ss))))))
    (define valid-technique (lambda (t)
      (if (not (listp t)) false
        (let ((id (id-of t))
              (name (assoc "name" t))
              (sids (assoc "source_ids" t))
              (claim (assoc "claim" t))
              (applicability (assoc "applicability" t))
              (oracle (assoc "oracle" t))
              (limitations (assoc "limitations" t))
              (status (assoc "status" t))
              (reviewed (assoc "last_reviewed" t))
              (review-after (assoc "review_after" t))
              (evidence (assoc "evidence" t)))
          (and (nonblank id) (nonblank name)
               (listp sids) (not (is_null sids)) (strings sids)
               (sources-known sids)
               (nonblank claim)
               (listp applicability) (not (is_null applicability)) (strings applicability)
               (listp oracle) (not (is_null oracle)) (strings oracle)
               (listp limitations) (not (is_null limitations)) (strings limitations)
               (member status (list "candidate" "adopted" "retired"))
               (nonblank reviewed) (nonblank review-after)
               (listp evidence) (not (is_null evidence)) (strings evidence)
               (if (string= status "adopted")
                   (and (not (is_null evidence))
                        (local-references evidence)
                        (sources-metadata-known sids))
                   true))))))
    (define techniques-ok (lambda (ts) (if (is_null ts) true (and (valid-technique (car ts)) (techniques-ok (cdr ts))))))
    (define policy-ok (lambda ()
      (if (and (listp registry) (listp (assoc "review_policy" registry)))
          (let ((p (assoc "review_policy" registry)))
            (and (numberp (assoc "default_review_after_days" p))
                 (>= (assoc "default_review_after_days" p) 1)
                 (nonblank (assoc "adoption" p))
                 (nonblank (assoc "efficacy" p))))
          false)))
    (and (listp registry)
         (numberp (assoc "schema_version" registry))
         (= (assoc "schema_version" registry) 1)
         (policy-ok)
         (listp (assoc "sources" registry))
         (not (is_null (assoc "sources" registry)))
         (sources-ok sources)
         (unique source-ids)
         (listp (assoc "techniques" registry))
         (not (is_null (assoc "techniques" registry)))
         (techniques-ok techniques)
         (unique technique-ids)))
  ```

- env: `{ "registry": <parsed references/techniques.json> }`. Call
  `lisp_eval` with `max_steps: 150000`: the full 16-technique registry passes
  at 120k, so 150k leaves headroom; re-measure as the registry grows.
  `true` means `schema_version: 1`, a complete `review_policy`, unique
  source/technique ids, required source metadata, known source references,
  non-empty `applicability`, `oracle`, `limitations`, and `evidence` for
  every technique, valid status, and — for `adopted` — known version and
  license plus non-empty local evidence. Candidate evidence may be a
  `source-only:` locator; external URLs do not satisfy adoption evidence.
  It does not authenticate a source, prove a claim, or establish that a
  technique is effective.
- receipts:

  ```lisp-receipts
  {"gate":"CSD-3","case":"valid-candidate","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"candidate","last_reviewed":"d","review_after":"r","evidence":["source-only: u"]}]}},"expected":true}
  {"gate":"CSD-3","case":"duplicate-technique-id-fails","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"candidate","last_reviewed":"d","review_after":"r","evidence":["source-only: u"]},{"id":"dup","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"candidate","last_reviewed":"d","review_after":"r","evidence":["source-only: u"]},{"id":"dup","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"candidate","last_reviewed":"d","review_after":"r"}]}},"expected":false}
  {"gate":"CSD-3","case":"missing-oracle-fails","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":[],"limitations":["l"],"status":"candidate","last_reviewed":"d","review_after":"r","evidence":["source-only: u"]}]}},"expected":false}
  {"gate":"CSD-3","case":"adopted-without-evidence-fails","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"adopted","last_reviewed":"d","review_after":"r","evidence":[]}]}},"expected":false}
  {"gate":"CSD-3","case":"unknown-source-fails","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["missing"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"candidate","last_reviewed":"d","review_after":"r","evidence":["source-only: u"]}]}},"expected":false}
  {"gate":"CSD-3","case":"null-registry-fails","env":{"registry":null},"expected":false}
  {"gate":"CSD-3","case":"missing-applicability-fails","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","oracle":["o"],"limitations":["l"],"status":"candidate","last_reviewed":"d","review_after":"r","evidence":["source-only: u"]}]}},"expected":false}
  {"gate":"CSD-3","case":"candidate-empty-evidence-fails","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"candidate","last_reviewed":"d","review_after":"r","evidence":[]}]}},"expected":false}
  {"gate":"CSD-3","case":"adopted-unknown-license-fails","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"a","efficacy":"e"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"unknown (citation only)"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"adopted","last_reviewed":"d","review_after":"r","evidence":["local/path"]}]}},"expected":false}
  {"gate":"CSD-3","case":"adopted-external-evidence-fails","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"adopted","last_reviewed":"d","review_after":"r","evidence":["https://example.com/evidence"]}]}},"expected":false}
  {"gate":"CSD-3","case":"adopted-source-only-external-fails","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"adopted","last_reviewed":"d","review_after":"r","evidence":["source-only:https://example.com/evidence"]}]}},"expected":false}
  {"gate":"CSD-3","case":"adopted-local-evidence-passes","env":{"registry":{"schema_version":1,"review_policy":{"default_review_after_days":90,"adoption":"operator-accepted proposal","efficacy":"experimentation MCP"},"sources":[{"id":"s1","title":"T","url":"u","version":"v","license":"l"}],"techniques":[{"id":"t1","name":"N","source_ids":["s1"],"claim":"C","applicability":["a"],"oracle":["o"],"limitations":["l"],"status":"adopted","last_reviewed":"d","review_after":"r","evidence":["local/path"]}]}},"expected":true}
  ```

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
  variant comparisons use the experimentation MCP lifecycle. Technique
  refresh files a `skill-maintenance` proposal; it never self-adopts.
- **Listening:** operator-authorized source rotation supplies candidate
  material for the technique registry. Listening is read-only evidence
  gathering, not adoption or publication.

## Run-output contract

Write run output to the effective
`{artifacts_dir}/skills/code-simplifier/{date}-{run}/` with a
`manifest.json` containing the scope, raw tool provenance, candidate and
opportunity ledgers, CSD-1/CSD-2 results, proposal (if any), route, and
limitations. A caller-owned run records the handoff envelope instead of a
route. A technique-refresh run records the research run ID, source ledger,
candidate records, CSD-3 result, and proposal reference. Keep transient
captures there and remove them when the report is complete; retain only
evidence the report references. Follow
`kask/docs/architecture/standardized-artifact-storage.md`; never write run
output into `.agents/skills/` or `kask/registry/templates/`.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `scope.j2` | Plan one read-only simplification scope: identify recently modified or explicitly selected code, freeze the snapshot and conventions, record the build/API/authority matrix and unknowns, and emit the scope-plan inputs for the ledger gate. |
| `triage.j2` | Classify raw compiler, reference, lexical and source observations into candidate and simplification-opportunity records with provenance, dynamic-surface assessment and claim labels; never emit a deadness verdict or execution authorization. |
| `proposal.j2` | Turn one triaged simplification opportunity into a single reviewable, behavior-preserving proposal with project-convention fit, an independent oracle and a falsifier; do not apply it. |
| `handoff.j2` | Package a caller-owned triage ledger and CSD-1 result for return to the invoking workflow, with no route, edit, or authority transfer. |
| `technique-refresh.j2` | Extract provenance-bearing candidate techniques from a bounded source batch into registry-shaped records and a refresh report; never adopt or edit. |

Copyable `render_template` context blocks (field names from each template's
`[inference]` contract):

`code-simplifier/scope`:
```json
{"task": "<request>", "repository_context": {"root": "<repo>", "base": "<verified base or null>", "paths": ["<path>"]}, "conventions": {"rules": [], "style": []}, "recent_changes": ["<path>"]}
```

`code-simplifier/triage`:
```json
{"scope": {}, "compiler_observations": [], "reference_observations": [], "lexical_observations": [], "source_context": {"files": [], "dynamic_surfaces": []}, "conventions": {"rules": [], "style": []}}
```

`code-simplifier/proposal`:
```json
{"opportunity": {}, "source_context": {"before": "<exact text>", "after": "<exact text>"}, "conventions": {"rules": [], "style": []}, "test_context": {"existing_tests": [], "baseline": "<observed baseline>"}, "scope": {}}
```

`code-simplifier/handoff`:
```json
{"caller": "production-readiness | refactor-architecture | code-review", "scope": {}, "triage": {"candidates": [], "opportunities": [], "observations": [], "claims": []}, "csd1": {}, "authority_context": {}, "proposal": null}
```

`code-simplifier/technique-refresh`:
```json
{"source_batch": [{"id": "<id>", "title": "<title>", "url": "<url>", "version": "<version>", "license": "<license or unknown>", "excerpt": "<relevant excerpt>", "retrieved_at": "<date>"}], "current_registry": {}, "repo_context": {"languages": ["Rust"], "conventions": []}, "task_evidence": [{"task": "<fixed task>", "observation": "<observed result>", "oracle": "<oracle>"}], "review_dates": {"last_reviewed": "<date>", "review_after": "<date>"}}
```

Render with `render_template` using the template ref
`code-simplifier/<name>` and the complete context block at the call point.

## Regression case

- `bash kask/scripts/check-skill-lisp-forms.sh` evaluates the CSD-1, CSD-2,
  and CSD-3 receipts above. The cases cover unavailable semantic references,
  complete private evidence, public API, dynamic surfaces, grep-only
  evidence, malformed candidates/opportunities, read-only scope, route
  authorization, the two-re-entry bound, and registry integrity.
- `jq -e . .agents/skills/code-simplifier/references/techniques.json` parses
  the registry; CSD-3 runs over the parsed object with `max_steps: 150000`
  and over the malformed, unknown-license, and external-evidence controls.
  `render_template` `code-simplifier/handoff` with a complete caller-owned
  context returns `execution_authorizations: 0` and
  `handoff: "return_to_caller"`; the `required_fields` contract rejects
  missing `triage`/`csd1` fields before render. `technique-refresh` renders
  with empty and non-empty source batches; candidate-only `jq` and the
  CSD-3 run over the merged registry are the refresh checks. A render is not a
  model-conformance run.
- The predeclared functional trial is `references/trial-fixture.rs` with
  `references/trial-expected.json`: compile the fixture with
  `rustc --edition=2021 --crate-type=lib --emit=metadata -D warnings`, then
  run CSD-1 over the ledger and CSD-2 with `selected_workflow` set to
  `analyze_only`. The observed result is three compiler diagnostics (one
  `dead_code` for `dead_private`, one for `unreachable_private`, and one
  `unreachable_code`), both candidates `unverified` while `find_references`
  is unavailable, no source-file change, and `analyze_only` with zero
  execution authorizations. This is a functional check of fail-closed
  behavior, not a cleanup efficacy claim. The fixture's own `#[allow(dead_code)]`
  (on `intentionally_suppressed`) is the construct under test and the justified
  allow-baseline entry under this skill's directory
  (`kask/scripts/dead-code-allow-baseline.txt`).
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
  `stop_bound` result. A caller-owned handoff does not route and does not
  invoke another skill.
- Technique refresh is proposal-only. It never edits the canonical registry
  or a skill, marks a candidate adopted, or claims efficacy without the
  experimentation MCP lifecycle. Missing provenance, license, or oracle
  blocks adoption, not candidacy.
- A proposal is not an edit. At most one simplification opportunity is
  elaborated per run, and removal candidates route without a direct-edit
  proposal.
- Two ledger re-entries is the bound. Missing evidence is not retried as
  though it were a malformed record.
- Lean is not a code-equivalence oracle; do not add a proof obligation just
  because the tool is available.
- No bug-hunt, production-readiness, verification-compression, or other
  route-target surface is removed by this skill. Route targets are runtime
  integrations, not hard dependencies, so caller-owned consumers can depend
  on this skill without a dependency cycle; a missing route target is
  reported, never silently skipped. If a later version truly supersedes a
  surface, remove it in that change with its tests and documentation, per
  `.rules` P5.5.
