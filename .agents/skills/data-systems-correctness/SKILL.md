---
name: data-systems-correctness
description: "Design and verify data-layer correctness — model access patterns and invariants, choose isolation/replication/partitioning deliberately, reproduce write skew/lost-update/phantom anomalies, and prove conflict-safe behavior with tests."
audience: user
dependencies: [tdd, code-review, grounding-verify]
---

# Data Systems Correctness

Design and verify data-layer correctness. The workload is the specification:
entities, access paths and invariants first; isolation, replication and
partitioning choices second; reproduced anomalies and prevention tests third.
The skill never asserts that a datastore is correct because its configuration
looks correct — an anomaly counts only when a test reproduces it, and a
prevention counts only when that test passes against the chosen control.

## Reference models

- Martin Kleppmann, *Designing Data-Intensive Applications* (2017) — root
  authority for the data-model, storage, replication, partitioning and
  consistency vocabulary, and for the read-then-write anomaly framing.
- Berenson et al., "A Critique of ANSI SQL Isolation Levels" (1995), and
  Adya, *Weak Consistency: A Generalized Theory and Optimistic
  Implementations for Distributed Transactions* (1999) — the root
  transaction-isolation sources. The anomaly names used here (dirty read,
  non-repeatable read, phantom, lost update, read skew, write skew) are cited
  from these papers, not redefined.
- Wondel.ai, `ddia-systems` (MIT, commit `436074a`) — implementation example
  only. It illustrates a DDIA-shaped model being exercised; it is not an
  authority for this skill's method.

Ontology anchors (recorded rungs, not private definitions): `transaction`
(SUMO upper), `serializability` (CSO), `software test` (derived),
`fault tolerance` (CSO), and PKO `process`.

The coarse terms this skill uses — **write skew, isolation level, data model,
partitioning, consistency, durability** — are reference-model citations to
the works above, not private ontology definitions. Where a term resolves only
to a coarse rung, the citation is the anchor and no local definition is
invented.

## Initial and target condition

- **Initial condition:** the datastore/schema/access patterns, the invariants
  the data must preserve, the current isolation configuration (or an explicit
  `unknown`), and the existing tests. A missing isolation configuration is
  recorded as `unknown`, never assumed from the vendor or the default.
- **Target condition:** the actual isolation level is documented; every
  in-scope read-then-write path is classified and carries an anomaly row;
  every non-reproduced row records its reason; every reproduced anomaly has a
  prevention test; the isolation/locking/optimistic-control decisions are
  recorded; `cargo test` and clippy pass; and no critical finding is open.
  Bounded PDCA, at most 3 iterations.

## When to Use

- A schema, datastore or data-access change must preserve invariants under
  concurrency: read-then-write paths, counters, balances, uniqueness,
  booking/scheduling, queue or state-machine transitions.
- You must choose or verify an isolation level, locking strategy, optimistic
  conflict control, replication or partitioning behavior against concrete
  anomalies.
- A suspected lost update, write skew or phantom must be reproduced by a test
  before a fix is claimed.
- An existing data-layer change needs a correctness review whose evidence is
  tests, not configuration prose.

## When NOT to Use

- Capacity sizing, throughput/latency targets or resource planning — route to
  `production-readiness`.
- Security review, injection or access-control audit — use `security-audit`.
- Production failover, chaos or disaster-recovery execution — out of scope;
  this skill produces tests and decisions, not production experiments.
- A single known bug with a stack trace — use `diagnose`; this skill audits
  the data-layer anomaly surface.
- Non-data-layer code — use `code-review` or the language-specific skill.

## D/P labelling (step types)

`render_template` is **D** (deterministic minijinja render) feeding **P** (the
model consumes the rendered prompt). Check signals come from `cargo`, `clippy`
and `lisp_eval` only — never from the model scoring its own output.

