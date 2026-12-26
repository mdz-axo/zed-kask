---
name: deep-module
description: "Module design discipline based on Ousterhout's 'A Philosophy of Software Design.' Apply the deletion test to evaluate whether a module deserves to exist. Enforces depth, interface minimalism, and dependency direction."
audience: user
---


# Deep Module

Module design discipline based on John Ousterhout's *A Philosophy of Software Design*. Apply the deletion test to evaluate whether a module deserves to exist: delete the callers — if complexity reappears, extract. Delete the module — if complexity vanishes, don't create it. Enforces depth (high benefit/cost ratio), interface minimalism (≤7 public functions — a kask operationalization; Ousterhout argues depth qualitatively), and dependency direction.

## Reference models

John Ousterhout, *A Philosophy of Software Design* (2018) — `onto_anchor` → derived `deep_module`. The ≤7 public functions cap is a project-local operationalization (Ousterhout argues depth qualitatively).

## Initial and target condition

- **Initial condition:** an existing module, its complete public-item inventory, implementation-line count or labelled estimate, callers and dependency code, and the invariants/complexity it claims to hide.
- **Target condition:** the deletion-test recommendation is explicit, the applicable interface design passes `DM-2`, and the last three public-interface counts are equal; DELETE/MERGE uses the defined zero signal. A failed Check re-enters assessment/design with the named red flags. Five iterations is the bound; remaining instability is reported.

## When to Use

- You are evaluating whether an existing module is deep (small interface, much behavior) or shallow (large interface, thin behavior)
- You need to decide whether a module deserves to exist — should it be kept, extracted, deepened, merged, or deleted
- You are designing a new module interface and want to maximize depth from the start
- You need to check whether module-depth design recommendations have converged across iteration cycles
- You suspect a module is a pass-through, data bag, or abstraction-for-one
- You want to enforce the ≤7 public function target and unified error/config design

## When NOT to Use

- Evaluating non-code artifacts (skills, docs, processes) — the deletion test and surface count are defined over code modules with public items.
- Designing a module from scratch — the gates interrogate an existing artifact; for greenfield interface design, use the design step with the ≤7 target as input.
- A module already known shallow — skip the assessment and deepen directly.

## D/P labelling

