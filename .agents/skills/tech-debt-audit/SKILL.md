---
name: tech-debt-audit
description: "Read-only whole-repo or scoped technical debt audit and longitudinal ledger over hkask-td-probe telemetry, TD-1/TD-2 Lisp gates, and Lean-checked governance invariants. Never edits source code; routes approved repayment to refactor-architecture, code-simplifier, tdd, or kanban-task-management."
audience: user
dependencies: [refactor-architecture, code-simplifier, code-review]
---

# Tech Debt Audit

Read-only longitudinal technical-debt sensing, triage, and ledger reconciliation.
Combines deterministic telemetry (`hkask-td-probe` — filtered git churn, Rust AST
complexity/error-masking/SATD, and repo ratchet baselines), probabilistic
diagnosis (`td-orient.j2`, `td-diagnose.j2`, `td-reconcile.j2`), deterministic
policy gates (`TD-1` Interest × Principal tiering, `TD-2` repeat-run ledger
conservation), and machine-checked finite governance invariants
(`kask/lean/td_governance_invariants.lean`). Never edits source code; routes
operator-approved repayment to one owning skill.

## Reference models

- **Kruchten, Nord & Ozkaya, *Managing Technical Debt* (SEI/Addison-Wesley, 2019)**
  — Principal (remediation cost), Interest (recurring friction), and Interest
  Probability (change frequency), plus eliminate / reduce / mitigate-or-accept
  dispositions (`onto_anchor` → `cso:technical_debt`).
- **Li, Avgeriou & Liang (2015), *Journal of Systems and Software***
  (`doi:10.1016/j.jss.2014.12.027`) — 10-type TD taxonomy and 8-activity TDM
  lifecycle.
- **Tornhill & Borg (2022), *Code Red* (TechDebt '22)** + **Muzammil et al. (MSR
  2026)** — Hotspots = Complexity × Change Frequency, with bot/lockfile filtering.
- **GitClear (2026), *The Maintainability Gap*** — AI-era debt signals (block
  duplication, error-masking constructs, copy/paste vs. reuse).
- **Simback, `ksimback/tech-debt-skill` (MIT, 2026)** — implementation inspiration
  for the mandatory "looks bad but is actually fine" register and repeat-run
  stable-ID reconciliation; superseded here by deterministic telemetry, Lisp
  gates, and canonical artifact storage.

## Initial and target condition

- **Initial condition:** a target repository/subtree scope, `hkask-td-probe`
  deterministic telemetry (`td-telemetry-v1`), optional `prior_ledger` from a
  previous run, and the operator's read-only audit request.
- **Target condition:** `TD-1` classifies every diagnosed candidate with zero
  invalid inputs (and drops uncited candidates via `reject_missing_citation`),
  `TD-2` returns `verdict: "valid"` with zero dropped IDs, zero unverified
  `RESOLVED` rows, zero unjustified `ACCEPTED_FINE` rows, and zero duplicate IDs,
  and the durable ledger + summary are written under
  `~/Documents/zk-data/skills/tech-debt-audit/{YYYY-MM-DD}-{scope}/` with zero
  source-file edits. Bounded repair: at most 2 repair passes per failed gate
  (`TD-1` or `TD-2`); if still failing after 2 passes, halt and report the named
  defects.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|------|------|-------------------|
| 1. Telemetry (`hkask-td-probe`) | D | `cargo run -q -p hkask-td-probe` JSON output (`td-telemetry-v1`) |
| 2. Orientation (`td-orient.j2`) | P | `read_file` verification of manifests/docs/hotspots; operator review |
| 3. Diagnosis (`td-diagnose.j2`) | P | verbatim `file:line` citations, falsifiers, mandatory `considered_and_rejected` |
| 4. Priority tiering (`TD-1`) | D | `lisp_eval` (`TD-1`); formal policy properties proved in `kask/lean/td_governance_invariants.lean` |
| 5. Ledger reconciliation (`td-reconcile.j2` + `TD-2`) | P (draft) → D (gate) | `lisp_eval` (`TD-2`) + `git diff --stat` + code reads for `RESOLVED` |
| 6. Repayment decision & routing | Human PI | Operator selects eliminate / reduce / accept; edits route to `refactor-architecture`, `code-simplifier`, `tdd`, or `kanban-task-management` |

## When to Use

- Whole-repo or crate/directory technical-debt audits that need measured churn ×
  complexity hotspots rather than ad-hoc checklists.
- Longitudinal repeat-run debt tracking across commits with stable IDs (`F001`,
  `NEW`, `OPEN`, `RESOLVED`, `ACCEPTED_FINE`) and a durable Chesterton's Fence
  register ("looks bad but is actually fine").