| Step | Type | Oracle / critic |
|------|------|-----------------|
| Prior context | D | `curator_memory_recall` returns stored rows; relevance is P, critiqued by the workload render |
| 1 Workload | D render → P | `render_template` is D; entity/path/invariant extraction is P, critiqued by step 2 and the operator |
| 2 Anomaly audit | D render → P | `render_template` is D; anomaly classification and interleavings are P; step 3's reproduction tests are the collapse path (when a concurrency anomaly is timing-sensitive, you may optionally use `debug_breakpoints` + `debug_session` + `debug_inspect` to hold one thread at a read/lock seam and observe the interleaving deterministically before locking it down as an automated `cargo test` prevention test, always cleaning up with `terminate` + `clear`) |
| 3 Implement | P + D | Isolation/locking/optimistic choices and test authoring are P, critiqued by `tdd`, `code-review` and the compiler; the anomaly tests are D |
| 4 Verify | D | `cargo test`, `cargo clippy`, and `lisp_eval` DS-1/DS-2/DS-3 over the measured counts; no model-typed signal |
| 5 Act | D | DS-3 branches on the measured `open_findings` and `iteration` |

## PDCA Loop

```
Plan:  Workload      → entities, paths, invariants, unknowns
Plan:  Anomaly audit → classify paths, reproduce anomalies, record decisions
Do:    Implement     → apply controls, add one prevention test per anomaly
Check: Verify        → cargo test + clippy; DS-1, DS-2, DS-3
Act:   Branch        → done → report; iterate → re-enter step 2 or 3;
                       stop-and-report → deliver with open items
```

At most 3 iterations. The bound lives in DS-3, not in prose.

## Instructions

### Prior context (before Plan 1)

1. Call `curator_memory_recall` for prior data-system analyses of this target:
   - `entity`: the datastore/schema name (or the project's data-system entity
     key);
   - if no entity key is known, use `curator_semantic_search` with query
     `"data-system correctness analysis <datastore/schema>"` and thread the
     relevant prior anomaly rows, isolation decisions and prevention tests
     into Plan 1. Prior decisions are evidence to re-check, not facts to
     assume — the current schema and tests are the ground.
2. If any MCP tool call fails at any point, call
   `curator_report_skill_use_issue` with `skill_name:
   "data-systems-correctness"`, the failing `tool_name`, the `error`, and a
   `failure_origin` classification. Continue with the best available
   information; label the affected output unverified.

### Plan 1 — Workload (entities, paths, invariants, unknowns)

1. Render `data-systems-correctness/workload` (or read
   `kask/registry/templates/data-systems-correctness/workload.j2`):
   ```json
   {
     "schema_context": "<datastore, schema, tables/collections, indexes, constraints>",
     "access_patterns": [
       {"operation": "<name>", "reads": ["<entity/field>"], "writes": ["<entity/field>"], "frequency": "<hot|warm|cold>", "transaction_boundary": "<current boundary>"}
     ],
     "invariants": ["<invariant that must hold under concurrency>"],
     "consistency_requirements": "<required read/write consistency, staleness and durability expectations>"
   }
   ```
2. Execute the rendered prompt. It returns `entities`, `paths`,
   `invariants`, `unknowns`.
3. Every `paths` row must state whether it is read-then-write
   (`read_then_write: true`), its `reads`, `writes`,
   `transaction_boundary`, and the invariant ids it can violate. An
   `unknowns` row is required for any unmeasured isolation configuration; do
   not infer it from the vendor.
4. Record `paths_total` and the paths that carry a classification. DS-1
   requires one decision per path and one anomaly row per read-then-write
   path; an unclassified path or missing anomaly row is an open finding,
   not a rounding error. The verify render and DS-1 check coverage by
   identity — do not type the counts.

### Plan 2 — Anomaly audit (classify, reproduce, decide)

1. Render `data-systems-correctness/anomaly-audit`:
   ```json
   {
     "paths": <Plan 1 paths>,
     "isolation_context": "<configured isolation level, locking, and how it was measured; 'unknown' when unmeasured>",
     "replication_context": "<topology, sync/async replication, read-your-writes and failover behavior; 'none' when single-node>",
     "code_context": "<the data-access code and transaction boundaries for the in-scope paths>"
   }
   ```
