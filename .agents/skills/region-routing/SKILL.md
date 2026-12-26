---
name: region-routing
description: "Classify a task's steps into the syntax-semantic x deterministic-probabilistic 2x2 regions and emit a routing plan with named tools, gates or verification states, and human/curator checkpoints. Use when planning, reviewing, or dynamically executing multi-step work; optional DECOMP-style iterative control routes sub-queries to region-typed handlers until [EOQ] (arXiv:2210.02406)."
audience: platform
---

# Region Routing

## Initial and target condition

- **Initial condition:** a task description (with an optional step
  decomposition), the available oracles (agent tools, MCP tools, the
  operator, the curator), the region model — SD (syntactic x
  deterministic), SP (syntactic x probabilistic), Sem-D (semantic x
  deterministic), Sem-P (semantic x probabilistic) — grounded in Morris (1938) / Carnap (1942) semiotics (`onto_anchor` → `derived:semiotics`) and Turing (1936/1937 `doi:10.1112/plms/s2-42.1.230`; 1939 `doi:10.1112/plms/s2-45.1.161` → `derived:deterministic_computation` / `derived:verification_oracle`), and `execution_mode` (`plan_only` default | `decomp_controller`).
- **Target condition:** a consumed routing plan in which every step carries a
  region, at least one named tool, a named deterministic gate for every
  generating step (SP, Sem-P), and a human/curator role assignment. When
  `execution_mode` is `decomp_controller`, the plan additionally serves as a
  handler library for an iterative DECOMP execution loop (arXiv:2210.02406):
  a decomposer generates sub-queries, the controller routes each to its
  region-typed handler, answers are collected into history, and the loop
  terminates on [EOQ] or iteration bound. The consumer (executing agent or
  operator) has worked against it; deviations observed at task end are
  recorded.

## When to Use

- Planning a multi-step task whose steps mix formal and semantic work
  (agent-, operator-, or curator-initiated).
- Deciding where operator or curator involvement belongs in a task — which
  steps need a human checkpoint and which run ungated.
- Reviewing a mis-routed task post-mortem (a step executed in the wrong
  region produced the failure).
- **DECOMP controller mode** (`execution_mode: "decomp_controller"`): when the
  task benefits from iterative, dynamic decomposition at runtime rather than
  a static plan — a decomposer LLM generates each next sub-query based on
  execution history, routes it to the region-appropriate handler from the
  routing plan, collects the answer, and repeats until [EOQ]. Grounded in
  Khot et al. 2023 (arXiv:2210.02406).

## When NOT to Use

- Routing a single computation step to its D/P regime — `pragmatic-semantics`
  semantics-route-step does that per step; this skill routes whole tasks
  across regions.
- Decomposing work into tasks — `task-breakdown` owns decomposition; this
  skill consumes a decomposition when one exists and derives a minimal one
  when not.
- Choosing which installed skill fits a request — `skill-discovery` owns
  that match; this skill assigns tools and roles within a chosen approach.

## Instructions

### Step 1: Assemble inputs

Collect `task_description`, the step list (empty when no decomposition
exists — the template derives a minimal step model), and
`available_oracles`: the concrete tools at hand, including the operator and
the curator as oracles for semantic questions.

### Step 2: Classify process and route

1. If no decomposition exists, render `region-routing/route` once with
   `steps: []` and `step_tags: []`; take its derived 3–7-line `step_model` as
   the step list for the remaining sub-steps. Do not let a second render derive
   a different model. If a decomposition was provided, use it unchanged.
2. For each step, call `render_template` with
   `template_ref: "pragmatic-semantics/semantics-route-step"`. Write the following JSON object document to a UTF-8 file and pass its path as `context_path`; do not pass the object itself as `context`. When using `context` instead, supply the complete JSON text string encoding the same object:
   ```json
   {
     "step_description": "<numeric step id>: <step line>",
     "available_oracles": "<available_oracles joined with ', '>"
   }
   ```
   Collect the outputs in step order as `step_tags`; normalize each `step` to
   its numeric step id and copy `regime`, `oracle`, `critique`,
   `mismatch_diseases`, and `reasoning` unchanged. Split hybrid steps at
   sub-step granularity before tagging (`render_template` is D feeding P, so
   the render and the model consumption are separate steps). The PS
   `available_oracles` input is one string; the route template still receives
   the original string array.
3. Before RR-1, call `lisp_eval` with the `PS-3` form from
   `pragmatic-semantics` `semantics-route-step` over
   `{ "tags": <step_tags> }`. `PS-3` must pass: its `unrouted` and
   `unnamed_oracle` lists are the failure surface. A missing tag, unknown
   regime, or unnamed oracle re-enters this step with the named failures —
   max 2 iterations. Do not proceed to route or RR-1 with an incomplete tag
   table.
4. Render `region-routing/route` with `task_description`, the confirmed or
   derived `steps`, the original `available_oracles` array, and the complete
   `step_tags` sidecar. The template uses PS's regime for the process axis and
   assigns the representation axis to produce `region`; it does not reclassify
   D/P. Follow its output schema: per step produce `step`, `depends_on`,
   `region`, `tools`, `gate`, `verification_state`, `role`, `changes_scope`, and
   `checkpoint`. Dependencies, tools, roles, cross-region handoff gates, and
   scope-changing Sem-P checkpoints remain this skill's own routing decisions.

### Step 3: Check structural invariants (D)

Call `lisp_eval` once over the raw `step_model`, raw `routing_plan`, the
original `provided_steps` array, and the complete `step_tags` sidecar. Do not
ask the model to count its own plan. `RR-1` validates shape, sequential step
ids, dependencies on earlier existing steps, nonempty tool lists,
region/role vocabularies, collapse paths, cross-region handoff gates,
scope-changing Sem-P checkpoints, operator plus agent/curator role coverage,
and exactly one numeric-step tag per routing row; it returns the exact bad
step ids:

