---
name: production-readiness
description: "audit and harden a service for real production — integration-point timeouts, bounded retries/backoff, circuit breakers, bulkheads, health checks, observability, honest capacity estimates, deploy/rollback verification."
audience: user
dependencies: [code-review, tdd, grounding-verify]
---

# Production Readiness

Audit and harden a service for real production. The unit of work is one
in-scope service and its outbound integration points; the loop ends when
every integration point has explicit timeout/retry/breaker/bulkhead
decisions, a capacity estimate and a deploy/rollback plan are recorded,
`cargo test` and clippy pass, and no critical finding remains open. The
loop is bounded: at most 3 iterations, then stop and report what is still
open rather than implying readiness.

## Reference models

- Michael T. Nygard, *Release It! Design and Deploy Production-Ready
  Software*, 2nd ed. (2018) — root authority for the stability patterns
  (timeouts, bounded retries with backoff, circuit breaker, bulkhead),
  capacity reasoning, and deploy/release discipline.
- Alex Xu, *System Design Interview* (2020) — secondary estimation source
  for back-of-envelope QPS, peak, and storage estimates.
- Wondel.ai `release-it` and `system-design` (MIT, commit `436074a`) —
  implementation examples only, never authority.

Ontology anchors (resolve with `onto_anchor` at use time): **fault
tolerance** (CSO domain supplement), **observability** (CSO),
**software test** (derived), **PKO process** (Procedural Knowledge
Ontology). The coarse pattern terms used here — timeout, bounded
retry/backoff, circuit breaker, bulkhead, health check, QPS, peak
multiplier — are reference-model citations to Nygard and Xu, not private
ontology definitions; this skill mints no ontology terms.

## Initial and target condition

- **Initial condition:** service code, in-scope flows, outbound
  dependencies, load reality (or explicit unknowns), and existing tests.
  Current state is measured by reading the code and running the existing
  test/clippy baseline.
- **Target condition:** every in-scope integration point has explicit
  timeout/retry/breaker/bulkhead decisions; a capacity estimate is
  recorded; a health/observability and rollback plan is recorded; tests
  and clippy pass; no open critical findings.

## When to Use

- Before exposing a service to production traffic or a new class of
  traffic, when outbound calls can hang, retry-storm, or exhaust shared
  resources.
- When a service has implicit timeouts, unbounded retries, no circuit
  breakers or bulkheads, or health checks that do not reflect real
  readiness.
- When a launch needs an honest capacity estimate (average QPS, peak QPS,
  storage) and a deploy/rollback plan with named human gates.
- When an existing service needs a bounded hardening pass whose result is
  checkable by tests, clippy, and deterministic gates rather than by the
  model's own assessment.

## When NOT to Use

- Executing chaos experiments or failure injection — this skill decides
  and tests stability behavior; it does not inject failures into running
  systems.
- Data-layer design (schema, indexing, consistency, storage-engine
  choices) — route to `data-systems-correctness`.
- Security review or threat modeling — route to `security-audit`.
- Reviewing a change against its stated spec — use `code-review`.
- Proving that a service will survive production; the result is an honest
  bounded audit, not a guarantee.

## D/P labelling (step types)

`render_template` is **D** (deterministic minijinja render) feeding **P**
(model consumption) at every render point. The audit and hardening
judgments are P, critiqued by the operator and by the named oracles; the
check signals are D and never the model's self-score.

| Step | Type | Oracle / critic |
|------|------|-----------------|
| 1 Intake | P | Operator confirms scope, SLOs, and explicit unknowns; the `intake` render is D feeding P. |
| 2 Audit | P | Operator critique plus file:line evidence for every finding; the `audit` render is D feeding P. |
| 3 Harden | P + D | `tdd` drives red→green at confirmed seams; `cargo test` is the D oracle. The `harden` render is D feeding P. |
| 4 Capacity/release | P + D | Human gates on SLOs, thresholds, capacity assumptions, and rollback; PR-2 recomputes the arithmetic in step 5. The `capacity` render is D feeding P. |
| 5 Verify | D | `cargo test`, `cargo clippy`, and `lisp_eval` gates PR-1/PR-2/PR-3. The `verify` render is D feeding P; it computes counts from the supplied arrays and does not branch the loop. |
| 6 Act | D | PR-3 branches `done` / `iterate` / `stop-and-report`; maximum 3 iterations. |

## Instructions