2. Execute the rendered prompt. It returns `anomaly_rows` and `decisions`.
3. For every in-scope read-then-write path, classify the anomaly exposure:
   lost update, write skew, phantom, dirty read, non-repeatable read, read
   skew — using the Berenson/Adya names as citations. Each `anomaly_rows`
   entry carries the concrete T1/T2 interleaving, a `reproduced` flag and the
   evidence: the test that reproduces it, or the reason it could not be
   reproduced. A read-only path needs no anomaly row unless a phantom or
   read-skew exposure is being recorded.
4. Each `decisions` entry records the chosen control (`isolation`, `locking`,
   or `optimistic`), its setting, the consistency/availability tradeoff, and
   `human_gate: "pending"` until the operator approves.
5. **Human gate:** isolation, replication and partitioning choices, and any
   consistency-versus-availability tradeoff, are the operator's decision.
   Present the options and their anomaly consequences; do not silently select
   one. Record the approved choice in `decisions` before Do 3.

### Do 3 — Implement (controls + prevention tests)

1. Render `data-systems-correctness/implement`:
   ```json
   {
     "anomaly_rows": <Plan 2 anomaly_rows>,
     "decisions": <Plan 2 decisions with approved choices>,
     "code_context": "<current data-access code to change>",
     "test_context": "<existing test harness, fixtures, database setup and test seams>"
   }
   ```
2. Execute the rendered prompt. It returns `changes` and `tests`.
3. Apply the chosen isolation/locking/optimistic conflict control with
   `edit_file`. Compose `tdd` for the red→green loop at the agreed test seam
   and `code-review` for the diff against the recorded decisions.
4. Every reproduced anomaly must have exactly one prevention test that fails
   against the old behavior and passes against the new control. A prevention
   test that was never red against the anomaly is not evidence; record the
   red/green observation in the test entry.
5. Keep the change minimal and data-layer-local. Do not add capacity sizing,
   security controls, or production failover execution.

### Check 4 — Verify (cargo, clippy, DS-1/DS-2/DS-3)

1. Run the checks and capture their exit signals:
   - `cargo test` for the affected crate(s) — the anomaly/prevention tests
     must pass. Set `tests_passed` to `1` only when the run exits 0.
   - `cargo clippy` for the affected crate(s) — no new warnings on the
     changed code.
2. Render `data-systems-correctness/verify`:
   ```json
   {
     "paths": <Plan 1 paths>,
     "anomaly_rows": <Plan 2 anomaly_rows, updated after Do 3 with prevention_test_passed>,
     "decisions": <Plan 2 decisions as recorded>,
     "isolation_level": "<measured isolation level, or empty string when unknown>",
     "test_results": {"cargo_test_exit": 0, "clippy_exit": 0, "tests": ["<test name and red/green observation>"]},
     "open_findings": [
       {"id": "<id>", "severity": "critical|high|medium|low", "summary": "<what remains open>", "source": "cargo|clippy|anomaly|decision", "path_id": "<path>"}
     ],
     "iteration": <current 1-based iteration>
   }
   ```
   It returns `verification` and `open_findings`. The render computes the
   counts from the supplied arrays; the `verification` object is the env
   source for DS-1/DS-2, and the `open_findings` array is the DS-3 input.
3. Call `lisp_eval` with DS-1 over the `paths`, `decisions`, and
   `anomaly_rows` arrays plus `tests_passed` from `verification`. The gate
   requires a non-empty path set, every path to have exactly one decision,
   every decision to name a known path, every read-then-write path to have an
   anomaly row, `reproduced` to be a boolean, every non-reproduced row to
   carry a non-empty reason, and every reproduced anomaly to have a passing
   prevention test. `false` means one of those conditions failed or the tests
   failed — an open finding.
4. Call `lisp_eval` with DS-2 over `isolation_level`, the `decisions` array,
   and the `open_findings` array. `false` means the actual isolation level is
   undocumented, a decision is unrecorded, or a critical finding is open.
5. Call `lisp_eval` with DS-3 over the `open_findings` array and the 1-based
   `iteration`. The gate counts the array in-form.

