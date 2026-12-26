---
name: lean-prover
description: "Machine-checked proof construction. Anchor proof obligations against the Prop/Type discipline, construct proofs via tactics and term mode, challenge through counterexample search, and converge toward proofs that compile and erase."
audience: user
---

# Lean Prover

Machine-checked proof construction through the lens of Curry-Howard, de Bruijn,
and Carneiro. Convergent inquiry loop: anchor proof obligations against the
Prop/Type discipline, construct proofs, challenge through counterexample search,
and reason about proof erasure.

## Reference models

Curry-Howard correspondence, de Bruijn criterion, Carneiro (Lean 4 kernel), *Theorem Proving in Lean 4* (Lean `v4.34.0`), and the maintained positive exemplar `kask/lean/dyck_decidable.lean`.

## The convergent insight

Three independently discovered principles converge on the same pattern:

| Domain | Exemplar | Principle |
|--------|----------|-----------|
| **Logic** | Curry-Howard correspondence | Propositions are types; proofs are programs |
| **Type theory** | de Bruijn's AUTOMATH | Dependent types as a foundation for mathematics |
| **Implementation** | Carneiro's "The Type Theory of Lean" | Prop/Type distinction; proof irrelevance; erasure |

The convergent pattern: **a proof is a program that inhabits a type, and the
type-checker is the oracle that verifies the proof.** A checked proof establishes its *exact stated proposition relative to its
assumptions and axioms*. A successful `lean` exit alone is insufficient:
`sorry` is accepted with a warning, and `native_decide` adds an axiom.

## D/P labelling

