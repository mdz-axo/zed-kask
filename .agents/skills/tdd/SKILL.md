---
name: tdd
description: "Test-driven development: red → green, one vertical slice at a time, tests only at agreed seams. Use to build a feature or fix a bug test-first, or when the user mentions red-green or integration tests."
audience: user
---

# TDD

TDD is the red → green loop. This skill is the reference that makes the loop
produce tests worth keeping: what a good test is, where tests go, the
anti-patterns, and the rules of the loop. Every section applies on every cycle.

Adapted from Matt Pocock's `tdd` skill
(<https://github.com/mattpocock/skills/tree/main/skills/engineering/tdd>) and
fitted to zed-kask: the expectation contract comes from
`kask/docs/reference/testing-protocol.md`, the cycle gate is a `lisp_eval`
check, and the loop is anchored as a `pko:Procedure` whose cycles are
`pplan:Step`s, each closed by a `pko:StepVerification` (resolve other domain
terms with `onto_anchor`).

## Reference model and labels

Beck, *Test-Driven Development: By Example* (2002) — red, green, one small step at a time; adapted via Pocock (above).

- **Initial condition:** the confirmed seams and the slice's expectation contract.
- **Target condition:** every cycle of the slice closes (`closed` from the cycle gate) and `./script/clippy` plus the crate's tests pass.
- **D/P labelling:** test runs, the red/green observations and the cycle gate are D (`cargo` output, `lisp_eval`). Seam choice, the expectation contract and the minimal implementation are P, critiqued by the user's seam confirmation, the falsifier, and the observed red before green.

## When to Use

- Building a feature or fixing a bug test-first.
- The user asks for red-green, a regression pin, or integration tests.
- Executing a slice from a `task-breakdown` plan.

## When NOT to Use

- Exploratory spikes where the behavior cannot yet be named — spike first.
- Standalone refactoring with no behavior change — use `code-review`;
  refactor-after-green within a slice is part of this loop.
- Hunting for unknown bugs — use `bug-hunt`.

## Routing note (no process change)

- Behavior-preserving work on an untested change point routes to
  `refactor-architecture`'s safety-net step (`ra-safety-net`) first:
  characterize current behavior before changing structure.
- A confirmed bug in untested code routes through that same safety net
  before the red-green fix: pin current behavior, then write the failing
  test for the bug.
- This is routing only — the red → green loop, its seams, and the
  When NOT to Use boundaries above are unchanged.

## What a good test is

Tests verify behavior through public interfaces, not implementation details.
Code can change entirely; tests shouldn't. A good test reads like a
specification — `record_resolution_feeds_calibration_read` says what
capability exists and survives refactors because it ignores internal
structure. In Rust: one `#[test]` / `#[gpui::test]` / `#[tokio::test]` per
behavior, named as the sentence it proves, with one logical assertion.

Before the first test, state the **expectation contract** for the slice
(testing-protocol §Expectation contract): who expects what outcome under which
conditions, the variables that change it, what may vary incidentally, and the
**falsifier** — the observation that would contradict it, measured
independently of the implementation. Only the user changes an expectation.

## Seams: where tests go

A **seam** is the public boundary where you observe behavior without reaching
inside: a crate's `pub` API, an MCP tool called through `Parameters`, a GPUI
entity driven through `TestAppContext`, a CLI or script exit code.

**Test only at agreed seams.** Before writing any test, render `tdd/tdd-seams` to propose the seams under test, validate the proposal deterministically via `lisp_eval` (`TDD-1`), and confirm them with the user. No test is written at an unconfirmed seam. Ask: "What's the public interface, and which seams should we test?" When the interface's shape is itself in question, consult `deep-module`.

**Delegated seam authority.** When the operator has explicitly delegated technical seam selection to the Curator, record the ruling's locator, scope, and date in the run artifact and treat that record as seam confirmation. The Curator may select and refine technical seams within that scope; the operator retains functional requirements, expectation changes, and acceptance. Do not infer delegation from silence or from a general "proceed". If the next seam or expectation is outside the recorded scope, stop and ask in functional terms. Independent oracles, red-green evidence, and TDD-1 remain mandatory.

- `TDD-1` form: `(begin (define rows (lambda (v) (if (listp v) v (list)))) (define text (lambda (v) (if (stringp v) v ""))) (define layers (list "example" "property" "proof" "loop-closure")) (define boundaries (list "Fs" "HttpClient" "Clock" "Rng")) (define field (lambda (s k) (if (listp s) (assoc k s) nil))) (define bad-fakes (lambda (fs) (if (is_null fs) (list) (if (and (stringp (car fs)) (or (member (car fs) boundaries) (ends-with "Port" (car fs)))) (bad-fakes (cdr fs)) (cons (car fs) (bad-fakes (cdr fs))))))) (define fakes-ok (lambda (v) (and (not (eq v nil)) (listp v) (is_null (bad-fakes v))))) (define walk (lambda (ss i acc-layers acc-oracles acc-mocks) (if (is_null ss) (list acc-layers acc-oracles acc-mocks) (let ((s (car ss))) (walk (cdr ss) (+ i 1) (if (member (text (field s "layer")) layers) acc-layers (cons i acc-layers)) (if (and (stringp (field s "oracle")) (not (string= (field s "oracle") "implementation")) (not (string= (field s "oracle") ""))) acc-oracles (cons i acc-oracles)) (if (fakes-ok (field s "boundary_fakes")) acc-mocks (cons i acc-mocks))))))) (define r (walk (rows seams) 0 (list) (list) (list))) (define n (length (rows seams))) (list (list "pass" (and (> n 0) (is_null (car r)) (is_null (car (cdr r))) (is_null (car (cdr (cdr r)))))) (list "seams_count" n) (list "invalid_layer_seams" (reverse (car r))) (list "implementation_oracle_seams" (reverse (car (cdr r)))) (list "internal_mock_seams" (reverse (car (cdr (cdr r)))))))`
- env: `{ "seams": <the tdd-seams render's seams array, as returned> }` — the form reads each seam's `layer`, `oracle` and `boundary_fakes` itself and returns `{pass, seams_count, invalid_layer_seams, implementation_oracle_seams, internal_mock_seams}` (indices into the array). `pass` needs at least one seam, every `layer` in `example|property|proof|loop-closure`, every `oracle` a string other than `implementation` (a null or missing oracle fails — the tautology guard of the cycle gate, applied at proposal time), and `boundary_fakes` present as a list (a missing or non-list value fails) whose every entry is a system-boundary port — a name ending in `Port` (`InferencePort`, `MemoryPort`, …) or one of `Fs`, `HttpClient`, `Clock`, `Rng`. Anything else named as a fake is an internal collaborator (the Mocking section) and fails the seam.
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
{"gate":"TDD-1","case":"pass","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort"]}]},"expected":{"pass":true,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"pass-2","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"unit","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort"]}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[0],"implementation_oracle_seams":[],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"invalid_layer_seams","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"unit","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort"]}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[0],"implementation_oracle_seams":[],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"pass-3","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"loop-closure","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort"]},{"behavior":"b","seam":"crate::f","layer":"proof","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort"]},{"behavior":"b","seam":"crate::f","layer":"property","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort"]}]},"expected":{"pass":true,"seams_count":3,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"pass-4","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort"]},{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"implementation","boundary_fakes":["InferencePort"]}]},"expected":{"pass":false,"seams_count":2,"invalid_layer_seams":[],"implementation_oracle_seams":[1],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"implementation_oracle_seams","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort"]},{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"implementation","boundary_fakes":["InferencePort"]}]},"expected":{"pass":false,"seams_count":2,"invalid_layer_seams":[],"implementation_oracle_seams":[1],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"pass-5","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":null,"boundary_fakes":["InferencePort"]}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[0],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"pass-6","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","boundary_fakes":["InferencePort"]}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[0],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"empty-oracle","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"","boundary_fakes":["InferencePort"]}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[0],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"pass-7","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort","SessionStore"]}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[0]}}
{"gate":"TDD-1","case":"internal_mock_seams","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["InferencePort","SessionStore"]}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[0]}}
{"gate":"TDD-1","case":"pass-8","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":["MemoryPort","Fs","Clock","HttpClient","Rng"]}]},"expected":{"pass":true,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"pass-9","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":[]}]},"expected":{"pass":true,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"pass-10","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":[7]}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[0]}}
{"gate":"TDD-1","case":"pass-11","env":{"seams":[]},"expected":{"pass":false,"seams_count":0,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"pass-12","env":{"seams":null},"expected":{"pass":false,"seams_count":0,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[]}}
{"gate":"TDD-1","case":"string-boundary-fakes","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal","boundary_fakes":"SessionStore"}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[0]}}
{"gate":"TDD-1","case":"missing-boundary-fakes","env":{"seams":[{"behavior":"b","seam":"crate::f","layer":"example","expectation":"e","falsifier":"f","oracle":"literal"}]},"expected":{"pass":false,"seams_count":1,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[0]}}
{"gate":"TDD-1","case":"seams_count","env":{"seams":[]},"expected":{"pass":false,"seams_count":0,"invalid_layer_seams":[],"implementation_oracle_seams":[],"internal_mock_seams":[]}}
  ```

Pick the layer the obligation needs (testing-protocol §The four layers):

| Layer | Use when | Cannot prove |
|---|---|---|
| Example test | a known input → output, a regression pin | unseen inputs |
| Property (proptest crate) | an invariant over an input domain | exhaustiveness |
| Proof (Kani / `lean-prover`) | panic-freedom of a pure, allocation-free core | anything outside its assumptions |
| Loop-closure | write → observe → recall, or a degradation being surfaced | domain invariants |

## Mocking

Mock only at system boundaries: provider HTTP, the clock, randomness, and
sometimes the filesystem. Never mock your own modules or internal
collaborators. Construct the capability under test — an MCP tool test builds
the server with its real store and inference port, not a stripped constructor
(`.rules`). Prefer in-memory or temp-dir stores over fakes; use file-backed
stores or real child processes when the obligation is reopen or transport
failure. Inject boundaries through traits the code already takes
(`InferencePort`, `MemoryPort`, `Fs`), one method per external operation.

## Anti-patterns

- **Implementation-coupled** — mocks internal collaborators, tests private
  functions, or verifies through a side channel (querying SQLite instead of
  reading through the API). The tell: it breaks on a refactor that kept
  behavior.
- **Tautological** — the expected value is recomputed the way the code
  computes it, or a constant is asserted equal to itself. Expected values come
  from an independent source: a known literal, a worked example, the spec.
- **Degradation-as-success** — asserting an empty result equals success on a
  degraded path. Assert the surfaced note, status, or error kind instead.
- **Horizontal slicing** — all tests first, then all code. Tests written in
  bulk verify imagined behavior. Work in vertical slices: one test → one
  implementation → repeat, each a tracer bullet informed by the last.

## Instructions

1. **Red before green.** Run the new test and see it fail for the expected
   reason before writing code. Then write only enough code to pass it. If a Red
   or Green test fails for an unexpected reason (setup/fixture bug vs.
   implementation defect), prefer a one-shot Zed DAP probe (`debug_breakpoints`
   + `debug_session(launch)` + `debug_inspect(summary → values)`, then
   `terminate` + `clear`) over adding temporary `eprintln!` statements — while
   keeping the test itself strictly black-box at the confirmed seam.
2. **One slice at a time.** One seam, one test, one minimal implementation.
3. **Refactor while green.** After the smallest green implementation, refactor
   the code and tests this slice touched without changing behavior, keeping
   the tests green. Larger standalone restructuring uses
   `refactor-architecture`; standalone refactoring with no behavior change
   stays with review.
4. **Close each cycle with evidence.** Call `lisp_eval` with the cycle record;
   the next slice starts only on `closed`:

   form: `(if (and (string= red "failed") (string= green "passed") (string= seam_confirmed "yes") (stringp seam_authority) (not (string= seam_authority "")) (stringp oracle) (not (string= oracle "implementation")) (not (string= oracle ""))) (quote closed) (quote open))`

   env: `{"red": "<observed result of the first run>", "green": "<observed result after the change>", "seam_confirmed": "yes|no", "seam_authority": "<user-confirmation or recorded-delegation locator>", "oracle": "literal|worked-example|spec|implementation"}` — `seam_authority` must be a present, non-empty string naming the actual confirmation or scoped delegation record; a bare `yes` is insufficient (a null or empty `seam_authority` returns `open`, and an absent key refuses with the engine's unbound-symbol error). The oracle must be a present, non-empty string: the `stringp` and non-empty checks exist because a null or empty oracle would silently pass the old non-implementation check (a null is not the implementation, so the double negative approved it — the tautology guard bypassed exactly when the provenance is missing; an absent key refuses with the engine's unbound-symbol error, which is honest).

   ```lisp-receipts
   {"gate":"cycle","case":"closed","env":{"red":"failed","green":"passed","seam_confirmed":"yes","seam_authority":"operator turn 2026-12-22, technical seams only","oracle":"literal"},"expected":"closed"}
   {"gate":"cycle","case":"null-authority","env":{"red":"failed","green":"passed","seam_confirmed":"yes","seam_authority":null,"oracle":"literal"},"expected":"open"}
   {"gate":"cycle","case":"blank-authority","env":{"red":"failed","green":"passed","seam_confirmed":"yes","seam_authority":"","oracle":"literal"},"expected":"open"}
   {"gate":"cycle","case":"tautology-implementation","env":{"red":"failed","green":"passed","seam_confirmed":"yes","seam_authority":"operator turn 2026-12-22, technical seams only","oracle":"implementation"},"expected":"open"}
   {"gate":"cycle","case":"null-oracle","env":{"red":"failed","green":"passed","seam_confirmed":"yes","seam_authority":"operator turn 2026-12-22, technical seams only","oracle":null},"expected":"open"}
   {"gate":"cycle","case":"empty-oracle","env":{"red":"failed","green":"passed","seam_confirmed":"yes","seam_authority":"operator turn 2026-12-22, technical seams only","oracle":""},"expected":"open"}
   {"gate":"cycle","case":"unconfirmed-seam","env":{"red":"failed","green":"passed","seam_confirmed":"no","seam_authority":"operator turn 2026-12-22, technical seams only","oracle":"literal"},"expected":"open"}
   ```

   An `open` cycle names what is missing: a test that never failed, a seam
   never agreed or lacking a non-empty `seam_authority` locator, an expected
   value derived from the code, or a provenance value that is absent, empty, or
   not a string. Bound: at most 3 open cycles
   per slice. Re-enter at red on each `open`; after the third consecutive
   `open`, stop and surface the missing evidence to the user — no further
   retry in this session.
5. **Close the slice with `TDD-2` (`lisp_eval`).** After all cycles for the slice close and `./script/clippy` plus the crate's tests run, verify:
   - form: `(and (numberp open_cycles_count) (numberp closed_cycles_count) (numberp clippy_exit_code) (numberp test_exit_code) (= open_cycles_count 0) (> closed_cycles_count 0) (= clippy_exit_code 0) (= test_exit_code 0))`
   - env: `{"open_cycles_count": 0, "closed_cycles_count": 1, "clippy_exit_code": 0, "test_exit_code": 0}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"TDD-2","case":"pass","env":{"open_cycles_count":0,"closed_cycles_count":1,"clippy_exit_code":0,"test_exit_code":0},"expected":true}
     {"gate":"TDD-2","case":"open-cycles-nonzero","env":{"open_cycles_count":1,"closed_cycles_count":1,"clippy_exit_code":0,"test_exit_code":0},"expected":false}
     {"gate":"TDD-2","case":"zero-closed-cycles","env":{"open_cycles_count":0,"closed_cycles_count":0,"clippy_exit_code":0,"test_exit_code":0},"expected":false}
     {"gate":"TDD-2","case":"clippy-failed","env":{"open_cycles_count":0,"closed_cycles_count":1,"clippy_exit_code":1,"test_exit_code":0},"expected":false}
     {"gate":"TDD-2","case":"test-failed","env":{"open_cycles_count":0,"closed_cycles_count":1,"clippy_exit_code":0,"test_exit_code":101},"expected":false}
     {"gate":"TDD-2","case":"non-numeric-exit-code","env":{"open_cycles_count":0,"closed_cycles_count":1,"clippy_exit_code":"0","test_exit_code":0},"expected":false}
     ```

## Registry Templates

| Template | Use |
|---|---|
| `tdd/tdd-seams` | Before the first test: propose seams, layers and expectation contracts for the user to confirm. |
| `tdd/tdd-cycle` | One cycle: the failing test, the observed red, the minimal change, the observed green. |

Render with `render_template` and the context the template's contract names.
Template context variables (from each template's `[inference]` contract):
- `tdd-seams.j2`: `task`, `crate_scope`, `public_interface` (optional)
- `tdd-cycle.j2`: `behavior`, `seam`, `layer`, `falsifier`, `oracle`, `crate_scope`

Copyable context documents (field names from each contract). Write each example below to a UTF-8 JSON file and pass its path as `context_path`, not as a wire-format `context` object; when using `context`, pass the complete JSON text string encoding the same object.

- `tdd/tdd-seams`: `{"task": "<behavior to add or bug to fix>", "crate_scope": "<crate or module path>", "public_interface": "<optional public API signature>"}`
- `tdd/tdd-cycle`: `{"behavior": "<single observable behavior>", "seam": "<confirmed public seam>", "layer": "example", "falsifier": "<how the test can fail>", "oracle": "literal", "crate_scope": "<crate or module path>"}`

## Regression case

Run the cycle gate's branch matrix through `lisp_eval` (receipts live 2026-09-30, extended 2026-12-27 with `seam_authority`):

- closed: `{"red": "failed", "green": "passed", "seam_confirmed": "yes", "seam_authority": "operator turn 2026-12-22, technical seams only", "oracle": "literal"}` → `"closed"`
- null or blank authority: same env with `"seam_authority": null` or `""` → `"open"` (bare `seam_confirmed: "yes"` without a locator cannot close)
- absent authority: env without `seam_authority` → `unbound symbol: seam_authority` (fail-closed)
- tautology guard: same env with `"oracle": "implementation"` → `"open"`
- null oracle: same env with `"oracle": null` → `"open"` (before the `stringp` repair this returned `"closed"` — the lie the repair removes; the before/after receipts are pinned)
- absent oracle: env without the key → `unbound symbol: oracle` (the engine's typed refusal — honest, not a silent pass)
- unconfirmed seam: `"seam_confirmed": "no"` → `"open"`

The gate form and the five-branch receipts above are executed through
the live tool (`lisp_eval`); the skill's forms are verified at audit
and use time, never anchored in code.

`TDD-1` receipts over the tdd-seams render's real `seams[]` shape (`layer`, `oracle`, `boundary_fakes`), executed 2026-11-13 through the `hkask_lisp` evaluator and re-evaluated by `{artifacts_dir}/skills/tdd/2026-11-13-tdd1-repair/receipts.sh` — now the `lisp-receipts` block beside the form, evaluated by `check-skill-lisp-forms.sh`:

| seams | pass | field that names it |
|---|---|---|
| one example seam, oracle literal, fakes [InferencePort] | true | |
| layer `unit` | false | `invalid_layer_seams` [0] |
| layers loop-closure, proof, property | true | the four layers |
| second seam with oracle `implementation` | false | `implementation_oracle_seams` [1] |
| oracle null, or the key absent | false | a missing oracle is not an independent one |
| fakes [InferencePort, SessionStore] | false | `internal_mock_seams` [0] — SessionStore is an internal collaborator |
| fakes [MemoryPort, Fs, Clock, HttpClient, Rng] | true | boundary ports |
| fakes [] | true | nothing faked is allowed |
| fakes [7] | false | a non-string entry is not a port |
| fakes as a string or the key absent | false | `internal_mock_seams` [0] — `boundary_fakes` must be a present list |
| empty or null seams | false | `seams_count` 0 |

Before this repair TDD-1 took four counts the agent tallied over the render (`seams_count`, `invalid_layers_count`, `impl_oracles_count`, `internal_mocks_count`); the last had no field in the render to count from.

## Constraints

- A green claim names the command that ran and its observed output; a claim
  without a run is not a result.
- `./script/clippy` and the crate's tests run before a slice is reported done.
- Stale comments describing old behavior are updated in the same change.
- No `unwrap()` in production code; tests may use `expect("reason")`.

## Relationship to Other Skills

- `task-breakdown` produces the slices this skill executes one at a time.
- `deep-module` supplies the interface vocabulary when a seam's shape is unclear.
- `code-review` owns standalone refactoring and the post-change review; this
  skill owns the refactor-after-green step inside each slice.
- `bug-hunt` explores for unknown defects; confirmed defects return here as
  new red tests.
- `refactor-architecture` supplies the safety net (`ra-safety-net`) for
  behavior-preserving work and confirmed bugs in untested code before the
  loop starts.
- `lean-prover` handles proofs; a passing property is evidence, not proof.