### Act 5 — Branch on DS-3

- `done` — write the report: documented isolation level, the path
  classification table, each reproduced anomaly with its prevention test and
  red/green evidence, the recorded decisions and their human-gate status, and
  the cargo/clippy results.
- `iterate` — re-enter **step 2** when the open findings are
  anomaly/classification/decision findings, or **step 3** when they are
  implementation/test findings. Carry the open findings as the iteration
  focus. At most 3 iterations total.
- `stop-and-report` — deliver the report with every open item listed, its
  severity, and what would close it. Never convert an open critical finding
  into a passing claim.

## Gates

All three gates read measured values. Do not type a count, isolation level, or
verdict into an env — take them from the `verification` object, the
`open_findings` array, and the iteration counter. Array-valued inputs must be
JSON arrays: the Lisp bridge decodes JSON null and `[]` identically as the
empty list, while scalar non-list values fail closed.

### DS-1 — path coverage and anomaly prevention (Check)

```lisp
(begin
  (define ps (if (listp paths) paths (list)))
  (define ds (if (listp decisions) decisions (list)))
  (define as (if (listp anomaly_rows) anomaly_rows (list)))
  (define same-id (lambda (a b) (and (stringp a) (stringp b) (string= a b))))
  (define id-of (lambda (p) (assoc "id" p)))
  (define valid-id (lambda (x) (and (stringp x) (not (string= x "")))))
  (define all-valid-ids (lambda (xs) (if (is_null xs) true (and (valid-id (id-of (car xs))) (all-valid-ids (cdr xs))))))
  (define id-known (lambda (id xs) (if (is_null xs) false (or (same-id id (id-of (car xs))) (id-known id (cdr xs))))))
  (define unique-ids (lambda (xs) (if (is_null xs) true (and (not (id-known (id-of (car xs)) (cdr xs))) (unique-ids (cdr xs))))))
  (define covered (lambda (p xs) (if (is_null xs) false (if (same-id (assoc "path_id" (car xs)) (id-of p)) true (covered p (cdr xs))))))
  (define all-covered (lambda (xs ys) (if (is_null xs) true (and (covered (car xs) ys) (all-covered (cdr xs) ys)))))
  (define known (lambda (d xs) (if (is_null xs) false (if (same-id (assoc "path_id" d) (id-of (car xs))) true (known d (cdr xs))))))
  (define all-known (lambda (xs ys) (if (is_null xs) true (and (known (car xs) ys) (all-known (cdr xs) ys)))))
  (define needs-anomaly (lambda (p) (not (eq (assoc "read_then_write" p) false))))
  (define anomaly-covered (lambda (p xs) (if (is_null xs) false (if (same-id (assoc "path_id" (car xs)) (id-of p)) true (anomaly-covered p (cdr xs))))))
  (define all-rtw-covered (lambda (xs ys) (if (is_null xs) true (and (or (not (needs-anomaly (car xs))) (anomaly-covered (car xs) ys)) (all-rtw-covered (cdr xs) ys)))))
  (define anomaly-known (lambda (a xs) (if (is_null xs) false (or (same-id (assoc "path_id" a) (id-of (car xs))) (anomaly-known a (cdr xs))))))
  (define all-anomaly-known (lambda (xs ys) (if (is_null xs) true (and (anomaly-known (car xs) ys) (all-anomaly-known (cdr xs) ys)))))
  (define boolp (lambda (x) (or (eq x true) (eq x false))))
  (define row-ok (lambda (a) (let ((r (assoc "reproduced" a))) (and (boolp r) (if (eq r true) (and (eq (assoc "prevention_test_passed" a) true) (stringp (assoc "evidence" a)) (not (string= (assoc "evidence" a) ""))) (and (stringp (assoc "evidence" a)) (not (string= (assoc "evidence" a) ""))))))))
  (define all-rows-ok (lambda (xs) (if (is_null xs) true (and (row-ok (car xs)) (all-rows-ok (cdr xs))))))
  (and (listp paths) (listp decisions) (listp anomaly_rows) (> (length ps) 0) (all-valid-ids ps) (unique-ids ps) (= (length ds) (length ps)) (all-covered ps ds) (all-known ds ps) (all-rtw-covered ps as) (all-anomaly-known as ps) (all-rows-ok as) (numberp tests_passed) (= tests_passed 1)))
```