Proof construction (tactic choice, term-mode terms, the search itself) is P —
the prover's judgment, critiqued by the type-checker: a proof compiles or it
doesn't. `lean_check` is D — the pinned toolchain is the oracle, and a
successful exit is NOT proof acceptance: `sorry` passes with a warning and
`native_decide` adds an axiom, so the axiom audit (the tool's theorem flag)
is part of the check, not an optional extra. Counterexample search is P with
a D verdict — a found counterexample eliminates the conjecture hard. A
checked proof establishes its exact stated proposition relative to its
assumptions and axioms; it is never a claim about instances.

## Initial and target condition

- **Initial condition:** the exact Lean declaration, imports, hypotheses, pinned toolchain and trust policy, plus any existing proof attempt and actual diagnostics.
- **Target condition:** every selected positive declaration passes `LP-1` and `LP-2`, the named theorem's axioms satisfy policy, expected negative controls fail for the intended reason, bookkeeping is complete and no outcome is unverified. A failed construction returns through refute to construct with the diagnostic classified. Bound: one initial attempt plus at most two revisions; after three construct/refute cycles, report the remaining goal, diagnostics and trust dependencies as blocked.

## When to Use

- Constructing machine-checked proofs in Lean 4
- Verifying that a proposition is provable (or finding a counterexample)
- Reasoning about proof erasure and computational content
- Checking termination of recursive functions
- Determining whether a proposition is decidable
- Auditing the Prop/Type boundary in a Lean development

## Worked exemplar

`kask/lean/dyck_decidable.lean` is the maintained positive exemplar for a
Bool-valued decidable predicate over a formal language (balanced parentheses).
It demonstrates prefix-sensitive rejection, not just total-count checking, and
uses core Lean 4 without Mathlib. It is a teaching/reference file, not a
negative control; check it with the project's pinned toolchain via
`lean_check` or `kask/scripts/check-lean-spec-pins.sh`. It carries a
per-theorem `#print axioms` audit block, as every positive pin must.

## Relationship to falsifiability

`lean-prover` is a sibling to `falsifiability`, not a child. Where
`falsifiability` designs discriminating tests (which can fail), `lean-prover`
constructs machine-checked proofs (which compile or don't). Both are
eliminative inference engines — they rule out what is false — but they operate
at different levels of rigor:

- `falsifiability`: "design a test that could refute the claim"
- `lean-prover`: "construct a proof that the claim holds, or find a counterexample"

Use `falsifiability` when you need empirical falsification. Use `lean-prover`
when you need mathematical verification.

## PDCA Loop

```
Plan:  Phase 1 — Anchor    → Classify the proposition (Prop/Type, decidability, structure)
Do:    Phase 2 — Construct → Build the proof via tactics and term mode
Check: Phase 3 — Refute    → Compile the exact declaration, audit axioms, run negative controls
Act:   Phase 4 — Erase     → Check Prop/Type claims; revise and rerun or report blocked
```

## When NOT to Use

- Informal mathematical argument — testable-but-unproven claims belong to `falsifiability` / `hypothesis-framer`; proof is a stronger standard than falsification.
- Rust type-system design — use `idiomatic-rust`.
- Property-based testing — `tdd`'s property tests sample behavior; they do not prove it.

## Instructions

### lean-prover-anchor

1. Read the *exact* declaration, imports, hypotheses, and toolchain pin (`lean --version`, and `lean-toolchain`/`lakefile` if present). Render `lean-prover/lean-prover-anchor` with the obligation, context, and actual diagnostics; do not label absent diagnostics as clean.
2. Classify the target (`Prop` or data in `Type`), its connectives, whether an executable `Decidable` instance exists, and whether recursion requires an induction hypothesis or termination argument. `∃ x, P x` is `Exists : Prop`, not `Sigma : Type`.
3. Choose a term, tactic, or hybrid proof; specify any permitted assumptions and whether extra trust from `native_decide` is acceptable. Prefer `decide` for small closed decidable goals; `native_decide` is not an axiom-free substitute. For library lemmas, search the imports actually available; Mathlib is optional.

### lean-prover-construct

1. Render `lean-prover/lean-prover-construct` with the anchor and obligation. Write the proof in its real context, retaining the original statement. For implications use `fun`/`intro`; for an existential supply a witness and its proof; for recursive data use `induction` with a named induction hypothesis. Do not introduce new axioms to replace the goal.
2. A proof that `lean_check` must check lives in the project (the tool reads project-relative paths only); a scratch proof that is not a project deliverable goes under `{artifacts_dir}/skills/lean-prover/{date}-{run}/` with its command log and `#print axioms` output, never under `/tmp`. When `lean_check` is exposed in agent chat, call it with the project-relative path of the **saved, local** `.lean` file and, for a named proof, its fully qualified `theorem` name. The tool uses ordinary tool permissions before executing the project's pinned Lake toolchain; respect a denial or a configured confirmation. Read `lean_version`, `exit_code`, `diagnostics`, `goal_text`, `completion_status`, and `axioms`. It is a one-shot checker, not a live tactic stream or an editor-buffer check. If the tool is not exposed in this session, use the existing `terminal` tool to run the project's pinned `lake env lean --json <file>` / `lake build` (or version-identified standalone `lean` when there is no Lake project), and `#print axioms` for the named theorem; preserve the exact commands, version, exit codes, and output. Do not describe an unexposed tool as absent from the registered system. A code action (especially `add sorry`) is only a suggestion.
3. Treat `lean_check` statuses precisely: `axiom_free` applies only to the named theorem whose `#print axioms` was confirmed; `checked_not_axiom_audited` is a successful file check **without** an axiom verdict; `axioms_present`, `warnings`, `audit_unconfirmed`, and `failed` do not establish a completed axiom-free proof. On the terminal path require exit 0, no proof-hole warnings, and an axiom list consistent with the declared policy. `native_decide` may check with an added computation axiom; report it, never call it kernel-only. A missing toolchain or unchecked proof is `unverified`, not `compiled`.

### lean-prover-refute

1. Render `lean-prover/lean-prover-refute` with the actual compiler output. For a decidable universal claim, try a specific counterexample as a *separate* `example : ¬ P witness := by decide`; a failed attempt to prove `P witness` is evidence about that instance, not a universal proof of negation. Distinguish false proposition, invalid tactic, missing instance, and missing import.
2. Run a negative control expected to fail (`example : 1 = 2 := by decide`) and inspect the error, not just its exit status. In a Prop/Type question also test `Exists` elimination into data. See `kask/scripts/test-lean-prover-skill.sh` for runnable controls; give it a Lean binary path. In the pin corpus, every negative control has a `<name>.diag` sidecar: the first line is `CLASS=<literal>` for its expected diagnostic class, and each `DECL=<literal>` pins one declaration's diagnostic. `check-lean-spec-pins.sh` rejects a negative that exits clean, lacks a sidecar, has a class/declaration count mismatch, or fails for a different reason.
3. Call `lisp_eval` to enforce the strict compiler & axiom-policy gate (`LP-1`), the Prop-to-Type boundary (`LP-2`), and workflow bookkeeping:
   - `LP-1` (reads `lean_check`'s own fields — `exit_code`, `diagnostics`, `axioms`, `completion_status` — not a retyped axiom list; on the terminal path bind `diagnostics` to the `--json` lines and `axioms` to the `#print axioms` output line): `(begin (define has (lambda (n h) (and (stringp h) (>= (length h) (length n)) (string-contains n h)))) (define text-of (lambda (d) (if (listp d) (assoc "data" d) d))) (define count-sorry (lambda (ds) (if (is_null ds) 0 (+ (if (has "sorry" (text-of (car ds))) 1 0) (count-sorry (cdr ds)))))) (define audit (if (stringp axioms) axioms "")) (define forbidden (append (if (has "sorryAx" audit) (list "sorryAx") (list)) (append (if (has "Lean.ofReduceBool" audit) (list "Lean.ofReduceBool") (list)) (if (has "native_decide" audit) (list "native_decide") (list))))) (define sorries (count-sorry (if (listp diagnostics) diagnostics (list)))) (define exit-ok (and (numberp exit_code) (= exit_code 0))) (define audit-free (has "does not depend on any axioms" audit)) (define status-ok (and (stringp completion_status) (string= completion_status "axiom_free"))) (list (list "pass" (and exit-ok (= sorries 0) audit-free status-ok)) (list "exit_ok" exit-ok) (list "sorry_diagnostics" sorries) (list "audit_free" audit-free) (list "forbidden_axioms" forbidden) (list "status_ok" status-ok)))`
   - `LP-1` env: `{ "exit_code": <lean_check exit_code>, "diagnostics": <lean_check diagnostics array>, "axioms": <lean_check axioms string, or null when no theorem was audited>, "completion_status": <lean_check completion_status> }` — returns `{pass, exit_ok, sorry_diagnostics, audit_free, forbidden_axioms, status_ok}`; `pass` requires exit 0, no diagnostic mentioning `sorry`, an audit line reading "does not depend on any axioms", and status `axiom_free`; `forbidden_axioms` names `sorryAx`, `Lean.ofReduceBool`, and the pinned
   toolchain's internal `native_decide` axiom (`compiled._native.native_decide.ax_1_1`
   on Lean 4.34.0) when the audit lists them (a reported field — any
   "depends on axioms:" line already fails `audit_free`). A null or missing audit is `audit_free=false` (unverified is not axiom-free); a null exit code is `exit_ok=false`.
   - `LP-1` receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
{"gate":"LP-1","case":"pass","env":{"exit_code":0,"diagnostics":[],"axioms":"'t' does not depend on any axioms","completion_status":"axiom_free"},"expected":{"pass":true,"exit_ok":true,"sorry_diagnostics":0,"audit_free":true,"forbidden_axioms":[],"status_ok":true}}
{"gate":"LP-1","case":"pass-2","env":{"exit_code":0,"diagnostics":[{"data":"declaration uses 'sorry'"}],"axioms":"'t' depends on axioms: [sorryAx]","completion_status":"axioms_present"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":1,"audit_free":false,"forbidden_axioms":["sorryAx"],"status_ok":false}}
{"gate":"LP-1","case":"sorry_diagnostics","env":{"exit_code":0,"diagnostics":[{"data":"declaration uses 'sorry'"}],"axioms":"'t' depends on axioms: [sorryAx]","completion_status":"axioms_present"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":1,"audit_free":false,"forbidden_axioms":["sorryAx"],"status_ok":false}}
{"gate":"LP-1","case":"forbidden_axioms","env":{"exit_code":0,"diagnostics":[{"data":"declaration uses 'sorry'"}],"axioms":"'t' depends on axioms: [sorryAx]","completion_status":"axioms_present"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":1,"audit_free":false,"forbidden_axioms":["sorryAx"],"status_ok":false}}
{"gate":"LP-1","case":"pass-3","env":{"exit_code":0,"diagnostics":[],"axioms":"'t' depends on axioms: [propext, Lean.ofReduceBool]","completion_status":"axioms_present"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":0,"audit_free":false,"forbidden_axioms":["Lean.ofReduceBool"],"status_ok":false}}
{"gate":"LP-1","case":"forbidden_axioms-2","env":{"exit_code":0,"diagnostics":[],"axioms":"'t' depends on axioms: [propext, Lean.ofReduceBool]","completion_status":"axioms_present"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":0,"audit_free":false,"forbidden_axioms":["Lean.ofReduceBool"],"status_ok":false}}
{"gate":"LP-1","case":"native-decide-internal-axiom","env":{"exit_code":0,"diagnostics":[],"axioms":"'compiled' depends on axioms: [compiled._native.native_decide.ax_1_1]","completion_status":"axioms_present"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":0,"audit_free":false,"forbidden_axioms":["native_decide"],"status_ok":false}}
{"gate":"LP-1","case":"pass-4","env":{"exit_code":1,"diagnostics":[{"data":"unsolved goals"}],"axioms":null,"completion_status":"failed"},"expected":{"pass":false,"exit_ok":false,"sorry_diagnostics":0,"audit_free":false,"forbidden_axioms":[],"status_ok":false}}
{"gate":"LP-1","case":"exit_ok","env":{"exit_code":1,"diagnostics":[{"data":"unsolved goals"}],"axioms":null,"completion_status":"failed"},"expected":{"pass":false,"exit_ok":false,"sorry_diagnostics":0,"audit_free":false,"forbidden_axioms":[],"status_ok":false}}
{"gate":"LP-1","case":"pass-5","env":{"exit_code":0,"diagnostics":[],"axioms":null,"completion_status":"checked_not_axiom_audited"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":0,"audit_free":false,"forbidden_axioms":[],"status_ok":false}}
{"gate":"LP-1","case":"audit_free","env":{"exit_code":0,"diagnostics":[],"axioms":null,"completion_status":"checked_not_axiom_audited"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":0,"audit_free":false,"forbidden_axioms":[],"status_ok":false}}
{"gate":"LP-1","case":"pass-6","env":{"exit_code":null,"diagnostics":null,"axioms":null,"completion_status":null},"expected":{"pass":false,"exit_ok":false,"sorry_diagnostics":0,"audit_free":false,"forbidden_axioms":[],"status_ok":false}}
{"gate":"LP-1","case":"pass-7","env":{"exit_code":0,"diagnostics":["warning: declaration uses sorry"],"axioms":"'t' does not depend on any axioms","completion_status":"axiom_free"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":1,"audit_free":true,"forbidden_axioms":[],"status_ok":true}}
{"gate":"LP-1","case":"status_ok","env":{"exit_code":0,"diagnostics":[],"axioms":"'t' does not depend on any axioms","completion_status":"axiom_free"},"expected":{"pass":true,"exit_ok":true,"sorry_diagnostics":0,"audit_free":true,"forbidden_axioms":[],"status_ok":true}}
{"gate":"LP-1","case":"pass-8","env":{"exit_code":1,"diagnostics":[],"axioms":"'t' does not depend on any axioms","completion_status":"axiom_free"},"expected":{"pass":false,"exit_ok":false,"sorry_diagnostics":0,"audit_free":true,"forbidden_axioms":[],"status_ok":true}}
{"gate":"LP-1","case":"pass-9","env":{"exit_code":null,"diagnostics":[],"axioms":"'t' does not depend on any axioms","completion_status":"axiom_free"},"expected":{"pass":false,"exit_ok":false,"sorry_diagnostics":0,"audit_free":true,"forbidden_axioms":[],"status_ok":true}}
{"gate":"LP-1","case":"pass-10","env":{"exit_code":0,"diagnostics":[],"axioms":"'t' depends on axioms: [propext]","completion_status":"axiom_free"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":0,"audit_free":false,"forbidden_axioms":[],"status_ok":true}}
{"gate":"LP-1","case":"pass-11","env":{"exit_code":0,"diagnostics":[],"axioms":"'t' does not depend on any axioms","completion_status":"warnings"},"expected":{"pass":false,"exit_ok":true,"sorry_diagnostics":0,"audit_free":true,"forbidden_axioms":[],"status_ok":false}}
     ```
   - `LP-2`:
     - form: `(and (stringp universe) (member universe (list "Prop" "Type")) (or (eq eliminates_into_type true) (eq eliminates_into_type false)) (or (eq allows_large_elim true) (eq allows_large_elim false)) (if (and (string= universe "Prop") (eq eliminates_into_type true)) (eq allows_large_elim true) true))`
     - env: `{ "universe": <"Prop"|"Type">, "eliminates_into_type": <bool>, "allows_large_elim": <bool> }`
     - receipts:
       ```lisp-receipts
       {"gate":"LP-2","case":"prop-into-type-without-large-elim-fails","env":{"universe":"Prop","eliminates_into_type":true,"allows_large_elim":false},"expected":false}
       {"gate":"LP-2","case":"prop-into-type-with-large-elim-passes","env":{"universe":"Prop","eliminates_into_type":true,"allows_large_elim":true},"expected":true}
       {"gate":"LP-2","case":"type-eliminates-freely","env":{"universe":"Type","eliminates_into_type":true,"allows_large_elim":false},"expected":true}
       {"gate":"LP-2","case":"string-boolean-refused","env":{"universe":"Prop","eliminates_into_type":"true","allows_large_elim":false},"expected":false}
       {"gate":"LP-2","case":"null-universe-refused","env":{"universe":null,"eliminates_into_type":"true","allows_large_elim":false},"expected":false}
       ```
   - Bookkeeping:
     - form: `(and (listp obligations) (listp checks) (> (length obligations) 0) (= (length obligations) (length checks)) (not (member "unverified" checks)) (not (member "failed" checks)))`
     - env: `{ "obligations": <non-empty list of obligation names>, "checks": <matching list of check statuses> }`
     - receipts:
       ```lisp-receipts
       {"gate":"LP-bookkeeping","case":"two-verified-passes","env":{"obligations":["thm1","thm2"],"checks":["axiom_free","axiom_free"]},"expected":true}
       {"gate":"LP-bookkeeping","case":"unverified-fails","env":{"obligations":["thm1","thm2"],"checks":["axiom_free","unverified"]},"expected":false}
       {"gate":"LP-bookkeeping","case":"count-mismatch-fails","env":{"obligations":["thm1","thm2"],"checks":["axiom_free"]},"expected":false}
       {"gate":"LP-bookkeeping","case":"empty-obligations-refused","env":{"obligations":[],"checks":[]},"expected":false}
       ```
   `Exists` cannot expose its witness as `Nat` by pattern matching (`Exists.casesOn` into `Type` is rejected); `Sigma`/`Subtype` retain data. Proof irrelevance is **not** permission to replace a proof by `sorry` or `trivial`. Always retain the corresponding Lean logs and `#print axioms` output. Converge only when all chosen positive declarations pass `LP-1` and `LP-2`, expected negatives fail for the intended reason, and no outcome remains unverified.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `lean-prover-anchor.j2` | Anchor a proof obligation against the Curry-Howard correspondence and the Prop/Type discipline. |
| `lean-prover-construct.j2` | Construct a Lean proof for the anchored obligation via term or tactic mode and verify termination. |
| `lean-prover-refute.j2` | Adversarial review of a proof attempt and Prop/Type erasure boundary (`erasure_classification`, `prop_type_boundary`). |

To render a template, call the `render_template` tool with the template ref (e.g., `lean-prover/lean-prover-anchor`) and `context` as a JSON text string encoding an object with the required variables. Pass complete JSON text such as `"{\"task\":\"simplify\",\"items\":[1,2]}"`, not a wire-format object.

Copyable `render_template` context blocks (field names and types verified against each template's `[inference]` contract):

`lean-prover/lean-prover-anchor`:
```json
"{\"proof_obligation\": \"<theorem statement>\", \"existing_proof\": \"\", \"context\": {}, \"lean_diagnostics\": {}, \"iteration_focus\": \"\"}"
```

`lean-prover/lean-prover-construct`:
```json
"{\"proof_obligation\": \"<theorem statement>\", \"anchor\": {}, \"existing_proof\": \"\", \"lean_code_actions\": [], \"iteration_focus\": \"\"}"
```

`lean-prover/lean-prover-refute`:
```json
"{\"proof_obligation\": \"<theorem statement>\", \"proof_attempt\": {}, \"anchor\": {}, \"lean_diagnostics\": {}}"
```

## Regression case

All receipts executed live through `lisp_eval` (2026-10-01, batch-12 audit):

- Workflow bookkeeping, green: two obligations, two verified checks → `true`.
- Bookkeeping, unverified: same counts with one `"unverified"` check →
  `false` — the form checks counts and statuses supplied by the agent, never
  Lean syntax, semantics, axioms, or proof validity (only Lean checks Lean
  propositions; the Lean logs are retained alongside).
- Bookkeeping, count mismatch: two obligations, one check → `false`.
- Bookkeeping floor, axiom status passes: checks
  `["axioms_present","axioms_present"]` → `true` — the form is a floor, not
  a proof gate; the axiom-policy gate (step 3 statuses, `#print axioms`)
  catches what it cannot.

`LP-1` receipts (env → `.pass`, executed 2026-11-13 through the `hkask_lisp` evaluator; the env shapes are `lean_check`'s own output fields, `crates/agent/src/tools/lean_check_tool.rs:51-58`):

| exit_code | diagnostics | axioms | completion_status | pass | why |
|---|---|---|---|---|---|
| 0 | `[]` | `'t' does not depend on any axioms` | `axiom_free` | true | the only passing shape |
| 0 | `[{"data":"declaration uses 'sorry'"}]` | `'t' depends on axioms: [sorryAx]` | `axioms_present` | false | `sorry_diagnostics` 1, `forbidden_axioms` `["sorryAx"]` |
| 0 | `[]` | `'t' depends on axioms: [propext, Lean.ofReduceBool]` | `axioms_present` | false | `native_decide` adds a computation axiom — reported, never kernel-only; the pinned 4.34.0 toolchain may name it `compiled._native.native_decide.ax_1_1` |
| 1 | `[{"data":"unsolved goals"}]` | null | `failed` | false | `exit_ok` false |
| 0 | `[]` | null | `checked_not_axiom_audited` | false | no audit line — unverified is not axiom-free (the old form's `(member "sorryAx" null)` passed this case) |
| null | null | null | null | false | a missing tool result is not a pass |
| 0 | `["warning: declaration uses sorry"]` (terminal path, plain lines) | `'t' does not depend on any axioms` | `axiom_free` | false | a sorry warning fails even with a clean audit line |
| 1 | `[]` | `'t' does not depend on any axioms` | `axiom_free` | false | exit code alone fails |
| 0 | `[]` | `'t' depends on axioms: [propext]` | `axiom_free` | false | any axiom line fails `audit_free`, forbidden or not |
| 0 | `[]` | `'t' does not depend on any axioms` | `warnings` | false | status must be `axiom_free` |

Before this repair the form bound `axioms_used` as a list; `lean_check` emits `axioms` as a string, so the real output was a type error and a null audit passed the `sorryAx` clause vacuously. The receipts are re-evaluated by `{artifacts_dir}/skills/lean-prover/2026-11-13-lp1-repair/receipts.sh` — now the `lisp-receipts` block beside the form, evaluated by `check-skill-lisp-forms.sh`.

The skill's form is executed at use time, never anchored in code.

## Constraints

- Source basis: *Theorem Proving in Lean 4* (edition targeting Lean 4.33.0), §§3.1–3.3 (proof terms), §3.6 (`sorry`), §4 (quantifiers), §8 (induction), §12 (axioms); Lean repository tag [`v4.34.0/src/Init/Core.lean`](https://github.com/leanprover/lean4/blob/v4.34.0/src/Init/Core.lean) (`Exists`, `Sigma`, `Lean.ofReduceBool`) and [`v4.34.0/src/Init/Tactics.lean`](https://github.com/leanprover/lean4/blob/v4.34.0/src/Init/Tactics.lean) (`decide`, `native_decide`, `sorry`, `induction`). Changes to tactic implementation or trust policy are version-dependent: recheck against the installed toolchain. The pinned 4.34.0 toolchain's `native_decide` prints a generated axiom named `compiled._native.native_decide.ax_1_1` rather than `Lean.ofReduceBool`; both are the non-kernel computation dependency and both are disclosed.
- Only Lean checks Lean propositions; `lean_check` reports Lean's result and trust dependencies, not an independent proof. `lisp_eval` is a sandboxed JSON/Lisp invariant checker, not a Lean kernel or proof checker.
- No `sorry`/`admit`, replacement axiom, or unexamined transitive axiom dependency in a completed proof. Record the exact Lean command and result.
- Recursive definitions require termination unless explicitly marked partial; partial computations are not silently treated as total proofs.
- Lean 4.34 core-toolchain traps, version-pinned to leanprover/lean4:v4.34.0 (observed live in the dme_gates pin construction, 2026-11-08, classified from lean_check diagnostics; recheck against the installed toolchain on change):
  - Big-literal arithmetic in the decide/omega evaluation paths exceeds maxRecDepth: `by decide` on `131072 * 1000 ≤ 800000000` and `by omega` on `e2 * 1000 ≤ t` both recurse past the elaborator cap; `decide` on the folded pure literals (`131072000 ≤ 800000000`) checks fine. Use term-mode Nat lemmas (`Nat.le_trans (Nat.mul_le_mul_right 1000 h2) h1`) or `show` with the product folded.
  - Dot-projection on a ∀-typed iff theorem fails with "Unknown constant <ns>.<thm>.mpr": `iff_thm.mpr h` where `iff_thm : ∀ x, P x ↔ Q x`. Parenthesize the applied form: `(iff_thm x).mpr h`.
  - A projection-with-args inside an outer application parses as the partial: `f (X).mpr h` elaborates as `f ((X).mpr) h`; write `f ((X).mpr h)`.
  - `induction x` auto-reverts every hypothesis depending on `x` into the motive (the IH then carries them all as premises at the successor); when only one hypothesis belongs in the motive, prove a `key : ∀ … → …` helper by induction first, then apply it outside.
  - Smaller pins: `by_contra` is not a core tactic (use `by_cases`); `cases h : e` generalizes `e` in the goal, so a nil-case goal becomes `[] = []` (`rfl` closes it; `exact h` mismatches).