- form: `(begin (define nonblank (lambda (v) (and (stringp v) (> (length v) 0)))) (define valid-region (lambda (r) (and (stringp r) (or (string= r "SD") (string= r "SP") (string= r "Sem-D") (string= r "Sem-P"))))) (define valid-role (lambda (r) (and (stringp r) (or (string= r "operator") (string= r "curator") (string= r "agent"))))) (define strings-ok (lambda (xs) (if (is_null xs) true (and (stringp (car xs)) (> (length (car xs)) 0) (strings-ok (cdr xs)))))) (define find-step (lambda (n rows) (if (is_null rows) nil (if (and (listp (car rows)) (numberp (assoc "step" (car rows))) (= n (assoc "step" (car rows)))) (car rows) (find-step n (cdr rows)))))) (define deps-ok (lambda (deps row rows) (if (is_null deps) true (let ((d (car deps))) (let ((src (if (numberp d) (find-step d rows) nil))) (and (numberp d) (>= d 1) (< d (assoc "step" row)) (not (is_null src)) (stringp (assoc "region" src)) (if (string= (assoc "region" src) (assoc "region" row)) true (nonblank (assoc "gate" row))) (deps-ok (cdr deps) row rows))))))) (define row-ok (lambda (row rows expected) (if (not (listp row)) false (let ((region (assoc "region" row)) (gate (assoc "gate" row)) (vs (assoc "verification_state" row))) (and (numberp (assoc "step" row)) (= (assoc "step" row) expected) (valid-region region) (listp (assoc "tools" row)) (> (length (assoc "tools" row)) 0) (strings-ok (assoc "tools" row)) (valid-role (assoc "role" row)) (listp (assoc "depends_on" row)) (deps-ok (assoc "depends_on" row) row rows) (if (string= region "Sem-P") (or (nonblank gate) (nonblank vs)) (nonblank gate)) (if (and (eq (assoc "changes_scope" row) true) (string= region "Sem-P")) (nonblank (assoc "checkpoint" row)) true)))))) (define all-rows-ok (lambda (rows all expected) (if (is_null rows) true (and (row-ok (car rows) all expected) (all-rows-ok (cdr rows) all (+ expected 1)))))) (define bad-steps (lambda (rows all expected) (if (is_null rows) (list) (if (row-ok (car rows) all expected) (bad-steps (cdr rows) all (+ expected 1)) (cons (if (listp (car rows)) (assoc "step" (car rows)) expected) (bad-steps (cdr rows) all (+ expected 1))))))) (define count-role (lambda (rows role) (if (is_null rows) 0 (+ (if (and (listp (car rows)) (stringp (assoc "role" (car rows))) (string= (assoc "role" (car rows)) role)) 1 0) (count-role (cdr rows) role))))) (define tag-at-ok (lambda (tags expected) (if (is_null tags) true (and (listp (car tags)) (numberp (assoc "step" (car tags))) (= (assoc "step" (car tags)) expected) (tag-at-ok (cdr tags) (+ expected 1)))))) (define rp (if (listp routing_plan) routing_plan (list))) (define sm (if (listp step_model) step_model (list))) (define ps (if (listp provided_steps) provided_steps (list))) (define st (if (listp step_tags) step_tags (list))) (let ((n (length rp)) (m (length sm)) (p (length ps)) (operator-roles (count-role rp "operator")) (other-roles (+ (count-role rp "agent") (count-role rp "curator")))) (let ((shape-ok (and (listp routing_plan) (listp step_model) (listp provided_steps) (> n 0) (= n m) (= n (length st)) (tag-at-ok st 1) (strings-ok sm) (if (= p 0) (and (>= m 3) (<= m 7)) (= m p)))) (rows-ok (all-rows-ok rp rp 1))) (list (list "gate_passed" (and shape-ok rows-ok (> operator-roles 0) (> other-roles 0))) (list "bad_steps" (bad-steps rp rp 1)) (list "operator_roles" operator-roles) (list "other_roles" other-roles) (list "shape_ok" shape-ok)))))`
- env: `{ "provided_steps": <the Step-1 input array, empty when the template derived steps>, "step_model": <the route output's string array>, "step_tags": <the route output's step_tags array verbatim>, "routing_plan": <the route output's row array verbatim> }`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"RR-1","case":"green-3-step","env":{"provided_steps":["Read","Draft","Approve"],"step_model":["Read","Draft","Approve"],"step_tags":[{"step":1,"regime":"D","oracle":"read_file"},{"step":2,"regime":"P:propose-verify","oracle":"cargo test"},{"step":3,"regime":"P:forecast","oracle":"operator confirm"}],"routing_plan":[{"step":1,"depends_on":[],"region":"SD","tools":["read_file"],"gate":"exit 0","verification_state":"verified","role":"agent","changes_scope":false,"checkpoint":null},{"step":2,"depends_on":[1],"region":"SP","tools":["edit_file"],"gate":"cargo test","verification_state":"inferred","role":"agent","changes_scope":false,"checkpoint":null},{"step":3,"depends_on":[2],"region":"Sem-P","tools":["operator"],"gate":"operator confirm","verification_state":"inferred","role":"operator","changes_scope":true,"checkpoint":"Approve scope?"}]},"expected":{"gate_passed":true,"bad_steps":[],"operator_roles":1,"other_roles":2,"shape_ok":true}}
  {"gate":"RR-1","case":"defects-1-2-3","env":{"provided_steps":["Read","Draft","Approve"],"step_model":["Read","Draft","Approve"],"step_tags":[{"step":1,"regime":"D","oracle":"read_file"},{"step":2,"regime":"P:propose-verify","oracle":"cargo test"},{"step":3,"regime":"P:forecast","oracle":"operator confirm"}],"routing_plan":[{"step":1,"depends_on":[],"region":"SD","tools":[],"gate":"exit 0","verification_state":"verified","role":"agent","changes_scope":false,"checkpoint":null},{"step":2,"depends_on":[1],"region":"SP","tools":["edit_file"],"gate":"","verification_state":"inferred","role":"agent","changes_scope":false,"checkpoint":null},{"step":3,"depends_on":[2],"region":"Sem-P","tools":["operator"],"gate":"operator confirm","verification_state":"inferred","role":"operator","changes_scope":true,"checkpoint":""}]},"expected":{"gate_passed":false,"bad_steps":[1,2,3],"operator_roles":1,"other_roles":2,"shape_ok":true}}
  {"gate":"RR-1","case":"derived-steps-3-to-7","env":{"provided_steps":[],"step_model":["Read","Draft","Approve"],"step_tags":[{"step":1,"regime":"D","oracle":"read_file"},{"step":2,"regime":"P:propose-verify","oracle":"cargo test"},{"step":3,"regime":"P:forecast","oracle":"operator confirm"}],"routing_plan":[{"step":1,"depends_on":[],"region":"SD","tools":["read_file"],"gate":"exit 0","verification_state":null,"role":"agent","changes_scope":false,"checkpoint":null},{"step":2,"depends_on":[1],"region":"SP","tools":["edit_file"],"gate":"cargo test","verification_state":null,"role":"curator","changes_scope":false,"checkpoint":null},{"step":3,"depends_on":[2],"region":"Sem-P","tools":["operator"],"gate":"operator confirm","verification_state":"inferred","role":"operator","changes_scope":true,"checkpoint":"Approve scope?"}]},"expected":{"gate_passed":true,"bad_steps":[],"operator_roles":1,"other_roles":2,"shape_ok":true}}
  {"gate":"RR-1","case":"malformed-row-numeric-gate-empty-tool","env":{"provided_steps":["Read","Draft","Approve"],"step_model":["Read","Draft","Approve"],"step_tags":[{"step":1,"regime":"D","oracle":"read_file"},{"step":2,"regime":"P:propose-verify","oracle":"cargo test"},{"step":3,"regime":"P:forecast","oracle":"operator confirm"}],"routing_plan":["not-a-row",{"step":2,"depends_on":[],"region":"SD","tools":["edit_file"],"gate":0,"verification_state":"inferred","role":"agent","changes_scope":false,"checkpoint":null},{"step":3,"depends_on":[],"region":"Sem-P","tools":[""],"gate":"ok","verification_state":"inferred","role":"operator","changes_scope":false,"checkpoint":null}]},"expected":{"gate_passed":false,"bad_steps":[1,2,3],"operator_roles":1,"other_roles":1,"shape_ok":true}}
  {"gate":"RR-1","case":"missing-step-tag","env":{"provided_steps":["Read","Draft","Approve"],"step_model":["Read","Draft","Approve"],"step_tags":[{"step":1,"regime":"D","oracle":"read_file"},{"step":2,"regime":"P:propose-verify","oracle":"cargo test"}],"routing_plan":[{"step":1,"depends_on":[],"region":"SD","tools":["read_file"],"gate":"exit 0","verification_state":"verified","role":"agent","changes_scope":false,"checkpoint":null},{"step":2,"depends_on":[1],"region":"SP","tools":["edit_file"],"gate":"cargo test","verification_state":"inferred","role":"agent","changes_scope":false,"checkpoint":null},{"step":3,"depends_on":[2],"region":"Sem-P","tools":["operator"],"gate":"operator confirm","verification_state":"inferred","role":"operator","changes_scope":true,"checkpoint":"Approve scope?"}]},"expected":{"gate_passed":false,"bad_steps":[],"operator_roles":1,"other_roles":2,"shape_ok":false}}
  {"gate":"RR-1","case":"out-of-order-step-tag","env":{"provided_steps":["Read","Draft","Approve"],"step_model":["Read","Draft","Approve"],"step_tags":[{"step":1,"regime":"D","oracle":"read_file"},{"step":3,"regime":"P:forecast","oracle":"operator confirm"},{"step":2,"regime":"P:propose-verify","oracle":"cargo test"}],"routing_plan":[{"step":1,"depends_on":[],"region":"SD","tools":["read_file"],"gate":"exit 0","verification_state":"verified","role":"agent","changes_scope":false,"checkpoint":null},{"step":2,"depends_on":[1],"region":"SP","tools":["edit_file"],"gate":"cargo test","verification_state":"inferred","role":"agent","changes_scope":false,"checkpoint":null},{"step":3,"depends_on":[2],"region":"Sem-P","tools":["operator"],"gate":"operator confirm","verification_state":"inferred","role":"operator","changes_scope":true,"checkpoint":"Approve scope?"}]},"expected":{"gate_passed":false,"bad_steps":[],"operator_roles":1,"other_roles":2,"shape_ok":false}}
  ```

If `gate_passed` is false, re-enter Step 2 with `bad_steps` and any false shape
or role reading named — max 2 iterations, then deliver with the failures listed.
Never ship a plan `RR-1` rejects.

### Step 4: Place human checkpoints

Every Sem-P step that changes scope (spec, priorities, acceptance) carries
`changes_scope: true` and an operator-confirm checkpoint question. Every
cross-region dependency — a step whose output feeds a step in a different
region — carries the consuming step's handoff gate before execution. Operator
checkpoints are asked questions, never assumed consent. `RR-1` above enforces
both properties from the raw rows; there is no second model-counted checkpoint
gate.

### Step 5: Deliver the plan (Act)

Hand the plan to the consumer and execute against it. The plan is a
commitment device: deviations become visible against it.

### Step 5a: Initialize DECOMP controller (only when `execution_mode: "decomp_controller"`)

1. Resolve the effective artifacts root from `kask.artifacts_dir` and
   `HKASK_ARTIFACTS_DIR` (`AGENTS.md` §Local Settings); do not hardcode
   `~/Documents/zk-data`. Create
   `{artifacts_dir}/skills/region-routing/{YYYY-MM-DD}-{subject}/` via
   `create_directory`, using a readable subject and de-duplicating same-day
   names.
2. Write `manifest.json` via `write_file`:
   ```json
   {
     "skill": "region-routing",
     "thread": "<current thread id>",
     "time": "<RFC 3339 start timestamp>",
     "inputs": {
       "task_description": "<the task>",
       "execution_mode": "decomp_controller"
     },
     "outputs": []
   }
   ```
3. Write `decomp-state.json` via `write_file`:
   ```json
   {
     "routing_plan": <the RR-1-validated routing_plan>,
     "history": [],
     "iteration": 0,
     "status": "running",
     "task_description": "<the task>"
   }
   ```
4. Write `decomp-config.json` via `write_file`:
   ```json
   {
     "max_iterations": 20,
     "execution_mode": "decomp_controller"
   }
   ```
   The routing plan now serves as the **handler library**: each step's
   `tools`, `region`, `gate`, and `role` define what that handler can execute
   and how its output is verified.

### Step 5b: DECOMP execution loop (only when `execution_mode: "decomp_controller"`)

Repeat until termination (max `max_iterations` rounds):

1. **Decompose**: Render `region-routing/decomp-decompose`. Write the following JSON object document to a UTF-8 file and pass its path as `context_path`; do not pass the object itself as `context`. When using `context` instead, supply the complete JSON text string encoding the same object:
   ```json
   {
     "task_description": "<from decomp-state.json>",
     "routing_plan": <from decomp-state.json>,
     "history": <from decomp-state.json>,
     "iteration": <current iteration>,
     "max_iterations": <from decomp-config.json>
   }
   ```
   Collect the output as `decomp_step`: `{sub_query, handler_step, depends_on_answers, is_eoq, reasoning}`.

2. **Validate** with `RR-3` (D — `lisp_eval` below) over `{ "decomp_step": <decomp_step>, "routing_plan": <from state>, "history": <from state> }`. If `valid: false`, return the `errors` to the decomposer as feedback and re-render (max 3 rejections per iteration, then escalate to operator).

3. **Terminate** if `decomp_step.is_eoq` is true. The last history entry's
   `answer` is the final result. Proceed to Step 5c.

4. **Resolve handler**: Look up `handler_step` in `routing_plan`. The row's
   `tools` name what to call; the row's `region` determines verification:
   - SD: execute tool, verify with named `gate`
   - SP: execute tool, `gate` collapses the probabilistic output
   - Sem-D: execute tool, verify against named oracle
   - Sem-P: execute tool, carry `verification_state`; if `role` is `operator`,
     ask the `checkpoint` question — never assume consent.

5. **Check dependencies**: Every iteration number in `depends_on_answers` must
   have a corresponding entry in `history`. If any are missing, reject with
   RR-3 and return to step 1.

6. **Execute**: Call the handler's tool(s) with `sub_query` as input. Collect
   the raw result.

7. **Collect answer**: Append to `history` in `decomp-state.json`:
   ```json
   {
     "iteration": <current iteration>,
     "sub_query": "<from decomp_step>",
     "handler_step": <from decomp_step>,
     "answer": "<the tool result>",
     "region": "<from routing_plan row>",
     "verification_state": "<verified|inferred|unverified>"
   }
   ```

8. **Health check**: Run `RR-4` (D — `lisp_eval` below) over `{ "decomp_state": <updated state>, "config": <from decomp-config.json> }`. If `health` is `"unhealthy"` or `"degraded"`, stop and surface the `errors`.

9. Increment `iteration` in `decomp-state.json`, persist, loop to step 1.

### Step 5c: Finalize DECOMP execution (only when `execution_mode: "decomp_controller"`)

1. Write `decomp-trace.jsonl` via `write_file` — one line per history entry.
2. Extract the final answer from the last history entry. When history is
   empty, use `null` and surface the termination reason; never invent an
   answer.
3. Write `decomp-result.json` via `write_file`:
   ```json
   {
     "final_answer": "<last history answer, or null when no answer exists>",
     "iterations_used": <final iteration>,
     "termination": "eoq|max_iterations|unhealthy|operator_escalation",
     "trace_path": "<path to decomp-trace.jsonl>"
   }
   ```
4. Convert history entries to `outcomes.jsonl` format for Step 6 (RR-2):
   each entry becomes `{"step": <handler_step>, "region": <region>, "overridden": false}`.
5. Update `manifest.json` so `outputs` lists every retained file. Proceed to
   Step 6 and report that the run directory is deliberately retained as the
   DECOMP audit trace; delete any other scratch state.

### Step 6: Close the loop

At task end, record what the plan got wrong: steps that changed region
mid-flight, gates that fired (defects caught), human overrides. Feed the
pattern into the next routing of the same task class; propose durable
changes via `skill-maintenance` or the gemba walk — never edit this
skill ad hoc.

## DECOMP Controller Gates (D — `lisp_eval`)

When `execution_mode` is `decomp_controller`, two additional deterministic
gates validate the execution loop. Both are `lisp_eval` forms executed at use
time, never anchored in code.

### RR-3: Decomposition step validator

Validates one decomposer output before execution. Checks: `sub_query` is
non-blank (unless `is_eoq`), `handler_step` exists in `routing_plan`,
`depends_on_answers` reference valid history iterations, and `is_eoq` is
boolean. The handler answer space is the numeric step ids in `routing_plan`;
RR-3 checks membership and dependencies. It returns `handler_region` but does
not prove semantic compatibility with the sub-query: that matching remains
the decomposer's P judgment, critiqued by the selected handler's gate and the
Step 6 deviation record.

- form: `(begin (define nonblank (lambda (v) (and (stringp v) (> (length v) 0)))) (define find-row (lambda (n rows) (if (is_null rows) nil (if (and (listp (car rows)) (numberp (assoc "step" (car rows))) (= n (assoc "step" (car rows)))) (car rows) (find-row n (cdr rows)))))) (define find-hist (lambda (n hist) (if (is_null hist) nil (if (and (listp (car hist)) (numberp (assoc "iteration" (car hist))) (= n (assoc "iteration" (car hist)))) (car hist) (find-hist n (cdr hist)))))) (define deps-ok (lambda (deps hist) (if (is_null deps) true (and (numberp (car deps)) (not (is_null (find-hist (car deps) hist))) (deps-ok (cdr deps) hist))))) (define rp (if (listp routing_plan) routing_plan (list))) (define hist (if (listp history) history (list))) (define ds (if (listp decomp_step) decomp_step (list))) (define sq (assoc "sub_query" ds)) (define hs (assoc "handler_step" ds)) (define deps (assoc "depends_on_answers" ds)) (define eoq (assoc "is_eoq" ds)) (define is-eoq (eq eoq t)) (define row (if (numberp hs) (find-row hs rp) nil)) (define e1 (if (and (not is-eoq) (not (nonblank sq))) (list "sub_query_blank") (list))) (define e2 (if (not (or (eq eoq t) (eq eoq nil) (eq eoq false))) (list "is_eoq_not_boolean") (list))) (define e3 (if (and (not is-eoq) (not (numberp hs))) (list "handler_step_not_numeric") (list))) (define e4 (if (and (not is-eoq) (numberp hs) (is_null row)) (list "handler_step_not_in_plan") (list))) (define e5 (if (and (not is-eoq) (not (is_null row)) (not (listp (assoc "tools" row)))) (list "handler_has_no_tools") (list))) (define e6 (if (and (listp deps) (not (deps-ok deps hist))) (list "depends_on_unsatisfied") (list))) (define errors (append e1 e2 e3 e4 e5 e6)) (list (list "valid" (is_null errors)) (list "errors" errors) (list "handler_region" (if (is_null row) nil (assoc "region" row)))))`
- env: `{ "decomp_step": <from decomp-decompose template>, "routing_plan": <from decomp-state.json>, "history": <from decomp-state.json> }`
- receipts:
  ```lisp-receipts
  {"gate":"RR-3","case":"valid-first-step","env":{"decomp_step":{"sub_query":"Read the module file","handler_step":1,"depends_on_answers":[],"is_eoq":false},"routing_plan":[{"step":1,"region":"SD","tools":["read_file"],"role":"agent"}],"history":[]},"expected":{"valid":true,"errors":[],"handler_region":"SD"}}
  {"gate":"RR-3","case":"valid-eoq-termination","env":{"decomp_step":{"sub_query":"","handler_step":0,"depends_on_answers":[],"is_eoq":true},"routing_plan":[{"step":1,"region":"SD","tools":["read_file"],"role":"agent"}],"history":[{"iteration":1,"answer":"done"}]},"expected":{"valid":true,"errors":[],"handler_region":null}}
  {"gate":"RR-3","case":"blank-sub-query-rejected","env":{"decomp_step":{"sub_query":"","handler_step":1,"depends_on_answers":[],"is_eoq":false},"routing_plan":[{"step":1,"region":"SD","tools":["read_file"],"role":"agent"}],"history":[]},"expected":{"valid":false,"errors":["sub_query_blank"],"handler_region":"SD"}}
  {"gate":"RR-3","case":"handler-not-in-plan-rejected","env":{"decomp_step":{"sub_query":"Do something","handler_step":99,"depends_on_answers":[],"is_eoq":false},"routing_plan":[{"step":1,"region":"SD","tools":["read_file"],"role":"agent"}],"history":[]},"expected":{"valid":false,"errors":["handler_step_not_in_plan"],"handler_region":null}}
  {"gate":"RR-3","case":"unsatisfied-dependency-rejected","env":{"decomp_step":{"sub_query":"Use result from iteration 5","handler_step":1,"depends_on_answers":[5],"is_eoq":false},"routing_plan":[{"step":1,"region":"SD","tools":["read_file"],"role":"agent"}],"history":[{"iteration":1,"answer":"x"}]},"expected":{"valid":false,"errors":["depends_on_unsatisfied"],"handler_region":"SD"}}
  {"gate":"RR-3","case":"non-boolean-eoq-rejected","env":{"decomp_step":{"sub_query":"Do thing","handler_step":1,"depends_on_answers":[],"is_eoq":"yes"},"routing_plan":[{"step":1,"region":"SD","tools":["read_file"],"role":"agent"}],"history":[]},"expected":{"valid":false,"errors":["is_eoq_not_boolean"],"handler_region":"SD"}}
  ```

### RR-4: Execution state health check

Validates the DECOMP execution state after each iteration. Checks: iteration
within bounds, history entries well-formed, no duplicate iterations, status
valid, and termination conditions.

- form: `(begin (define nonblank (lambda (v) (and (stringp v) (> (length v) 0)))) (define hist-entry-ok (lambda (h) (and (listp h) (numberp (assoc "iteration" h)) (nonblank (assoc "sub_query" h)) (numberp (assoc "handler_step" h)) (nonblank (assoc "answer" h)) (nonblank (assoc "region" h))))) (define all-hist-ok (lambda (hs) (if (is_null hs) true (and (hist-entry-ok (car hs)) (all-hist-ok (cdr hs)))))) (define no-dup-iters (lambda (hs seen) (if (is_null hs) true (let ((it (assoc "iteration" (car hs)))) (and (not (member it seen)) (no-dup-iters (cdr hs) (cons it seen))))))) (define st (if (listp decomp_state) decomp_state (list))) (define cfg (if (listp config) config (list))) (define iter (assoc "iteration" st)) (define hist (assoc "history" st)) (define status (assoc "status" st)) (define max-it (assoc "max_iterations" cfg)) (define e1 (if (not (numberp iter)) (list "iteration_not_numeric") (list))) (define e2 (if (not (listp hist)) (list "history_not_list") (list))) (define e3 (if (and (listp hist) (not (all-hist-ok hist))) (list "malformed_history_entry") (list))) (define e4 (if (and (listp hist) (not (no-dup-iters hist (list)))) (list "duplicate_iterations") (list))) (define e5 (if (not (member status (list "running" "completed" "terminated" "escalated"))) (list "invalid_status") (list))) (define e6 (if (and (numberp iter) (numberp max-it) (> iter max-it)) (list "iteration_exceeded") (list))) (define errors (append e1 e2 e3 e4 e5 e6)) (define health (cond ((member "iteration_exceeded" errors) "unhealthy") ((> (length errors) 0) "degraded") (t "healthy"))) (list (list "health" health) (list "errors" errors) (list "iteration" iter) (list "history_length" (if (listp hist) (length hist) 0))))`
- env: `{ "decomp_state": <from decomp-state.json after update>, "config": <from decomp-config.json> }`
- receipts:
  ```lisp-receipts
  {"gate":"RR-4","case":"healthy-running","env":{"decomp_state":{"iteration":3,"history":[{"iteration":1,"sub_query":"q1","handler_step":1,"answer":"a1","region":"SD"},{"iteration":2,"sub_query":"q2","handler_step":2,"answer":"a2","region":"SP"}],"status":"running"},"config":{"max_iterations":20}},"expected":{"health":"healthy","errors":[],"iteration":3,"history_length":2}}
  {"gate":"RR-4","case":"iteration-exceeded-unhealthy","env":{"decomp_state":{"iteration":25,"history":[],"status":"running"},"config":{"max_iterations":20}},"expected":{"health":"unhealthy","errors":["iteration_exceeded"],"iteration":25,"history_length":0}}
  {"gate":"RR-4","case":"duplicate-iterations-degraded","env":{"decomp_state":{"iteration":2,"history":[{"iteration":1,"sub_query":"q1","handler_step":1,"answer":"a1","region":"SD"},{"iteration":1,"sub_query":"q2","handler_step":1,"answer":"a2","region":"SD"}],"status":"running"},"config":{"max_iterations":20}},"expected":{"health":"degraded","errors":["duplicate_iterations"],"iteration":2,"history_length":2}}
  {"gate":"RR-4","case":"invalid-status-degraded","env":{"decomp_state":{"iteration":1,"history":[],"status":"bogus"},"config":{"max_iterations":20}},"expected":{"health":"degraded","errors":["invalid_status"],"iteration":1,"history_length":0}}
  {"gate":"RR-4","case":"malformed-history-degraded","env":{"decomp_state":{"iteration":1,"history":[{"iteration":1,"sub_query":"","handler_step":1,"answer":"a1","region":"SD"}],"status":"running"},"config":{"max_iterations":20}},"expected":{"health":"degraded","errors":["malformed_history_entry"],"iteration":1,"history_length":1}}
  ```

## Convergence

The improvement signal is external: steps routed as-planned versus
re-routed or overridden, counted from observed outcomes at task end. Keep
the run's `outcomes.jsonl` under the same effective
`{artifacts_dir}/skills/region-routing/{YYYY-MM-DD}-{subject}/` run directory:
one line per
plan step as it finished, `{"step": <the plan's step number>, "region":
<the region the step was actually executed in>, "overridden": <true when
the operator overrode the route>}`, and `iterations.jsonl` with one line
per re-entry at Step 2. After each use, check in `lisp_eval` (`RR-2`):
- form: `(begin (define max-iterations 2) (define text-of (lambda (row key) (if (stringp (assoc key row)) (assoc key row) ""))) (define num-of (lambda (row key) (if (numberp (assoc key row)) (assoc key row) nil))) (define plan (if (listp routing_plan) routing_plan (list))) (define outs (if (listp outcomes) outcomes (list))) (define region-planned (lambda (step rs) (if (is_null rs) "" (if (eq (num-of (car rs) "step") step) (text-of (car rs) "region") (region-planned step (cdr rs)))))) (define outcome-of (lambda (step os) (if (is_null os) (list) (if (eq (num-of (car os) "step") step) (car os) (outcome-of step (cdr os)))))) (define classify (lambda (p) (let ((o (outcome-of (num-of p "step") outs))) (cond ((is_null o) "unrecorded") ((eq (assoc "overridden" o) t) "overridden") ((string= (text-of o "region") (text-of p "region")) "as_planned") (t "re_routed"))))) (define tally (lambda (ps label) (if (is_null ps) 0 (+ (if (string= (classify (car ps)) label) 1 0) (tally (cdr ps) label))))) (define total (length plan)) (define as-planned (tally plan "as_planned")) (define unrecorded (tally plan "unrecorded")) (define ratio (if (= total 0) nil (/ as-planned total))) (define log (if (listp iterations) iterations (list))) (define iteration (+ (length log) 1)) (list (list "verdict" (cond ((= total 0) "no_plan") ((> unrecorded 0) "outcomes_incomplete") ((>= ratio 0.7) "done") ((>= iteration max-iterations) "stop-and-report") (t "iterate"))) (list "ratio" ratio) (list "as_planned" as-planned) (list "re_routed" (tally plan "re_routed")) (list "overridden" (tally plan "overridden")) (list "unrecorded" unrecorded) (list "total" total) (list "iteration" iteration)))`
- env: `{ "routing_plan": <the route output's row array>, "outcomes": <jq -s . outcomes.jsonl>, "iterations": <jq -s . iterations.jsonl, [] on the first pass> }`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate": "RR-2", "case": "three-of-four-as-planned-done", "env": {"routing_plan": [{"step":1,"region":"SD"},{"step":2,"region":"Sem-P"},{"step":3,"region":"SP"},{"step":4,"region":"Sem-D"}], "outcomes": [{"step":1,"region":"SD","overridden":false},{"step":2,"region":"Sem-P","overridden":false},{"step":3,"region":"SP","overridden":false},{"step":4,"region":"Sem-P","overridden":false}], "iterations": []}, "expected": {"verdict":"done","ratio":0.75,"as_planned":3,"re_routed":1,"overridden":0,"unrecorded":0,"total":4,"iteration":1}}
  {"gate": "RR-2", "case": "overridden-step-is-not-as-planned", "env": {"routing_plan": [{"step":1,"region":"SD"},{"step":2,"region":"Sem-P"},{"step":3,"region":"SP"},{"step":4,"region":"Sem-D"}], "outcomes": [{"step":1,"region":"SD","overridden":false},{"step":2,"region":"SD","overridden":false},{"step":3,"region":"SP","overridden":true},{"step":4,"region":"Sem-P","overridden":false}], "iterations": []}, "expected": {"verdict":"iterate","ratio":0.25,"as_planned":1,"re_routed":2,"overridden":1,"unrecorded":0,"total":4,"iteration":1}}
  {"gate": "RR-2", "case": "second-iteration-stops-and-reports", "env": {"routing_plan": [{"step":1,"region":"SD"},{"step":2,"region":"Sem-P"},{"step":3,"region":"SP"},{"step":4,"region":"Sem-D"}], "outcomes": [{"step":1,"region":"SD","overridden":false},{"step":2,"region":"SD","overridden":false},{"step":3,"region":"SP","overridden":true},{"step":4,"region":"Sem-P","overridden":false}], "iterations": [{"step":2}]}, "expected": {"verdict":"stop-and-report","ratio":0.25,"as_planned":1,"re_routed":2,"overridden":1,"unrecorded":0,"total":4,"iteration":2}}
  {"gate": "RR-2", "case": "exactly-70-percent-is-done", "env": {"routing_plan": [{"step":1,"region":"SD"},{"step":2,"region":"SD"},{"step":3,"region":"SD"},{"step":4,"region":"SD"},{"step":5,"region":"SD"},{"step":6,"region":"SD"},{"step":7,"region":"SD"},{"step":8,"region":"SD"},{"step":9,"region":"SD"},{"step":10,"region":"SD"}], "outcomes": [{"step":1,"region":"SD","overridden":false},{"step":2,"region":"SD","overridden":false},{"step":3,"region":"SD","overridden":false},{"step":4,"region":"SD","overridden":false},{"step":5,"region":"SD","overridden":false},{"step":6,"region":"SD","overridden":false},{"step":7,"region":"SD","overridden":false},{"step":8,"region":"SP","overridden":false},{"step":9,"region":"SP","overridden":false},{"step":10,"region":"SP","overridden":false}], "iterations": []}, "expected": {"verdict":"done","ratio":0.7,"as_planned":7,"re_routed":3,"overridden":0,"unrecorded":0,"total":10,"iteration":1}}
  {"gate": "RR-2", "case": "60-percent-iterates", "env": {"routing_plan": [{"step":1,"region":"SD"},{"step":2,"region":"SD"},{"step":3,"region":"SD"},{"step":4,"region":"SD"},{"step":5,"region":"SD"},{"step":6,"region":"SD"},{"step":7,"region":"SD"},{"step":8,"region":"SD"},{"step":9,"region":"SD"},{"step":10,"region":"SD"}], "outcomes": [{"step":1,"region":"SD","overridden":false},{"step":2,"region":"SD","overridden":false},{"step":3,"region":"SD","overridden":false},{"step":4,"region":"SD","overridden":false},{"step":5,"region":"SD","overridden":false},{"step":6,"region":"SD","overridden":false},{"step":7,"region":"SP","overridden":false},{"step":8,"region":"SP","overridden":false},{"step":9,"region":"SP","overridden":false},{"step":10,"region":"SP","overridden":false}], "iterations": []}, "expected": {"verdict":"iterate","ratio":0.6,"as_planned":6,"re_routed":4,"overridden":0,"unrecorded":0,"total":10,"iteration":1}}
  {"gate": "RR-2", "case": "unrecorded-outcomes-block", "env": {"routing_plan": [{"step":1,"region":"SD"},{"step":2,"region":"Sem-P"},{"step":3,"region":"SP"},{"step":4,"region":"Sem-D"}], "outcomes": [{"step":1,"region":"SD","overridden":false}], "iterations": []}, "expected": {"verdict":"outcomes_incomplete","ratio":0.25,"as_planned":1,"re_routed":0,"overridden":0,"unrecorded":3,"total":4,"iteration":1}}
  {"gate": "RR-2", "case": "no-plan", "env": {"routing_plan": [], "outcomes": [], "iterations": []}, "expected": {"verdict":"no_plan","ratio":null,"as_planned":0,"re_routed":0,"overridden":0,"unrecorded":0,"total":0,"iteration":1}}
  ```
- the form matches each plan step to its outcome by step number and classes it `as_planned` (same region, not overridden), `re_routed` or `overridden`; `ratio` is as-planned over the plan's steps. `done` requires at least 70% as-planned; `iterate` appends an iteration line and re-enters Step 2 for the task class; `stop-and-report` (the second iteration already logged) delivers the deviation record; `outcomes_incomplete` names how many plan steps have no outcome yet — record them before judging; `no_plan` when the plan is empty. The count comes
from the recorded outcomes, never from the model scoring its own plan.

## D/P labelling

| Step | Type | Oracle / critique |
|------|------|-------------------|
| 1 Assemble inputs | P | critiqued by the Step 3 invariant over the resulting plan |
| 2 Classify and route | P (PS's regime judgment and this skill's representation judgment) + D (`PS-3`) | `PS-3` before routing; the Step 3 form; the gates that fire at task end |
| 3 Check invariants | D | `PS-3` for the tag table, then `RR-1` for the plan in `lisp_eval` |
| 4 Place checkpoints | P | the operator's actual confirmations — asked, not assumed |
| 5 Deliver and execute | P/D per the plan's own assignments | the named gates |
| 5a Initialize DECOMP controller | D | file writes; `manifest.json` and `decomp-state.json` shapes |
| 5b DECOMP execution loop | P (decomposer sub-query generation) + D (`RR-3`, `RR-4`) | `RR-3` per sub-query; `RR-4` per iteration; handler gates |
| 5c Finalize DECOMP execution | D | `decomp-result.json` and `manifest.json` shapes; trace completeness; retention report |
| 6 Close the loop | P (deviation counts are observed) + D (ratio check) | recorded deviations; gemba walk |

## Registry Templates

| Template | Purpose |
|----------|---------|
| `route.j2` | Combine PS's per-step D/P tags with the syntactic/semantic axis and emit the routing plan: region, tools, gate, and role per step. |
| `decomp-decompose.j2` | DECOMP decomposer — given the routing plan (handler library) and execution history, generate the next sub-query and handler assignment, or [EOQ] to terminate. (arXiv:2210.02406) |
| `decomp-execute.j2` | Optional DECOMP execution-controller guide; Step 5b and RR-3/RR-4 remain authoritative. |

Template context variables (from the template's [inference] contract):
- `route.j2`: `task_description`, `steps`, `available_oracles`, `step_tags`
- `decomp-decompose.j2`: `task_description`, `routing_plan`, `history`, `iteration`, `max_iterations`
- `decomp-execute.j2`: `routing_plan`, `decomp_state`, `config`

Copyable context documents. Write each example below to a UTF-8 JSON file and pass its path as `context_path`, not as a wire-format `context` object; when using `context`, pass the complete JSON text string encoding the same object.

- `region-routing/route`: `{"task_description": "Audit and refactor a crate", "steps": ["Read module", "Propose edits", "Run tests"], "available_oracles": ["read_file", "edit_file", "cargo test", "operator"], "step_tags": [{"step": 1, "regime": "D", "oracle": "read_file", "critique": "file read result", "mismatch_diseases": [], "reasoning": "the source bytes are pinned"}, {"step": 2, "regime": "P:propose-verify", "oracle": "cargo test", "critique": "compiler and tests", "mismatch_diseases": [], "reasoning": "the model proposes an edit against messy source and the toolchain collapses it"}, {"step": 3, "regime": "D", "oracle": "cargo test", "critique": "test exit status", "mismatch_diseases": [], "reasoning": "the test result is pinned"}]}`

- `region-routing/decomp-decompose`: `{"task_description": "Audit and refactor a crate", "routing_plan": [{"step": 1, "region": "SD", "tools": ["read_file"], "role": "agent", "depends_on": []}, {"step": 2, "region": "SP", "tools": ["edit_file"], "role": "agent", "depends_on": [1]}], "history": [], "iteration": 0, "max_iterations": 20}`

- `region-routing/decomp-execute`: `{"routing_plan": [{"step": 1, "region": "SD", "tools": ["read_file"], "role": "agent", "gate": "exit 0"}], "decomp_state": {"iteration": 0, "status": "running", "history": []}, "config": {"max_iterations": 20}}`

## Regression case

The receipts below were re-executed through
`bash kask/scripts/check-skill-lisp-forms.sh` on 2026-12-22:

- Structural invariant, green: three sequential rows with valid regions,
  dependencies, tools, gates, roles, one scope-changing Sem-P checkpoint and
  both operator/other role coverage → `gate_passed: true`, `bad_steps: []`.
- Structural invariant, defects: remove step 1's tools, step 2's cross-region
  handoff gate and step 3's scope checkpoint → `gate_passed: false`,
  `bad_steps: [1,2,3]`.
- Derived shape: an empty `provided_steps` input accepts a 3–7 item
  `step_model`; a nonempty input requires exact length parity. `step_tags` must
  have one entry per routing row, in order, with numeric step ids: a missing
  or out-of-order tag fails `shape_ok` even when every routing row is valid.
- Process-regime handoff: `semantics-route-step` tags are collected in step
  order and checked by `PS-3` before `RR-1`; the route output carries the same
  `step_tags` sidecar unchanged.
- Convergence `RR-2` (its `lisp-receipts` block beside the form): a four-step plan with three outcomes in the planned region and one re-routed → `done`, ratio 0.75; one as-planned, two re-routed, one overridden → `iterate`, ratio 0.25; the same with one iteration logged → `stop-and-report`; one outcome recorded of four → `outcomes_incomplete` (3); an empty plan → `no_plan`.
- DECOMP `RR-3` (its `lisp-receipts` block beside the form): a valid first sub-query routing to an SD handler → `valid: true`; an [EOQ] termination signal → `valid: true`; a blank sub-query → `valid: false` with `sub_query_blank`; a handler_step not in the plan → `valid: false` with `handler_step_not_in_plan`; an unsatisfied dependency → `valid: false` with `depends_on_unsatisfied`; a non-boolean `is_eoq` → `valid: false` with `is_eoq_not_boolean`.
- DECOMP `RR-4` (its `lisp-receipts` block beside the form): a healthy running state with well-formed history → `health: "healthy"`; iteration exceeding max → `health: "unhealthy"` with `iteration_exceeded`; duplicate iteration numbers in history → `health: "degraded"` with `duplicate_iterations`; an invalid status value → `health: "degraded"` with `invalid_status`; a malformed history entry (blank sub_query) → `health: "degraded"` with `malformed_history_entry`.

The skill's forms are executed at use time, never anchored in code.
Front-matter parsing is pinned by
`cargo test -p agent_skills --lib shipped_skill_seed_all_parse_without_errors`;
the three registry templates were rendered with their copyable contexts on
2026-12-22.

## Constraints

- Region assignments are judgments (P) made checkable by the Step 3
  invariant (D) and by the gates that fire during execution — never present
  a plan as verified because it is well-formed.
- A row without tools, a valid region/role, a collapse/verification path,
  valid earlier dependencies, or a required scope checkpoint is the primary
  defect class `RR-1` exists to catch; a rejected plan carries exact bad step
  ids, never a model-authored counter.
- The operator is an oracle, not a rubber stamp: operator-role steps produce
  an asked question, or the plan states that confirmation is pending —
  assumed consent is not confirmation.
- Deviations are data, not embarrassments: a plan that never deviates on a
  task class with any entropy is suspect, not exemplary.
- Max 2 classification iterations, then deliver with failures listed.
- DECOMP controller mode (`execution_mode: "decomp_controller"`): the routing
  plan serves as the handler library; the decomposer generates sub-queries
  iteratively; `RR-3` validates each sub-query before execution; `RR-4`
  monitors execution health. A sub-query that fails `RR-3` is returned to the
  decomposer with the error — never executed. The operator is still an oracle:
  operator-role handlers ask their checkpoint question at execution time.
- DECOMP termination: the loop stops on [EOQ] from the decomposer, on
  `max_iterations` reached, on `RR-4` reporting `unhealthy`, or on operator
  escalation. The final answer is the last history entry's `answer`.