- env:
  ```json
  {
    "paths": [{"id": "P1", "read_then_write": true}],
    "decisions": [{"path_id": "P1", "recorded": true}],
    "anomaly_rows": [{"path_id": "P1", "reproduced": false, "evidence": "serializable isolation excludes write skew"}],
    "tests_passed": 1
  }
  ```
  The gate requires `paths`, `decisions`, and `anomaly_rows` to be arrays,
  a non-empty path set with unique non-empty ids, checks path/decision
  coverage by identity, requires every read-then-write path to have an
  anomaly row, requires every anomaly row to name a known path, requires
  `reproduced` to be a boolean, requires every row to carry non-empty
  evidence, and requires every reproduced row to have a passing prevention
  test. A read-only path needs no anomaly row. `tests_passed` is `1` only
  when `cargo test` exited 0.
- receipts:
  ```lisp-receipts
  {"gate":"DS-1","case":"all-covered","env":{"paths":[{"id":"P1","read_then_write":true},{"id":"P2","read_then_write":false}],"decisions":[{"path_id":"P1"},{"path_id":"P2"}],"anomaly_rows":[{"path_id":"P1","reproduced":true,"prevention_test_passed":true,"evidence":"test"}],"tests_passed":1},"expected":true}
  {"gate":"DS-1","case":"read-only-path-needs-no-anomaly-row","env":{"paths":[{"id":"P1","read_then_write":false}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[],"tests_passed":1},"expected":true}
  {"gate":"DS-1","case":"unclassified-path","env":{"paths":[{"id":"P1","read_then_write":false},{"id":"P2","read_then_write":false},{"id":"P3","read_then_write":false}],"decisions":[{"path_id":"P1"},{"path_id":"P2"}],"anomaly_rows":[],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"duplicate-decision-masks-path","env":{"paths":[{"id":"P1","read_then_write":false},{"id":"P2","read_then_write":false}],"decisions":[{"path_id":"P1"},{"path_id":"P1"}],"anomaly_rows":[],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"unknown-decision-path","env":{"paths":[{"id":"P1","read_then_write":false}],"decisions":[{"path_id":"P1"},{"path_id":"typo"}],"anomaly_rows":[],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"missing-anomaly-row-for-rtw-path","env":{"paths":[{"id":"P1","read_then_write":true}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"non-reproduced-with-reason","env":{"paths":[{"id":"P1","read_then_write":true}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[{"path_id":"P1","reproduced":false,"evidence":"serializable isolation excludes write skew"}],"tests_passed":1},"expected":true}
  {"gate":"DS-1","case":"non-reproduced-without-reason","env":{"paths":[{"id":"P1","read_then_write":true}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[{"path_id":"P1","reproduced":false,"evidence":""}],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"unprevented-anomaly","env":{"paths":[{"id":"P1","read_then_write":true}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[{"path_id":"P1","reproduced":true,"prevention_test_passed":false,"evidence":"test"}],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"reproduced-without-evidence-fails","env":{"paths":[{"id":"P1","read_then_write":true}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[{"path_id":"P1","reproduced":true,"prevention_test_passed":true}],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"no-reproduction-clean","env":{"paths":[{"id":"P1","read_then_write":true}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[{"path_id":"P1","reproduced":false,"evidence":"no interleaving reproduces under serializable isolation"}],"tests_passed":1},"expected":true}
  {"gate":"DS-1","case":"missing-read-then-write-field-fails-closed","env":{"paths":[{"id":"P1"}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"non-boolean-reproduced-fails","env":{"paths":[{"id":"P1","read_then_write":true}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[{"path_id":"P1","reproduced":"true","evidence":"reason","prevention_test_passed":false}],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"empty-audit-fails","env":{"paths":[],"decisions":[],"anomaly_rows":[],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"empty-path-id-fails","env":{"paths":[{"id":"","read_then_write":false}],"decisions":[{"path_id":""}],"anomaly_rows":[],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"duplicate-path-ids-fails","env":{"paths":[{"id":"P1","read_then_write":false},{"id":"P1","read_then_write":false}],"decisions":[{"path_id":"P1"},{"path_id":"P1"}],"anomaly_rows":[],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"unknown-anomaly-path-fails","env":{"paths":[{"id":"P1","read_then_write":true}],"decisions":[{"path_id":"P1"}],"anomaly_rows":[{"path_id":"typo","reproduced":false,"evidence":"reason"}],"tests_passed":1},"expected":false}
  {"gate":"DS-1","case":"non-list-anomaly-rows-fails","env":{"paths":[{"id":"P1","read_then_write":false}],"decisions":[{"path_id":"P1"}],"anomaly_rows":"oops","tests_passed":1},"expected":false}
  ```