Before step 1, call `curator_memory_recall` for prior analyses of this
service (entity `service:<service-name>`, or the exact entity used by
prior runs) and thread relevant findings into intake. If any MCP tool
call fails, call `curator_report_skill_use_issue` with
`skill_name: "production-readiness"`, the failed `tool_name`, and the
`error`, then continue with the best available information — do not
abort and do not silently skip the failed check.

### 1. Intake (Plan)

1. Call `render_template` with template ref `production-readiness/intake`
   (resolves to `kask/registry/templates/production-readiness/intake.j2`):

   ```json
   {
     "service_context": "<service code, architecture, and in-scope flows>",
     "dependencies": ["<outbound dependency>", "<outbound dependency>"],
     "load_context": "<known load reality, or explicit unknowns>",
     "slo_context": "<SLOs, or 'unset — human gate'>"
   }
   ```

2. Following the template, emit `scope`, `integration_points`, `load`, and
   `unknowns`. Every outbound dependency becomes an integration point;
   every missing load or SLO fact becomes an explicit unknown rather than
   an invented number.
3. Human gate: the operator confirms scope, SLOs, and the unknowns that
   must be resolved before capacity can be estimated.

### 2. Audit (Plan)

1. Read the code around every integration point and record file:line
   evidence. Do not opine on code you have not read.
2. Call `render_template` with template ref `production-readiness/audit`:

   ```json
   {
     "scope": "<step 1 scope>",
     "integration_points": [<step 1 integration_points>],
     "code_context": "<relevant source excerpts with file:line>"
   }
   ```

3. Following the template, emit `findings` and `audit_rows`. One audit row
   per integration point records explicit timeout, bounded-retry/backoff,
   circuit-breaker, bulkhead, health-check, and observability decisions.
   A missing decision is a finding, not an assumption.
4. If a finding is really a data-layer or security concern, route it to
   `data-systems-correctness` or `security-audit` instead of absorbing it
   here.

### 3. Harden (Do)

1. Call `render_template` with template ref `production-readiness/harden`:

   ```json
   {
     "audit_rows": [<step 2 audit_rows>],
     "code_context": "<current source at the confirmed seams>",
     "test_context": "<existing tests, test seams, cargo test baseline>"
   }
   ```

2. Apply the confirmed decisions at real code seams: explicit timeouts,
   bounded retries with backoff (and jitter where the client supports it),
   circuit breakers, bulkheads, and health checks. Keep changes surgical
   and consistent with the surrounding code. Do not execute chaos or
   failure injection.
3. Add tests at confirmed seams through the `tdd` skill: one failing test
   (red), the minimal change, then green. Tests assert the stability
   decision (for example: the call times out, the retry budget is
   bounded, the breaker opens, the bulkhead rejects), not a mock's
   existence.
4. Emit `changes` and `tests`.

### 4. Capacity/release (Do)

1. Call `render_template` with template ref
   `production-readiness/capacity`:

   ```json
   {
     "load": <step 1 load object, including explicit unknowns>,
     "capacity_inputs": {
       "dau": <daily active users>,
       "actions": <actions per user per day>,
       "peak_mult": <peak multiplier, >= 1>,
       "records_per_day": <records written per day>,
       "record_bytes": <average bytes per record>,
       "retention_days": <retention in days>
     },
     "release_context": "<deploy path, environments, rollback mechanism>"
   }
   ```

2. The template renders the deterministic arithmetic: average QPS =
   `dau * actions / 86400`, peak QPS = `avg * peak_mult`, storage bytes =
   `records_per_day * record_bytes * retention_days`. If any input is
   unknown, leave it unknown and stop for the human gate — do not
   substitute a plausible number.
3. Record `capacity_model` and `release_plan`. Human gate: the operator
   approves capacity assumptions, alert/rollback thresholds, and the
   rollback plan before they are treated as decisions.

### 5. Verify (Check)

1. Run `cargo test` and `cargo clippy` for the touched crates (per repo
   `.rules`; use the repo clippy entry when one is prescribed). Record
   the actual exit codes and summaries. `tests_passed` is `1` only when
   `cargo test` exits 0; `clippy_exit` is clippy's real exit code.