- Prioritizing where to invest refactoring effort based on Kruchten's Principal
  vs. Interest × Churn before starting a `refactor-architecture` migration.

## When NOT to Use

- Reviewing a PR or diff against a spec — use `code-review`.
- Executing a refactor or strangler-fig migration — use `refactor-architecture`.
- Performing local dead/malformed/clarity cleanup triage — use `code-simplifier`.
- Auditing the Kask↔Zed `DIVERGENCE.md` seam — use `kask-seam-audit`.
- Applying any source-code edit directly — this skill is strictly read-only.

## Instructions

1. **Sense (`hkask-td-probe`, D).** Run the deterministic telemetry probe via `terminal`:
   ```bash
   cargo run -q -p hkask-td-probe -- --repo . --scope <scope> --window-days 180 --top 20
   ```
   Save the JSON output under `~/Documents/zk-data/skills/tech-debt-audit/{YYYY-MM-DD}-{scope}/td-telemetry.json`. Never write audit reports to the repository root. If a prior ledger exists, read it and run `git --no-pager diff --stat <prior_head>..HEAD`.
2. **Orient (`td-orient.j2`, P).** Render `tech-debt-audit/td-orient` with `telemetry`, `scope`, and `prior_ledger` (`null` on first run). Inspect `Cargo.toml`, architecture docs, and top hotspot files with `read_file` to build `mental_model` and `priority_hotspots` before forming any judgment.
3. **Diagnose (`td-diagnose.j2`, P).** Render `tech-debt-audit/td-diagnose` with `mental_model`, `priority_hotspots`, `telemetry`, and `prior_accepted_fine`. Open every cited file with `read_file`; record verbatim `file:line` evidence, `debt_type`, `force`, `principal`, `interest`, `interest_probability` (verbatim from telemetry — never guess `high` when unmeasured), `falsifier`, `scoped_remedy` (no rewrites), and mandatory `considered_and_rejected`.
4. **Tier deterministically (`TD-1`, D — `lisp_eval`).** For every candidate, compute `tier` and `quick_win` via `lisp_eval` (`TD-1`). On `"invalid_td1_inputs"`, repair the candidate's fields (max 2 attempts per gate). Cited `prohibition` items always receive `P0_immediate`; non-`prohibition` items with `low` or `unmeasured` interest never reach `P0_immediate` or `P1_hotspot` (formally verified in `kask/lean/td_governance_invariants.lean`):
   - form: `(begin (define forces (list "prohibition" "guardrail" "guideline" "evidence")) (define probs (list "high" "medium" "low" "unmeasured")) (define efforts (list "S" "M" "L")) (define valid-bool (lambda (v) (or (eq v true) (eq v false)))) (if (not (and (valid-bool has_citation) (stringp force) (member force forces) (stringp interest_probability) (member interest_probability probs) (stringp effort) (member effort efforts))) "invalid_td1_inputs" (if (not has_citation) (list (list "tier" "reject_missing_citation") (list "quick_win" false)) (let ((tier (cond ((string= force "prohibition") "P0_immediate") ((and (string= interest_probability "high") (or (string= force "guardrail") (string= force "guideline"))) "P1_hotspot") ((and (string= effort "S") (or (string= force "guardrail") (string= interest_probability "high") (string= interest_probability "medium"))) "P2_quick_win") (t "P3_monitor_or_accept")))) (list (list "tier" tier) (list "quick_win" (and (string= effort "S") (member tier (list "P0_immediate" "P1_hotspot" "P2_quick_win")))))))))`
   - env: `{ "has_citation": <bool>, "force": <"prohibition"|"guardrail"|"guideline"|"evidence">, "interest_probability": <"high"|"medium"|"low"|"unmeasured">, "effort": <"S"|"M"|"L"> }`
   - receipts:
     ```lisp-receipts
     {"gate":"TD-1","case":"prohibition-low-churn-still-p0","env":{"has_citation":true,"force":"prohibition","interest_probability":"low","effort":"L"},"expected":{"tier":"P0_immediate","quick_win":false}}
     {"gate":"TD-1","case":"guideline-low-churn-capped-p3","env":{"has_citation":true,"force":"guideline","interest_probability":"low","effort":"S"},"expected":{"tier":"P3_monitor_or_accept","quick_win":false}}
     {"gate":"TD-1","case":"guardrail-high-churn-small-p1-quick-win","env":{"has_citation":true,"force":"guardrail","interest_probability":"high","effort":"S"},"expected":{"tier":"P1_hotspot","quick_win":true}}
     {"gate":"TD-1","case":"missing-citation-rejected","env":{"has_citation":false,"force":"prohibition","interest_probability":"high","effort":"S"},"expected":{"tier":"reject_missing_citation","quick_win":false}}
     {"gate":"TD-1","case":"unknown-force-refused","env":{"has_citation":true,"force":"critical","interest_probability":"high","effort":"S"},"expected":"invalid_td1_inputs"}
     ```