- `false` is a finding: name which conjunct failed before acting.

### DS-2 — documented isolation and recorded decisions (Check)

```lisp
(begin
  (define is-array (lambda (v) (or (eq v (list)) (and (listp v) (not (is_null v))))))
  (define ds (if (is-array decisions) decisions (list)))
  (define fs (if (is-array open_findings) open_findings (list)))
  (define severities (list "critical" "high" "medium" "low"))
  (define recorded (lambda (xs) (if (is_null xs) 0 (+ (if (eq (assoc "recorded" (car xs)) true) 1 0) (recorded (cdr xs))))))
  (define critical (lambda (xs) (if (is_null xs) 0 (+ (if (string= (assoc "severity" (car xs)) "critical") 1 0) (critical (cdr xs))))))
  (define finding-valid (lambda (f) (and (listp f) (not (is_null f)) (let ((s (assoc "severity" f))) (and (stringp s) (member s severities))))))
  (define findings-valid (lambda (xs) (if (is_null xs) t (and (finding-valid (car xs)) (findings-valid (cdr xs))))))
  (and (is-array decisions) (is-array open_findings) (stringp isolation_level) (not (string= isolation_level "")) (= (recorded ds) (length ds)) (findings-valid fs) (= (critical fs) 0)))
```

- env:
  ```json
  {
    "isolation_level": "serializable",
    "decisions": [{"path_id": "P1", "recorded": true}],
    "open_findings": [{"severity": "critical"}]
  }
  ```
  `isolation_level` is the measured level as a non-empty string; the gate
  requires `decisions` and `open_findings` to be arrays, every open finding to
  be an object whose `severity` is one of `critical`, `high`, `medium`, `low`,
  and no open finding at `critical`. A missing, unknown, differently cased, or
  non-object finding fails closed.
- receipts:
  ```lisp-receipts
  {"gate":"DS-2","case":"documented-and-decided","env":{"isolation_level":"serializable","decisions":[{"path_id":"P1","recorded":true},{"path_id":"P2","recorded":true}],"open_findings":[]},"expected":true}
  {"gate":"DS-2","case":"unknown-isolation","env":{"isolation_level":"","decisions":[],"open_findings":[]},"expected":false}
  {"gate":"DS-2","case":"unrecorded-decision","env":{"isolation_level":"read committed","decisions":[{"path_id":"P1","recorded":true},{"path_id":"P2","recorded":false}],"open_findings":[]},"expected":false}
  {"gate":"DS-2","case":"open-critical","env":{"isolation_level":"repeatable read","decisions":[{"path_id":"P1","recorded":true}],"open_findings":[{"severity":"critical"}]},"expected":false}
  {"gate":"DS-2","case":"non-list-decisions-fails","env":{"isolation_level":"serializable","decisions":"oops","open_findings":[]},"expected":false}
  {"gate":"DS-2","case":"non-list-open-findings-fails","env":{"isolation_level":"serializable","decisions":[],"open_findings":"oops"},"expected":false}
  {"gate":"DS-2","case":"uppercase-severity-fails","env":{"isolation_level":"serializable","decisions":[],"open_findings":[{"severity":"Critical"}]},"expected":false}
  {"gate":"DS-2","case":"unknown-severity-fails","env":{"isolation_level":"serializable","decisions":[],"open_findings":[{"severity":"catastrophic"}]},"expected":false}
  {"gate":"DS-2","case":"missing-severity-fails","env":{"isolation_level":"serializable","decisions":[],"open_findings":[{}]},"expected":false}
  {"gate":"DS-2","case":"non-object-finding-fails","env":{"isolation_level":"serializable","decisions":[],"open_findings":["critical"]},"expected":false}
  {"gate":"DS-2","case":"null-open-findings-fails","env":{"isolation_level":"serializable","decisions":[],"open_findings":null},"expected":false}
  {"gate":"DS-2","case":"documented-severities-pass","env":{"isolation_level":"serializable","decisions":[],"open_findings":[{"severity":"high"},{"severity":"medium"},{"severity":"low"}]},"expected":true}
  ```