2. Call `lisp_eval` for **PR-1** (coverage and machine-check gate):

   - form: `(begin (define ips (if (listp integration_points) integration_points (list))) (define rows (if (listp audit_rows) audit_rows (list))) (define findings (if (listp open_findings) open_findings (list))) (define critical (lambda (xs) (if (is_null xs) 0 (+ (if (string= (assoc "severity" (car xs)) "critical") 1 0) (critical (cdr xs)))))) (define same-id (lambda (a b) (and (stringp a) (stringp b) (string= a b)))) (define ip-name (lambda (ip) (assoc "name" ip))) (define valid-name (lambda (ip) (let ((n (ip-name ip))) (and (stringp n) (not (string= n "")))))) (define all-valid-names (lambda (xs) (if (is_null xs) true (and (valid-name (car xs)) (all-valid-names (cdr xs)))))) (define name-known (lambda (n xs) (if (is_null xs) false (or (same-id n (ip-name (car xs))) (name-known n (cdr xs)))))) (define unique-names (lambda (xs) (if (is_null xs) true (and (not (name-known (ip-name (car xs)) (cdr xs))) (unique-names (cdr xs)))))) (define covered (lambda (ip xs) (if (is_null xs) false (if (and (same-id (assoc "integration_point" (car xs)) (ip-name ip)) (eq (assoc "audited" (car xs)) true)) true (covered ip (cdr xs)))))) (define all-covered (lambda (xs ys) (if (is_null xs) true (and (covered (car xs) ys) (all-covered (cdr xs) ys))))) (define known (lambda (row xs) (if (is_null xs) false (if (same-id (assoc "integration_point" row) (ip-name (car xs))) true (known row (cdr xs)))))) (define all-known (lambda (xs ys) (if (is_null xs) true (and (known (car xs) ys) (all-known (cdr xs) ys))))) (and (listp integration_points) (listp audit_rows) (listp open_findings) (all-valid-names ips) (unique-names ips) (= (length rows) (length ips)) (all-covered ips rows) (all-known rows ips) (= (critical findings) 0) (numberp tests_passed) (= tests_passed 1) (numberp clippy_exit) (= clippy_exit 0)))`
   - env: `{ "integration_points": <step 1 integration_points>, "audit_rows": <array of audit rows>, "open_findings": <array of open findings>, "tests_passed": <int>, "clippy_exit": <int> }`

     The gate requires `integration_points`, `audit_rows`, and `open_findings`
     to be arrays (JSON null and `[]` both decode to the empty list; scalar
     non-list values fail closed), unique non-empty integration-point names,
     every integration point to have exactly one audited row, and every audit
     row to name a known integration point; it counts `critical` findings
     in-form. The model never types those counts.

   - receipts:

     ```lisp-receipts
     {"gate":"PR-1","case":"all-audited-clean","env":{"integration_points":[{"name":"db"},{"name":"stripe"}],"audit_rows":[{"integration_point":"db","audited":true},{"integration_point":"stripe","audited":true}],"open_findings":[],"tests_passed":1,"clippy_exit":0},"expected":true}
     {"gate":"PR-1","case":"no-integration-points-clean","env":{"integration_points":[],"audit_rows":[],"open_findings":[],"tests_passed":1,"clippy_exit":0},"expected":true}
     {"gate":"PR-1","case":"duplicate-integration-point-names-fails","env":{"integration_points":[{"name":"db"},{"name":"db"}],"audit_rows":[{"integration_point":"db","audited":true},{"integration_point":"db","audited":true}],"open_findings":[],"tests_passed":1,"clippy_exit":0},"expected":false}
     {"gate":"PR-1","case":"empty-integration-point-name-fails","env":{"integration_points":[{"name":""}],"audit_rows":[{"integration_point":"","audited":true}],"open_findings":[],"tests_passed":1,"clippy_exit":0},"expected":false}
     {"gate":"PR-1","case":"non-list-integration-points-fails","env":{"integration_points":"oops","audit_rows":[],"open_findings":[],"tests_passed":1,"clippy_exit":0},"expected":false}
     {"gate":"PR-1","case":"non-list-open-findings-fails","env":{"integration_points":[{"name":"db"}],"audit_rows":[{"integration_point":"db","audited":true}],"open_findings":"oops","tests_passed":1,"clippy_exit":0},"expected":false}
     {"gate":"PR-1","case":"omitted-integration-point-fails","env":{"integration_points":[{"name":"db"},{"name":"stripe"}],"audit_rows":[{"integration_point":"db","audited":true}],"open_findings":[],"tests_passed":1,"clippy_exit":0},"expected":false}
     {"gate":"PR-1","case":"duplicate-row-masks-missing-fails","env":{"integration_points":[{"name":"db"},{"name":"stripe"}],"audit_rows":[{"integration_point":"db","audited":true},{"integration_point":"db","audited":true}],"open_findings":[],"tests_passed":1,"clippy_exit":0},"expected":false}
     {"gate":"PR-1","case":"unaudited-dependency-fails","env":{"integration_points":[{"name":"db"},{"name":"stripe"}],"audit_rows":[{"integration_point":"db","audited":true},{"integration_point":"stripe","audited":false}],"open_findings":[],"tests_passed":1,"clippy_exit":0},"expected":false}
     {"gate":"PR-1","case":"open-critical-fails","env":{"integration_points":[{"name":"db"}],"audit_rows":[{"integration_point":"db","audited":true}],"open_findings":[{"severity":"critical"}],"tests_passed":1,"clippy_exit":0},"expected":false}
     {"gate":"PR-1","case":"clippy-failure-fails","env":{"integration_points":[{"name":"db"}],"audit_rows":[{"integration_point":"db","audited":true}],"open_findings":[],"tests_passed":1,"clippy_exit":101},"expected":false}
     ```