The deletion-test verdict (the matrix's EXTRACT / DEEPEN / MERGE / DELETE) and the reduction
recommendations are P — judgment, critiqued by the human in advisory mode and
by the re-run gates. The interface inventory, the depth score (computed with
`lisp_eval` over the counted public surface — the same denominator as the
assess template), and the convergence check (the last three recorded
public-interface counts equal) are D; the mechanical counting itself is D in
substance (grep-able, itemized in the inventory — the auditable receipt), with
the behavior-line estimate P when the source is unavailable (the report says
which). Red-flag identification and the behavior lists are P — judgment over
the counted inventory, critiqued by the human. The design projection is the D
form over P-estimated inputs — its report says which inputs were estimated. A depth score the model states but
does not compute from the counted items is not a score.

## Instructions

### 1. Assess Module Depth

1. Count every public item in the module mechanically: public functions (`pub` / `pub(crate)`), public types (struct, enum, type alias), public traits, public constants, and public sub-modules. Do not count impl blocks, tests, or re-exports.
2. Estimate the behavior encapsulated: count non-comment, non-blank implementation lines (including private helpers and impl blocks), list invariants enforced, and list complexity managed on behalf of callers.
3. Compute the depth score and class with `lisp_eval` (D) — the same denominator as `deep-module-assess.j2` (every public item counted in step 1, sub-modules included):
   - form: `(if (or (not (numberp lines)) (< lines 0) (not (numberp items)) (< items 0)) (list nil "Invalid") (if (= items 0) (list nil "Empty") (let ((s (/ lines items))) (list s (cond ((>= s 100) "Deep") ((>= s 50) "Adequate") ((>= s 20) "Shallow") (t "Very Shallow"))))))`
   - env: `{ "lines": <behavior lines>, "items": <total_interface_items> }`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"step-1-3-depth","case":"empty","env":{"items":0,"lines":500},"expected":[null,"Empty"]}
     {"gate":"step-1-3-depth","case":"deep","env":{"items":2,"lines":300},"expected":[150.0,"Deep"]}
     {"gate":"step-1-3-depth","case":"negative-items","env":{"items":-1,"lines":100},"expected":[null,"Invalid"]}
     ```
   Count behavior lines mechanically when the source is available; an estimated count makes the score an inference, and the report must say which.
4. Classify the module from that result: Deep (100+), Adequate (50–99), Shallow (20–49), Very Shallow (0–19), or Empty (no public items).
5. Identify red flags: more public functions than private (pass-through suspicion), more public types than functions (data bag), all public functions delegating to a single dependency (pass-through), zero invariants enforced (no encapsulation), or single consumer (inline candidate).
6. Produce recommendations even if the depth score is acceptable — flag all red flags.

### 2. Execute the Deletion Test

1. **Direction 1 — Caller's perspective**: For each caller, imagine inlining the module's logic at the call site. Determine what complexity would reappear: state management, error handling, invariant enforcement, coordination logic. Assess whether the inline replacement is trivial (a few lines) or substantial.
2. **Direction 2 — Module's perspective**: For each public function, imagine replacing it with a direct call to the module's dependency. Determine whether any behavior would be lost, any invariants broken, or any complexity management eliminated.
3. Apply the decision matrix deterministically in `lisp_eval` (`DM-1`):
   - form: `(if (and (or (eq complexity_reappears true) (eq complexity_reappears false)) (or (eq behavior_lost true) (eq behavior_lost false))) (if complexity_reappears (if behavior_lost (list "EXTRACT" "guardrail") (list "DEEPEN" "guideline")) (if behavior_lost (list "MERGE" "prohibition") (list "DELETE" "prohibition"))) (list "INVALID" "prohibition"))`
   - env: `{"complexity_reappears": <true|false>, "behavior_lost": <true|false>}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"DM-1","case":"extract","env":{"complexity_reappears":true,"behavior_lost":true},"expected":["EXTRACT","guardrail"]}
     {"gate":"DM-1","case":"delete","env":{"complexity_reappears":false,"behavior_lost":false},"expected":["DELETE","prohibition"]}
     {"gate":"DM-1","case":"string-false-invalid","env":{"complexity_reappears":"false","behavior_lost":true},"expected":["INVALID","prohibition"]}
     ```
   Complexity reappears + behavior lost → **EXTRACT**; complexity reappears + complexity vanishes → **DEEPEN**; trivial replacement + behavior lost → **MERGE**; trivial replacement + complexity vanishes → **DELETE**.
4. Produce a definitive recommendation with a rationale citing concrete complexity examples, not vague claims. If the module has a single consumer, flag it as an inline candidate.

### 3. Design the Deep Module Interface

1. Define the core operation — the one thing this module does. If you cannot describe it in one sentence, the module is too broad.
2. Add public functions only when the operation cannot be accomplished by combining the core operation with something else, serves a different caller need, and would cause significant complexity if callers implemented it themselves. Target ≤7 public functions total; if exceeded, split the module.
3. Design minimal public types: prefer enums over structs with many optional fields; expose only what callers need.
4. Hide information: keep algorithms, data structures, caching, internal state, business rules, validation logic, and the identity of dependencies private.
5. Design one unified error enum per module: map dependency errors to module-level variants (never leak dependency error types), add context to each variant.
6. Design one config struct: passed at construction time, validated on construction (fail early), with defaults for optional values.
7. Project the depth score with the same step-1.3 form over the designed interface's total public items (functions + types + traits + constants + sub-modules), so projected and assessed depth are comparable. Target ≥100 (Deep), minimum ≥50 (Adequate). Verify the ≤7 public-function cap and single error/config design in `lisp_eval` (`DM-2`):
   - form: `(if (eq design_skipped true) true (and (eq design_skipped false) (numberp public_functions) (>= public_functions 0) (<= public_functions 7) (numberp error_enums_count) (= error_enums_count 1) (numberp config_structs_count) (= config_structs_count 1)))`
   - env: `{"design_skipped": <true|false>, "public_functions": <int>, "error_enums_count": <int>, "config_structs_count": <int>}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"DM-2","case":"pass","env":{"design_skipped":false,"public_functions":4,"error_enums_count":1,"config_structs_count":1},"expected":true}
     {"gate":"DM-2","case":"skipped","env":{"design_skipped":true,"public_functions":0,"error_enums_count":0,"config_structs_count":0},"expected":true}
     {"gate":"DM-2","case":"string-false-does-not-skip","env":{"design_skipped":"false","public_functions":12,"error_enums_count":2,"config_structs_count":2},"expected":false}
     {"gate":"DM-2","case":"too-many-functions","env":{"design_skipped":false,"public_functions":8,"error_enums_count":1,"config_structs_count":1},"expected":false}
     ```

### 4. Check Convergence

1. Evaluate whether the deletion test passes (removing the module would cause complexity to reappear).
2. Check interface depth: public surface ≤7 items with justified exceptions.
3. Verify dependency direction: dependencies are acyclic and point toward stability.
4. Assess caller benefit: callers genuinely benefit from the abstraction (not pass-through).
5. Check that depth-improvement recommendations are specific and actionable.
6. The convergence signal is the public-interface item count (the result of step 3's `public_interface | length`). Track this signal across iterations and evaluate convergence with the Constraints' form: converged when the last three recorded counts are equal — checkable once three counts are recorded (two counts can never satisfy the form; verified live). Re-enter at assess after each iteration; stop when the signal has stabilized. When the design step is skipped (DELETE/MERGE recommendation), the result of step 3 is undefined and the signal defaults to 0, which is stable — convergence is reached once three counts are recorded.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `deep-module-assess.j2` | Assess module depth: enumerate public interface items, evaluate behavior complexity, compute depth score, classify as Deep/Adequate/Shallow/ Very Shallow. Identify interface cost drivers and behavior gaps. |
| `deep-module-delete.j2` | Execute the deletion test in both directions: caller's perspective (complexity reappears?) and module's perspective (complexity vanishes?). Produce a definitive keep/extract/don't create recommendation. |
| `deep-module-design.j2` | Design a deep module interface from deletion test results. Minimize public surface, hide information, design for caller mental model, unify config and errors. Produce a module specification with ≤7 public functions. |

To render a template, call the `render_template` tool with the template ref (e.g., `deep-module/deep-module-assess`) and `context` as a JSON text string encoding an object with the required variables. Pass complete JSON text such as `"{\"task\":\"simplify\",\"items\":[1,2]}"`, not a wire-format object.

Template context variables (from each template's [inference] contract):
- `deep-module-assess.j2`: `module_path`, `module_source`, `caller_paths`, `codebase_context`
- `deep-module-delete.j2`: `module_assessment`, `caller_code`, `dependency_code`, `codebase_context`
- `deep-module-design.j2`: `deletion_test_result`, `domain_requirements`, `dependency_interfaces`, `constraint_classification`

Copyable `render_template` contexts:

- `deep-module/deep-module-assess`: `"{\"module_path\": \"src/client.rs\", \"module_source\": \"pub fn fetch() {}\", \"caller_paths\": [\"src/main.rs\"], \"codebase_context\": {\"callers\": {}, \"dependencies\": {}, \"structure\": []}}"`
- `deep-module/deep-module-delete`: `"{\"module_assessment\": {\"interface_inventory\": [], \"behavior_estimate\": {}, \"depth_ratio\": \"120\"}, \"caller_code\": {}, \"dependency_code\": {}, \"codebase_context\": {\"callers\": {}, \"dependencies\": {}, \"structure\": []}}"`
- `deep-module/deep-module-design`: `"{\"deletion_test_result\": {\"recommendation\": \"DEEPEN\", \"rationale\": \"Callers duplicate retry logic\"}, \"domain_requirements\": {\"summary\": \"Reliable HTTP fetch with bounded retries\"}, \"dependency_interfaces\": {\"http\": \"HttpClient\"}, \"constraint_classification\": {\"force\": \"guideline\"}}"`


## Constraints

- Count public items mechanically — do not guess. Estimate behavior conservatively, erring toward undercounting.
- Apply both directions of the deletion test — never skip either.
- No more than 7 public functions per module. If the design exceeds 7, split the module.
- One error type per module — map, do not leak, dependency errors. One config struct, validated at construction.
- Hide everything that callers do not strictly require.
- Every recommendation carries a `constraint_force` field: `prohibition`, `guardrail`, `guideline`, `evidence`, or `hypothesis`.
- Depth score thresholds and the ≤7 cap are Evidence-tier kask operationalizations of Ousterhout's qualitative criteria (the repo's derived `deep_module` anchor is qualitative), not Ousterhout's own numbers and not Prohibitions.
- If `total_interface_items == 0`, return `classification: "Empty"` with `depth_score: null` — do not divide by zero.
- Design step is gated on `delete.recommendation in ['EXTRACT', 'DEEPEN']` — skipped for DELETE/MERGE.
- Evaluate convergence after each full iteration with `lisp_eval` over the recorded public-interface counts, oldest first:
  - form: `(begin (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x)))))) (and (is-array xs) (>= (length xs) 3) (let ((a (nth (- (length xs) 1) xs)) (b (nth (- (length xs) 2) xs)) (c (nth (- (length xs) 3) xs))) (and (numberp a) (numberp b) (numberp c) (>= a 0) (= a b) (= b c)))))`
  - env: `{"xs": <array of recorded non-negative public-interface counts, oldest first>}`
  - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
    ```lisp-receipts
    {"gate":"convergence","case":"converged","env":{"xs":[3,5,5,5]},"expected":true}
    {"gate":"convergence","case":"unstable","env":{"xs":[3,5,5,4]},"expected":false}
    {"gate":"convergence","case":"too-few","env":{"xs":[5,5]},"expected":false}
    {"gate":"convergence","case":"null-xs","env":{"xs":null},"expected":false}
    {"gate":"convergence","case":"negative-counts","env":{"xs":[-1,-1,-1]},"expected":false}
    ```
  Converged when the last three counts are equal (checkable once three counts are recorded; two counts can never converge under this form). Maximum 5 iterations, after which the remaining instability is reported, not iterated.

## Regression case

All receipts executed live through `lisp_eval` (2026-10-01, batch-10 audit):

- Depth form, Empty: `{"items": 0, "lines": 500}` → `[null, "Empty"]` (no
  division; `depth_score: null` per the Constraints).
- Depth form, Deep: `{"items": 2, "lines": 300}` → `[150.0, "Deep"]` (s = 150
  ≥ 100). The Adequate/Shallow/Very-Shallow classes are the same `cond` chain
  at their thresholds (50/20/below).
- Convergence form, converged: `{"xs": [3, 5, 5, 5]}` → `true` (the last three
  equal — the early instability is correctly ignored).
- Convergence form, unstable: `{"xs": [3, 5, 5, 4]}` → `false`.
- Convergence form, too few counts: `{"xs": [5, 5]}` → `false` — two counts
  can never converge (the pre-repair prose claimed "minimum 2 iterations";
  the form is the D oracle and requires three).

The skill's forms are executed at use time, never anchored in code.