### DS-3 — convergence (Act)

```lisp
(if (and (listp open_findings) (numberp iteration) (>= iteration 1)) (let ((n (length open_findings))) (cond ((= n 0) "done") ((>= iteration 3) "stop-and-report") (t "iterate"))) "invalid")
```

- env:
  ```json
  {"open_findings": [], "iteration": 1}
  ```
  `open_findings` is the verify output's array; the gate counts it in-form.
  `iteration` is the 1-based PDCA counter.
- receipts:
  ```lisp-receipts
  {"gate":"DS-3","case":"clean-done","env":{"open_findings":[],"iteration":1},"expected":"done"}
  {"gate":"DS-3","case":"open-iterate","env":{"open_findings":[{"severity":"high"},{"severity":"low"}],"iteration":1},"expected":"iterate"}
  {"gate":"DS-3","case":"bound-stop","env":{"open_findings":[{"severity":"high"},{"severity":"low"}],"iteration":3},"expected":"stop-and-report"}
  {"gate":"DS-3","case":"zero-iteration-invalid","env":{"open_findings":[],"iteration":0},"expected":"invalid"}
  {"gate":"DS-3","case":"non-list-findings-invalid","env":{"open_findings":-1,"iteration":1},"expected":"invalid"}
  ```
- `invalid` — stop and re-check the verify output; do not branch.

## Relationship to Other Skills

- **tdd** — supplies the red→green discipline for each prevention test; this
  skill supplies the anomaly and the seam.
- **code-review** — reviews the implemented change against the recorded
  decisions; this skill supplies the anomaly evidence.
- **grounding-verify** — verifies the final report's claims against the test
  output and decision record.
- **production-readiness** — receives capacity-sizing and production-failover
  questions routed out of this skill.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `workload.j2` | Model the datastore's entities, read-then-write access paths and invariants from the schema, access-pattern and consistency context, and name every unknown that blocks an isolation or anomaly decision. |
| `anomaly-audit.j2` | Classify every in-scope read-then-write path against the configured isolation and replication context, reproduce write skew, lost update and phantom anomalies with concrete interleavings, and record the isolation, locking or optimistic-control decision each path requires. |
| `implement.j2` | Implement the recorded isolation, locking or optimistic conflict-control decisions and add one prevention test per reproduced anomaly, returning the changes and the tests that prove conflict-safe behavior. |
| `verify.j2` | Verify the implemented data-layer changes against the reproduced anomaly rows and recorded decisions, reading only the supplied test results, and return the verification object and the open findings for the PDCA loop. |

Copyable context documents (field names and types from each template's
`[inference]` contract). Write each block below to a UTF-8 JSON file and pass
its path as `context_path`, not as a wire-format `context` object; when using
`context`, pass the complete JSON text string encoding the same object.

`data-systems-correctness/workload`:
```json
{
  "schema_context": "<datastore, schema, tables/collections, indexes, constraints>",
  "access_patterns": [{"operation": "<name>", "reads": ["<entity/field>"], "writes": ["<entity/field>"], "frequency": "<hot|warm|cold>", "transaction_boundary": "<current boundary>"}],
  "invariants": ["<invariant>"],
  "consistency_requirements": "<required read/write consistency, staleness and durability expectations>"
}
```