3. Call `lisp_eval` for **PR-2** (capacity arithmetic gate). Map the
   `capacity_model` fields to the gate's reported inputs:
   `reported_avg = capacity_model.avg_qps`,
   `reported_peak = capacity_model.peak_qps`, and
   `reported_storage = capacity_model.storage_bytes`. PR-2 recomputes them
   from the raw inputs, so model arithmetic cannot pass by assertion:

   - form: `(and (numberp dau) (>= dau 0) (numberp actions) (>= actions 0) (numberp peak_mult) (>= peak_mult 1) (numberp records_per_day) (>= records_per_day 0) (numberp record_bytes) (>= record_bytes 0) (numberp retention_days) (>= retention_days 0) (numberp reported_avg) (numberp reported_peak) (numberp reported_storage) (let ((avg (/ (* dau actions) 86400)) (peak (* avg peak_mult)) (storage (* records_per_day record_bytes retention_days))) (and (= reported_avg avg) (= reported_peak peak) (= reported_storage storage))))`
   - env: `{ "dau": <number>, "actions": <number>, "peak_mult": <number>, "records_per_day": <number>, "record_bytes": <number>, "retention_days": <number>, "reported_avg": <number>, "reported_peak": <number>, "reported_storage": <number> }`

   - receipts:

     ```lisp-receipts
     {"gate":"PR-2","case":"clean-arithmetic","env":{"dau":86400,"actions":1,"peak_mult":2,"records_per_day":1000,"record_bytes":500,"retention_days":30,"reported_avg":1.0,"reported_peak":2.0,"reported_storage":15000000},"expected":true}
     {"gate":"PR-2","case":"peak-mismatch-fails","env":{"dau":86400,"actions":1,"peak_mult":2,"records_per_day":1000,"record_bytes":500,"retention_days":30,"reported_avg":1.0,"reported_peak":3.0,"reported_storage":15000000},"expected":false}
     {"gate":"PR-2","case":"storage-mismatch-fails","env":{"dau":86400,"actions":1,"peak_mult":2,"records_per_day":1000,"record_bytes":500,"retention_days":30,"reported_avg":1.0,"reported_peak":2.0,"reported_storage":1500000},"expected":false}
     {"gate":"PR-2","case":"peak-multiplier-below-one-fails","env":{"dau":86400,"actions":1,"peak_mult":0,"records_per_day":1000,"record_bytes":500,"retention_days":30,"reported_avg":1.0,"reported_peak":0.0,"reported_storage":15000000},"expected":false}
     ```

4. Call `lisp_eval` for **PR-3** (loop control). `iteration` is 1-based;
   the maximum is 3:

   - form: `(if (and (listp open_findings) (numberp iteration) (>= iteration 1)) (let ((n (length open_findings))) (cond ((= n 0) "done") ((>= iteration 3) "stop-and-report") (t "iterate"))) "invalid")`
   - env: `{ "open_findings": <array of open findings>, "iteration": <int> }`

     The gate counts the array in-form; the model never types the count.

   - receipts:

     ```lisp-receipts
     {"gate":"PR-3","case":"clean-done","env":{"open_findings":[],"iteration":1},"expected":"done"}
     {"gate":"PR-3","case":"open-findings-iterate","env":{"open_findings":[{"severity":"high"},{"severity":"low"}],"iteration":1},"expected":"iterate"}
     {"gate":"PR-3","case":"bound-exhausted-stops","env":{"open_findings":[{"severity":"high"},{"severity":"low"}],"iteration":3},"expected":"stop-and-report"}
     {"gate":"PR-3","case":"zero-open-at-bound-is-done","env":{"open_findings":[],"iteration":3},"expected":"done"}
     {"gate":"PR-3","case":"non-list-findings-invalid","env":{"open_findings":-1,"iteration":1},"expected":"invalid"}
     ```