5. **Reconcile & Gate Ledger (`td-reconcile.j2` + `TD-2`, P → D).** Render `tech-debt-audit/td-reconcile` (using an empty prior ledger on first run), then validate `reconciled_rows` via `lisp_eval` (`TD-2`). On `"invalid_ledger"` or `"invalid_td2_inputs"`, repair the offending rows (max 2 attempts; then halt and report).
   - form: `(begin (define statuses (list "NEW" "OPEN" "RESOLVED" "ACCEPTED_FINE")) (define nonblank (lambda (v) (and (stringp v) (> (length v) 0)))) (define text-of (lambda (r k) (if (and (listp r) (stringp (assoc k r))) (assoc k r) ""))) (define bool-of (lambda (r k) (if (listp r) (eq (assoc k r) true) false))) (define all-nonblank (lambda (xs) (if (is_null xs) true (and (nonblank (car xs)) (all-nonblank (cdr xs)))))) (define row-ok (lambda (r) (and (listp r) (nonblank (text-of r "id")) (member (text-of r "status") statuses)))) (define rows-ok (lambda (rs) (if (is_null rs) true (and (row-ok (car rs)) (rows-ok (cdr rs)))))) (define collect-ids (lambda (rs) (if (is_null rs) (list) (cons (text-of (car rs) "id") (collect-ids (cdr rs)))))) (define find-dups (lambda (ids seen) (if (is_null ids) (list) (if (member (car ids) seen) (cons (car ids) (find-dups (cdr ids) seen)) (find-dups (cdr ids) (cons (car ids) seen)))))) (define find-dropped (lambda (priors cur-ids) (if (is_null priors) (list) (if (member (car priors) cur-ids) (find-dropped (cdr priors) cur-ids) (cons (car priors) (find-dropped (cdr priors) cur-ids)))))) (define bad-resolved (lambda (rs) (if (is_null rs) (list) (if (and (string= (text-of (car rs) "status") "RESOLVED") (not (bool-of (car rs) "verified"))) (cons (text-of (car rs) "id") (bad-resolved (cdr rs))) (bad-resolved (cdr rs)))))) (define bad-accepted (lambda (rs) (if (is_null rs) (list) (if (and (string= (text-of (car rs) "status") "ACCEPTED_FINE") (not (nonblank (text-of (car rs) "rationale")))) (cons (text-of (car rs) "id") (bad-accepted (cdr rs))) (bad-accepted (cdr rs)))))) (if (not (and (listp prior_open_ids) (all-nonblank prior_open_ids) (listp current_rows) (rows-ok current_rows))) "invalid_td2_inputs" (let ((ids (collect-ids current_rows))) (let ((dups (find-dups ids (list))) (dropped (find-dropped prior_open_ids ids)) (unver (bad-resolved current_rows)) (unjust (bad-accepted current_rows))) (list (list "verdict" (if (and (is_null dups) (is_null dropped) (is_null unver) (is_null unjust)) "valid" "invalid_ledger")) (list "dropped_ids" dropped) (list "unverified_resolved" unver) (list "unjustified_accepted" unjust) (list "duplicate_ids" dups))))))`
   - env: `{ "prior_open_ids": ["<id>"], "current_rows": [{"id": "<id>", "status": "<NEW|OPEN|RESOLVED|ACCEPTED_FINE>", "verified": <bool>, "rationale": "<string>"}] }`
   - receipts:
     ```lisp-receipts
     {"gate":"TD-2","case":"valid-transition","env":{"prior_open_ids":["F001","F002"],"current_rows":[{"id":"F001","status":"RESOLVED","verified":true,"rationale":""},{"id":"F002","status":"ACCEPTED_FINE","verified":false,"rationale":"load-bearing ordering"},{"id":"F003","status":"NEW","verified":false,"rationale":""}]},"expected":{"verdict":"valid","dropped_ids":[],"unverified_resolved":[],"unjustified_accepted":[],"duplicate_ids":[]}}
     {"gate":"TD-2","case":"dropped-id-fails","env":{"prior_open_ids":["F001","F002"],"current_rows":[{"id":"F001","status":"OPEN","verified":false,"rationale":""}]},"expected":{"verdict":"invalid_ledger","dropped_ids":["F002"],"unverified_resolved":[],"unjustified_accepted":[],"duplicate_ids":[]}}
     {"gate":"TD-2","case":"unverified-resolved-fails","env":{"prior_open_ids":["F001"],"current_rows":[{"id":"F001","status":"RESOLVED","verified":false,"rationale":""}]},"expected":{"verdict":"invalid_ledger","dropped_ids":[],"unverified_resolved":["F001"],"unjustified_accepted":[],"duplicate_ids":[]}}
     {"gate":"TD-2","case":"unjustified-accepted-fails","env":{"prior_open_ids":["F001"],"current_rows":[{"id":"F001","status":"ACCEPTED_FINE","verified":false,"rationale":""}]},"expected":{"verdict":"invalid_ledger","dropped_ids":[],"unverified_resolved":[],"unjustified_accepted":["F001"],"duplicate_ids":[]}}
     {"gate":"TD-2","case":"duplicate-id-fails","env":{"prior_open_ids":[],"current_rows":[{"id":"F001","status":"NEW","verified":false,"rationale":""},{"id":"F001","status":"NEW","verified":false,"rationale":""}]},"expected":{"verdict":"invalid_ledger","dropped_ids":[],"unverified_resolved":[],"unjustified_accepted":[],"duplicate_ids":["F001"]}}
     ```