`data-systems-correctness/anomaly-audit`:
```json
{
  "paths": [{"id": "P1", "read_then_write": true, "reads": ["<entity/field>"], "writes": ["<entity/field>"], "transaction_boundary": "<boundary>", "invariants": ["I1"]}],
  "isolation_context": "<measured isolation level and locking, or 'unknown'>",
  "replication_context": "<topology and sync mode, or 'none'>",
  "code_context": "<data-access code and transaction boundaries>"
}
```

`data-systems-correctness/implement`:
```json
{
  "anomaly_rows": [{"path_id": "P1", "anomaly": "write_skew", "reproduced": true, "prevention_test_passed": false, "evidence": "<test>", "severity": "critical", "invariant_refs": ["I1"]}],
  "decisions": [{"path_id": "P1", "choice": "isolation", "setting": "serializable", "rationale": "<why>", "tradeoff": "<cost>", "human_gate": "approved", "recorded": true}],
  "code_context": "<current data-access code>",
  "test_context": "<test harness, fixtures, database setup and seams>"
}
```

`data-systems-correctness/verify`:
```json
{
  "paths": [{"id": "P1", "read_then_write": true}],
  "anomaly_rows": [{"path_id": "P1", "anomaly": "write_skew", "reproduced": true, "prevention_test_passed": true, "evidence": "<test>", "severity": "critical", "invariant_refs": ["I1"]}],
  "decisions": [{"path_id": "P1", "choice": "isolation", "setting": "serializable", "rationale": "<why>", "tradeoff": "<cost>", "human_gate": "approved", "recorded": true}],
  "isolation_level": "serializable",
  "test_results": {"cargo_test_exit": 0, "clippy_exit": 0, "tests": ["<test name and red/green observation>"]},
  "open_findings": [{"id": "F1", "severity": "high", "summary": "<open item>", "source": "anomaly", "path_id": "P1"}],
  "iteration": 1
}
```

## Regression case

The DS-1, DS-2 and DS-3 receipts above are executed live through
`bash kask/scripts/check-skill-lisp-forms.sh`: a fully covered workload with
reproduced-and-prevented anomalies passes; a read-only path with no anomaly
row passes; a non-reproduced row with a reason passes. An empty audit, an
empty or duplicate path id, an unclassified path, a duplicate decision that
masks a path, an unknown decision path, a read-then-write path with no
anomaly row, an anomaly row naming an unknown path, a non-boolean
`reproduced` flag, a row without evidence, an unprevented anomaly, an
undocumented isolation level, an unrecorded decision, an open critical
finding, and non-list array inputs each fail closed; DS-3
returns `done`, `iterate`, `stop-and-report`, and `invalid` on the measured
counts. The forms are executed at use time, never anchored in code.

## Constraints

- No capacity sizing: throughput, storage, latency-target and resource
  planning route to `production-readiness`.
- No security audit: injection, access control and secrets are out of scope.
- No production failover, chaos or disaster-recovery execution. This skill
  produces tests and decisions only.
- Human gates: consistency/availability tradeoffs and
  isolation/replication/partitioning choices require explicit operator
  approval before implementation; record the approval in `decisions`.
- Every reproduced anomaly needs a prevention test that was red against the
  anomaly and green against the control. A test that never failed proves
  nothing. After the test passes, set that anomaly row's
  `prevention_test_passed` to true and carry the updated row into Check 4;
  the verify render and DS-1 count it in-form.
- Coarse anomaly and data-system terms are reference-model citations, not
  private ontology definitions.
- If any tool call fails, call `curator_report_skill_use_issue` with
  `skill_name: "data-systems-correctness"`, the tool name, the error and
  `failure_origin`; continue with the best available information and label
  the affected output unverified.
- Run artifacts (test logs, interleaving notes) live in the run directory,
  never in the skill folder.