5. Render `production-readiness/verify` to assemble the record:

   ```json
   {
     "integration_points": [<step 1 integration_points>],
     "audit_rows": [<step 2 audit_rows, updated after hardening>],
     "capacity_model": <step 4 capacity_model>,
     "test_results": {
       "tests_passed": <0 or 1>,
       "clippy_exit": <cargo clippy exit code>,
       "pr_1": <PR-1 boolean>,
       "pr_2": <PR-2 boolean>,
       "pr_3": "<PR-3 result>",
       "cargo_test_summary": "<verbatim summary>",
       "clippy_summary": "<verbatim summary>"
     },
     "open_findings": [<findings still open after hardening>],
     "iteration": <current 1-based iteration>
   }
   ```

   It emits `verification` and `open_findings`. PR-1 is evaluated over
   `integration_points` and `audit_rows` plus the `verification` object's
   `tests_passed` and `clippy_exit`; PR-2 over the capacity inputs and the
   mapped `reported_*` values. PR-3 is authoritative; the render does not
   branch the loop.

### 6. Act

- **PR-3 `done`:** deliver the report: scope, integration-point audit
  rows, changes and tests, capacity model, release/rollback plan,
  `cargo test`/clippy evidence, PR-1/PR-2 `true`, and PR-3 `done`. Run
  `grounding-verify` over the report's load-bearing claims (citations,
  arithmetic, capacity numbers) before delivery.
- **PR-3 `iterate`:** carry `open_findings` into the next iteration.
  Re-enter step 2 when audit rows or decisions are incomplete, or step 3
  when hardening or tests are incomplete. Increment `iteration`; do not
  reset the bound.
- **PR-3 `stop-and-report`:** deliver what exists with every open item,
  unverified assumption, and required human decision named. Never imply
  the service is production-ready.
- **PR-3 `invalid`:** stop and re-measure the counts before branching.

## Relationship to Other Skills

- **code-review**: reviews a change against its spec; a hardening diff can
  be routed there before delivery.
- **tdd**: supplies the red→green seam discipline for every hardening
  test.
- **grounding-verify**: checks that the final report's claims, citations,
  and capacity arithmetic are grounded.
- **data-systems-correctness**: owns data-layer design findings.
- **security-audit**: owns security findings.
- **diagnose**: takes over when a stability test exposes a defect whose
  root cause is not yet isolated.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `intake.j2` | Scope the service for production readiness: identify in-scope flows, enumerate outbound integration points, capture load reality and SLO context, and surface explicit unknowns; this is an LLM-bearing prompt and the render itself is deterministic. |
| `audit.j2` | Audit each in-scope integration point for explicit timeouts, bounded retries with backoff, circuit breakers, bulkheads, health checks, and observability, emitting findings and audit rows with file:line evidence; this is an LLM-bearing prompt and the render itself is deterministic. |
| `harden.j2` | Apply confirmed audit decisions at real code seams — timeouts, bounded retries with backoff, circuit breakers, bulkheads, and health checks — with tests that fail before the fix and pass after; this is an LLM-bearing prompt and the render itself is deterministic. |
| `capacity.j2` | Compute an honest capacity model of average QPS, peak QPS, and storage from explicit assumptions, and record a deploy and rollback plan with human-gated thresholds; this is an LLM-bearing prompt and the render itself is deterministic. |
| `verify.j2` | Reconcile audit rows, the capacity model, and test and clippy results into a verification record and the remaining open findings; this is an LLM-bearing prompt and the render itself is deterministic. |

Render with `render_template` using the template ref
`production-readiness/<name>` and the copyable context block in the step
that uses it.

## Constraints

- No chaos or failure-injection execution. Stability behavior is decided,
  implemented, and tested in code; failures are not injected into running
  systems.
- No data-layer design; route schema, indexing, consistency, and
  storage-engine questions to `data-systems-correctness`.
- No security audit; route security findings to `security-audit`.
- Human gates are required for SLOs, alert/rollback thresholds, capacity
  assumptions, and the rollback plan. The agent proposes; the operator
  decides.
- Call `curator_memory_recall` for prior service analyses before starting,
  and `curator_report_skill_use_issue` on any tool failure.
- All capacity arithmetic and all gate verdicts go through `lisp_eval`
  (PR-1/PR-2/PR-3). Check signals come from `cargo test`, `cargo clippy`,
  and `lisp_eval`, never from a model self-score.
- Findings carry file:line evidence; an uncited finding is not a finding.
- At most 3 iterations; `stop-and-report` is a valid terminal state and
  must list every open item.