6. **Persist & Route (Act).** Write the validated ledger (`ledger.json`) and concise markdown report (`report.md`) to `~/Documents/zk-data/skills/tech-debt-audit/{YYYY-MM-DD}-{scope}/`. Present top `P0`/`P1` items, `quick_win` items, the "Looks bad but is actually fine" register, and `open_questions` to the operator. Route any operator-selected repayment to its owning skill (`refactor-architecture`, `code-simplifier`, `tdd`, or `kanban-task-management`).

## Formal Policy Pin

`kask/lean/td_governance_invariants.lean` machine-checks the finite governance
model behind `TD-1` and `TD-2` via `lean_check`:
- `TdGovernance.prohibition_always_p0`
- `TdGovernance.low_or_unmeasured_non_prohibition_capped`
- `TdGovernance.valid_step_preserves_open_ids`

Lean proves properties of the governance policy only — never that an LLM's
diagnosis of a Rust file is true.

## Regression case

- `bash kask/scripts/check-skill-lisp-forms.sh` executes all 5 `TD-1` and 5
  `TD-2` receipts live through `hkask-lisp`.
- `cargo test -p agent --lib corpus_templates_` verifies `td-orient.j2`,
  `td-diagnose.j2`, and `td-reconcile.j2` render and strip headers cleanly.
- `lean_check` on `kask/lean/td_governance_invariants.lean` verifies all three
  policy theorems compile cleanly in the pinned Lean toolchain.
- `cargo test -p hkask-td-probe` verifies deterministic churn, AST, ratchet, and
  hotspot computation.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `td-orient.j2` | Build the architectural mental model and select priority hotspots from `hkask-td-probe` telemetry before any judgment. |
| `td-diagnose.j2` | Diagnose debt candidates with Li et al. types, Kruchten Principal/Interest, falsifiers, and mandatory `considered_and_rejected`. |
| `td-reconcile.j2` | Reconcile current candidates against a prior ledger across commits, preserving stable IDs for `TD-2` gating. |

Copyable `render_template` context shapes:

`tech-debt-audit/td-orient`:
```json
{
  "telemetry": {},
  "scope": "kask/crates/hkask-lisp",
  "prior_ledger": null
}
```

`tech-debt-audit/td-diagnose`:
```json
{
  "mental_model": "<from td-orient>",
  "priority_hotspots": [],
  "telemetry": {},
  "prior_accepted_fine": []
}
```

`tech-debt-audit/td-reconcile`:
```json
{
  "prior_ledger": {},
  "current_candidates": [],
  "considered_and_rejected": [],
  "head_commit": "<short sha>",
  "diff_stat": ""
}
```

## Constraints

- Strictly read-only on source code: never edit repository files or run `--fix`.
- Never write `TECH_DEBT_AUDIT.md` or run artifacts to the repository root; use
  `~/Documents/zk-data/skills/tech-debt-audit/{YYYY-MM-DD}-{scope}/`.
- Never recommend greenfield rewrites; every candidate carries a minimal scoped
  remedy and an owning route skill.
- Never copy secrets into the ledger or report; cite location and type only.
- Uncited candidates are rejected by `TD-1`; silent drops, unverified `RESOLVED`
  rows, and unjustified `ACCEPTED_FINE` rows fail closed in `TD-2`.
