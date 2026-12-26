---
name: idiomatic-rust
description: "Type-driven Rust design through eight design principles, grounded by rust-analyzer and clippy as extrinsic oracles. Use when writing or changing Rust, designing a Rust type or API, debugging borrow-checker, lifetime, trait, or clippy findings, or reviewing a Rust design (not a diff) — .rs files, cargo, crates, rustdoc, tests. Propose type-driven solutions informed by LSP code actions and refine through adversarial review verified against compiler feedback."
audience: user
---

# Idiomatic Rust

Type-driven Rust design, grounded by rust-analyzer and clippy as extrinsic
oracles. The eight principles below are a **design lens** — a synthesis of
widely used Rust design mantras, not a citable spec. The citable anchors are
the Rust API Guidelines (rust-lang.github.io/api-guidelines) and *The Rust
Programming Language* (Klabnik & Nichols). Provenance notes:

- "Make invalid states unrepresentable" is widely attributed to **Yaron
  Minsky** (OCaml), not Graydon Hoare; it is a general type-system mantra.
- The Rust API Guidelines are the canonical, versioned reference for API
  design and are enforced as a checklist gate in the design phase (see
  *API Guidelines checklist gate*).

The LLM reasons about design through the eight principles; the compiler and
clippy verify whether the reasoning is correct.

## The compiler as extrinsic oracle

Without compiler feedback, the skill operates on intrinsic reasoning alone —
the LLM assesses and critiques its own proposals. This is the Dunning-Kruger
trap: the LLM may confidently propose a design the borrow checker would reject.
The compiler is the extrinsic oracle that closes the gap:

| Phase | Tool | What it grounds |
|-------|------|-----------------|
| Inquiry | `./script/clippy -p <crate> --message-format=json` on the existing code (the baseline) | rustc errors and warnings and clippy lints, each with its code, file and line — the starting point for the assessment |
| Inquiry | `go_to_definition` | The ownership graph as the code has it |
| Design | `get_code_actions` | Compiler-verified refactor suggestions as design starting points |
| Challenge | the same clippy command on the applied proposal | Whether the proposal compiles, which lints it introduces and which it resolves |
| Challenge | `find_references` | The actual blast radius |
| Challenge | `cargo +nightly miri test` where the proposal contains `unsafe` | Undefined behaviour |

One capture serves both oracles: clippy runs rustc, so its JSON output carries
rustc's errors and warnings as well as the lints.

Each compiler diagnostic is interpreted through the type-driven lens:
- Borrow checker error → Principle 2 (ownership is architecture)
- Type mismatch → Principle 1 (invalid states unrepresentable)
- Lifetime error → Principle 2 (ownership) or Principle 5 (explicit)
- Missing trait impl → Principle 6 (composition over inheritance)
- Panic path → Principle 7 (errors as values)
- Unsafe block → Principle 8 (unsafe as contract)

**Lint-policy boundary.** This workspace's `[workspace.lints]` is deliberately
minimal: specific denies (`dbg_macro`, `todo`, `redundant_clone`,
`disallowed_methods`) and no general style restriction. A clean clippy capture
is therefore a floor, not evidence of idiomatic design; the API-guideline gate
and the challenge bug-class checklist remain necessary. Before citing a lint as
machine-checkable, confirm on the local toolchain that it fires — a lint that
does not fire is not an oracle.

**Pinned dependency source (Stratum 2).** When designing against external crate
APIs, follow `kask/docs/architecture/core/source-driven-practice.md`: verify the
pinned version in `Cargo.toml`/`Cargo.lock` and inspect local crate source via
`go_to_definition` or `cargo doc` before consulting versioned `docs.rs` pages.
Surface conflicts between crate docs and existing workspace conventions rather
than silently choosing one.

## Tool availability preflight

Before inquiry, confirm that `go_to_definition`, `get_code_actions`,
`apply_code_action`, and `find_references` are actually exposed to this
session. They are gated by the `lsp-tool` feature flag, and that flag is not
enabled for staff (`crates/feature_flags/src/flags.rs:57-67`,
`crates/agent/src/tools.rs:427-434`). A `spawn_agent` child inherits the
parent's `App` flags; there is no per-child override
(the child is created through `create_subagent_with_delegation` with the parent's
`cx: &mut App`, `crates/agent/src/tools/spawn_agent_tool.rs:554-559,803-809`;
flags are App-global, `crates/agent/src/tools.rs:427-434`).

- In an eval harness, enable the flag deliberately: `eval_cli` accepts
  `ZED_EVAL_ENABLE_FLAGS=lsp-tool` (`crates/eval_cli/src/main.rs:206-219`),
  and records the resolved state as `lsp_tools_enabled` in `result.json`.
  A GUI session can use a staff-only `feature_flags` settings override.
- If any required LSP tool is unavailable, stop before the design loop and
  report `lsp_tools_unavailable` with the result `unverified`. Pass
  `code_actions: []` and `reference_results: []`. Do not substitute `grep`,
  `go_to_definition`-like text, or any other output for these tools, and never
  claim `IR-2 converged`: the `no-references` receipt returns `continue` with
  `references_not_examined`, and a missing oracle is not a passed one.
- The gate checks that a `reference_results` entry was passed, not that the
  tool produced it. A non-empty list is therefore not provenance. Passing
  grep output as `find_references` output is a protocol violation, not a
  workaround.

This preflight is P: it is the agent's observation of its own tool surface,
not a machine-verified flag. The compiler-facts gates cannot see tool
availability, so the skill must refuse convergence explicitly.

## Library and application targets

Classify the target before designing, and state the evidence in the inquiry's
`reasoning`:

- **Library** — the crate has a `lib.rs`, public items other crates consume, or
  a published `Cargo.toml`. Apply the API-design rules strictly: private fields,
  common traits, `#[non_exhaustive]` where evolution is expected, and the
  API-guideline checklist gate.
- **Application** — a binary, UI, or internal module. Favor simplicity and
  directness: concrete types, `String`/`&str` over `impl Into<String>`,
  `anyhow`-style errors, `Vec` returns, and no speculative generality.

If the target is ambiguous, say which classification you assumed. The
classification changes strictness, not the eight principles or the gates.

## D/P labelling

Design proposals and the adversarial review's findings are P — judgment,
critiqued by the compiler and clippy. Everything the gates read is D: the
**Compiler facts** filter (`jq`) turns the captured tool output into statuses,
code lists and counts, and `IR-1` and `IR-2` (`lisp_eval`) decide from those
and from the templates' outputs as returned. No count, status or flag is
typed. A finding is compiler-confirmed only when every diagnostic code it
cites is in the measured list; a proposal the compiler has not seen is
`undetermined`, never converged.

## Initial and target condition

- **Initial condition:** the Rust design problem and constraints, the existing code, and a run directory holding the baseline capture of that code.
- **Target condition:** `IR-2` returns `converged`: the applied proposal compiles, introduces no lint the baseline did not have, at least one changed type had its references examined by `find_references`, no API-guideline violation is left `open`, and Miri reported no undefined behaviour. If the LSP tools were unavailable at preflight, the result is `unverified` and the loop does not converge. `continue` re-enters inquiry with the challenge directives; `oscillating` and `stop_bound` go to the operator; `undetermined` is reported as unverified. Three iterations is the bound.

## When to Use

- Assessing a Rust design problem against the eight design principles to identify invariants, invalid states, ownership graphs, and error domains.
- Writing or changing Rust where type design, ownership, error handling, or API shape is load-bearing: new crates, modules, types, traits, `.rs` files, `Cargo.toml`, tests, or rustdoc.
- Debugging borrow-checker, lifetime, trait-impl, or clippy findings by mapping each diagnostic to the principle it violates.
- Proposing type-driven Rust solutions with code examples, applying algebraic types, ownership patterns, error propagation, and trait design.
- Conducting adversarial reviews of a Rust design proposal to find gaps, test edge cases, challenge assumptions, and identify deeper ecosystem connections.
- Deciding whether an idiomatic-rust design has converged, from compiler diagnostics and clippy counts rather than a self-scored critique.

## When NOT to Use

- Non-Rust languages — this skill's oracles are rust-analyzer and clippy.
- Machine-checked proof — use `lean-prover`.
- Reviewing a change against its spec — use `code-review`; this skill designs, it does not adjudicate diffs.

## PDCA Loop

```
Plan:  Inquiry   → capture the baseline, assess against the eight principles, gate with IR-1
Do:    Design    → propose type-driven solutions informed by get_code_actions
Check: Challenge → apply the proposal, capture it, review it adversarially, gate with IR-2
Act:   Loop      → on `continue`, re-enter inquiry with the challenge's directives
```

The loop targets inquiry, not design, so challenge findings re-inform the
assessment, and the inquiry reads the diagnostics of the code as it now stands.
At most three iterations: `IR-2` counts them from the experiment record and
returns `stop_bound` on a third iteration that still has an open reason, and on
any attempt at a fourth.

## Run directory and compiler facts

Each design problem has one run directory,
`{artifacts_dir}/skills/idiomatic-rust/{date}-{run}/` (`{run}` a readable
slug naming the problem). Create it with `create_directory` (or `terminal`)
and initialize its capture files:

```
mkdir -p <run_dir> && touch <run_dir>/baseline.jsonl <run_dir>/proposed.jsonl <run_dir>/unsafe.txt <run_dir>/proposal.diff <run_dir>/untracked-files.txt <run_dir>/unsafe-introduced.txt <run_dir>/miri-stacked.txt <run_dir>/miri-tree.txt <run_dir>/experiments.jsonl
printf 'status=not_run\n' > <run_dir>/capture-status.txt
```

| File | Holds | Written |
|------|-------|---------|
| `baseline.jsonl` | the existing code's diagnostics | once, before any edit |
| `proposed.jsonl` | the proposal's diagnostics | after each applied revision |
| `unsafe.txt` | every current `unsafe` line in proposal-touched files, for context | after each applied revision |
| `proposal.diff` | the tracked HEAD diff plus untracked-file diffs | after each applied revision |
| `untracked-files.txt` | untracked files inside the explicit proposal pathspec | after each applied revision |
| `unsafe-introduced.txt` | added lines containing `unsafe`; these drive Miri | after each applied revision |
| `capture-status.txt` | `not_run`, `failed`, or `ran` for the unsafe captures | initialized and after each capture attempt |
| `miri-stacked.txt` | Miri's Stacked Borrows output | only when introduced lines exist |
| `miri-tree.txt` | Miri's Tree Borrows output | only when introduced lines exist |
| `experiments.jsonl` | the loop's history | one line after each `IR-2` (see *Experiment record*) |

The proposal pathspec is explicit and minimal; never default to a repository-wide
scan, so other sessions' edits are outside the proposal. Tracked HEAD diff covers
staged and unstaged edits. Every `unsafe` line in an untracked proposal file,
including an ignored file inside that explicit pathspec, is introduced. A moved
or edited line is conservatively introduced; age and unchanged text are never
safety evidence.

```
./script/clippy -p <crate> --message-format=json > <run_dir>/baseline.jsonl 2> <run_dir>/baseline.err
./script/clippy -p <crate> --message-format=json > <run_dir>/proposed.jsonl 2> <run_dir>/proposed.err
set -euo pipefail
trap 'rc=$?; if [ "$rc" -ne 0 ]; then printf "status=failed\n" > <run_dir>/capture-status.txt; fi' EXIT
git --no-pager diff --no-ext-diff --no-textconv HEAD --unified=0 -- <proposal pathspec> > <run_dir>/proposal.diff
git ls-files --others -- <proposal pathspec> > <run_dir>/untracked-files.txt
while IFS= read -r file; do
  if git --no-pager diff --no-index --no-ext-diff --no-textconv --unified=0 /dev/null "$file" >> <run_dir>/proposal.diff; then
    :
  else
    rc=$?
    if [ "$rc" -gt 1 ]; then exit "$rc"; fi
  fi
done < <run_dir>/untracked-files.txt
awk '/^\+[^+]/ && $0 ~ /(^|[^[:alnum:]_])unsafe([^[:alnum:]_]|$)/' <run_dir>/proposal.diff > <run_dir>/unsafe-introduced.txt
if grep -n -w unsafe <each proposal-touched file> > <run_dir>/unsafe.txt; then
  :
else
  rc=$?
  if [ "$rc" -gt 1 ]; then exit "$rc"; fi
fi
printf 'status=ran\n' > <run_dir>/capture-status.txt
# Miri is opt-in; install it once with script/setup-miri. Both memory models
# are required for introduced unsafe; neither one alone is sufficient.
if ! grep -qx 'status=ran' <run_dir>/capture-status.txt || [ ! -f <run_dir>/unsafe-introduced.txt ]; then
  printf 'status=failed\n' > <run_dir>/capture-status.txt
  exit 1
fi
if [ -s <run_dir>/unsafe-introduced.txt ]; then
  cargo +nightly miri test -p <crate> > <run_dir>/miri-stacked.txt 2>&1 && echo miri-exit=0 >> <run_dir>/miri-stacked.txt || echo miri-exit=nonzero >> <run_dir>/miri-stacked.txt
  MIRIFLAGS="-Zmiri-tree-borrows" cargo +nightly miri test -p <crate> > <run_dir>/miri-tree.txt 2>&1 && echo miri-exit=0 >> <run_dir>/miri-tree.txt || echo miri-exit=nonzero >> <run_dir>/miri-tree.txt
fi
```

The clippy command exits nonzero whenever it reports anything (it denies
warnings), and `grep` exits 1 when it finds nothing; neither is a failure of
the capture. An empty `baseline.jsonl`, `proposed.jsonl`, or either Miri
capture means that tool did not run. For unsafe captures, `capture-status.txt`
is authoritative: `ran` with an empty introduced file means zero introduced
lines was measured; `not_run` or `failed` means the capture is invalid. Stop as
unverified on the latter states—never interpret them as zero and never run Miri
or `IR-2` on them. The compiler-facts filter also forces the gate's
`baseline_status` and `proposed_status` to `not_run` for an invalid capture, so
IR-2's existing `undetermined` branch fires even if a caller mistakenly invokes
it; top-level build statuses remain unchanged for diagnosis. Recapture after
every applied revision.

Capture is lexical, not a Rust parser: block comments, strings, macros and
multiline constructs can misclassify lines, and unusual filenames need care.
Those limitations stay visible in the report. Target-specific SIMD, inline
assembly, FFI and unsupported targets are not granted a model-invented Miri
exemption; required alternative evidence and its limits must be named.

### Compiler facts

Save the filter below verbatim as `<run_dir>/compiler-facts.jq` when the run
directory is created, and run it after every capture:

```
jq -n --rawfile baseline <run_dir>/baseline.jsonl --rawfile proposed <run_dir>/proposed.jsonl --rawfile unsafe_grep <run_dir>/unsafe.txt --rawfile unsafe_introduced <run_dir>/unsafe-introduced.txt --rawfile capture_status <run_dir>/capture-status.txt --rawfile miri_stacked <run_dir>/miri-stacked.txt --rawfile miri_tree <run_dir>/miri-tree.txt --rawfile record <run_dir>/experiments.jsonl '$ARGS.named' | jq -c -f <run_dir>/compiler-facts.jq > <run_dir>/facts.json
```

```jq
def records: split("\n") | map(fromjson? | select(type == "object"));
def diagnostics: map(select(.reason == "compiler-message") | .message
    | select((.level == "error" or .level == "warning") and (.spans | length) > 0)
    | {code:(.code.code // (if .level == "error" then "rustc-error" else "rustc-warning" end)),
       level:.level, message:.message,
       file:([.spans[] | select(.is_primary) | .file_name][0]),
       line:([.spans[] | select(.is_primary) | .line_start][0])}) | unique;
def status: if (any(.[]; .reason == "build-finished") | not) then "not_run"
  elif any(.[]; .reason == "build-finished" and .success == false) and (diagnostics | length) == 0
  then "unexplained_failure" else "ran" end;
def hard: .code == "rustc-error" or (.code | test("^E[0-9]{4}$"));
def key: [.code, .file, .message] | tojson;
def tally: reduce .[] as $d ({}; .[$d | key] += 1);
def beyond($seen): group_by(key)
  | map((length - ($seen[.[0] | key] // 0)) as $n | select($n > 0) | .[0] + {count:$n});
def miri_status: if test("^\\s*$") then "not_run" elif test("Undefined Behavior") then "ub"
  elif test("miri-exit=nonzero") then "failed"
  elif test("miri-exit=0\\s*$") then "passed" else "failed" end;
def miri_overall($a; $b):
  if $a == "ub" or $b == "ub" then "ub"
  elif $a == "passed" and $b == "passed" then "passed"
  elif $a == "not_run" and $b == "not_run" then "not_run"
  else "failed" end;
def context_unsafe_lines: split("\n")
  | map(select(length > 0 and (test("^([^:]+:)?[0-9]+:\\s*//") | not)));
def introduced_unsafe_lines: split("\n")
  | map(select(length > 0 and (test("^\\+\\s*//") | not)
    and (test("^([^:]+:)?[0-9]+:\\s*//") | not)));
def capture_state:
  (split("\n") | map(select(length > 0)) | .[0] // "status=not_run")
  | if . == "status=ran" then "ran" elif . == "status=failed" then "failed" else "not_run" end;
(.baseline | records) as $b | (.proposed | records) as $p | (.record | records) as $r
| if all($r | to_entries[]; .value.iteration == .key + 1 and (.value.confirmed | type) == "number")
  then . else error("experiment record out of sequence or without a confirmed count") end
| ($b | status) as $bs | ($p | status) as $ps
| ($b | diagnostics) as $bd | ($p | diagnostics) as $pd
| (if $ps == "ran" then $pd else $bd end) as $current
| (.miri_stacked | miri_status) as $ms
| (.miri_tree | miri_status) as $mt
| (.unsafe_grep | context_unsafe_lines) as $context
| (.unsafe_introduced | introduced_unsafe_lines) as $introduced
| (.capture_status | capture_state) as $capture
| [$bd[] | select(hard | not)] as $bl | [$pd[] | select(hard | not)] as $pl
| {baseline_status:$bs, proposed_status:$ps,
   open_codes:($current | map(.code) | unique),
   diagnostics:$current,
   compile_errors:(if $ps == "ran" then [$pd[] | select(hard)] else [] end),
   new_lints:(if $ps == "ran" then $pl | beyond($bl | tally) else [] end),
   resolved_lints:(if $ps == "ran" then $bl | beyond($pl | tally) else [] end),
   unsafe_capture:$capture,
   unsafe_lines:$introduced,
   unsafe_context_lines:$context,
   miri_stacked:$ms,
   miri_tree:$mt,
   miri:(miri_overall($ms; $mt))}
| . + {gate:{baseline_status:(if $capture == "ran" then $bs else "not_run" end),
   proposed_status:(if $capture == "ran" then $ps else "not_run" end),
   open_codes, miri,
   compile_errors:(.compile_errors | length), new_lints:(.new_lints | length),
   unsafe_capture:$capture,
   unsafe_lines:($introduced | length),
   pre_existing_unsafe_lines:(if ($context | length) > ($introduced | length)
     then ($context | length) - ($introduced | length) else 0 end),
   history:($r | map(.confirmed)), iteration:(($r | length) + 1)}}
```

`facts.json` is the templates' `compiler_facts` input, whole. It holds:

- `baseline_status`, `proposed_status` — `ran`, `not_run` (the capture is empty or holds no build result), or `unexplained_failure` (the build failed and reported no diagnostic: a toolchain or dependency failure, not a finding).
- `diagnostics`, `open_codes` — what is reported on the code as it now stands: the proposal's diagnostics once it has run, the baseline's before. With warnings denied every lint arrives at level `error`, so the filter tells compile errors from lints by code (`E` plus four digits, or no code at all), never by level.
- `compile_errors`, `new_lints` (reported on the proposal more times than on the baseline, matched by code, file and message so that a moved line is not a new lint), `resolved_lints`.
- `unsafe_capture` — `ran`, `not_run`, or `failed` from `capture-status.txt`.
- `unsafe_lines` — proposal-introduced `unsafe` lines only (added comment lines dropped). This is the count IR-2 uses for Miri.
- `unsafe_context_lines` — every current `unsafe` line in proposal-touched files, retained as context rather than as automatic findings. `gate.pre_existing_unsafe_lines` is the context count minus the introduced count, floored at zero; moved/edited lines are conservatively introduced.
- `miri_stacked` and `miri_tree` (`not_run`, `passed`, `ub`, or `failed` per memory model), and `miri` (the aggregate: `passed` only when both models pass; `ub` if either reports UB; `not_run` only when neither ran; otherwise `failed`).
- `gate` — the statuses, the codes, the counts of the lists above, and `history` and `iteration` read from the experiment record. This object is what the two gates take. The filter refuses a record whose lines are out of sequence or lack a `confirmed` count.

## Gates

Both gates take the `gate` object of `facts.json` unchanged (print it with
`jq -c .gate <run_dir>/facts.json`) beside the template outputs as returned.
Type no count, status or code into an env.

### IR-1 — the inquiry accounts for what the compiler reported

```lisp
(begin (define codes-of (lambda (rows) (if (is_null rows) (list) (append (assoc! "diagnostic_codes" (car rows)) (codes-of (cdr rows)))))) (define without (lambda (xs ys) (if (is_null xs) (list) (if (member (car xs) ys) (without (cdr xs) ys) (cons (car xs) (without (cdr xs) ys)))))) (let ((grounded (string= (assoc! "baseline_status" gate) "ran")) (unexplained (without (assoc! "open_codes" gate) (append (codes-of principle_violations) (codes-of invalid_states))))) (list (list "verdict" (cond ((= (length invariants) 0) "incomplete") ((not grounded) "ungrounded") ((not (is_null unexplained)) "incomplete") (t "pass"))) (list "unexplained_codes" unexplained) (list "invariants" (length invariants)))))
```

- env: `{ "gate": <facts.json's gate>, "invariants": <inquiry output>, "principle_violations": <inquiry output>, "invalid_states": <inquiry output> }`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"IR-1","case":"pass","env":{"gate":{"baseline_status":"ran","open_codes":["E0308","clippy::ptr_arg"]},"invariants":["a queue is never empty"],"principle_violations":[{"principle":1,"diagnostic_codes":["E0308"]}],"invalid_states":[{"state":"s","diagnostic_codes":["clippy::ptr_arg"]},{"state":"t","diagnostic_codes":[]}]},"expected":{"verdict":"pass","unexplained_codes":[],"invariants":1}}
  {"gate":"IR-1","case":"clean-baseline","env":{"gate":{"baseline_status":"ran","open_codes":[]},"invariants":["a queue is never empty"],"principle_violations":[],"invalid_states":[]},"expected":{"verdict":"pass","unexplained_codes":[],"invariants":1}}
  {"gate":"IR-1","case":"uncited-code","env":{"gate":{"baseline_status":"ran","open_codes":["E0308","clippy::ptr_arg"]},"invariants":["a queue is never empty"],"principle_violations":[{"principle":1,"diagnostic_codes":["E0308"]}],"invalid_states":[{"state":"t","diagnostic_codes":[]}]},"expected":{"verdict":"incomplete","unexplained_codes":["clippy::ptr_arg"],"invariants":1}}
  {"gate":"IR-1","case":"no-invariants","env":{"gate":{"baseline_status":"ran","open_codes":["E0308","clippy::ptr_arg"]},"invariants":[],"principle_violations":[{"principle":1,"diagnostic_codes":["E0308"]}],"invalid_states":[{"state":"s","diagnostic_codes":["clippy::ptr_arg"]},{"state":"t","diagnostic_codes":[]}]},"expected":{"verdict":"incomplete","unexplained_codes":[],"invariants":0}}
  {"gate":"IR-1","case":"ungrounded-not-run","env":{"gate":{"baseline_status":"not_run","open_codes":[]},"invariants":["a queue is never empty"],"principle_violations":[{"principle":1,"diagnostic_codes":["E0308"]}],"invalid_states":[{"state":"s","diagnostic_codes":["clippy::ptr_arg"]},{"state":"t","diagnostic_codes":[]}]},"expected":{"verdict":"ungrounded","unexplained_codes":[],"invariants":1}}
  {"gate":"IR-1","case":"ungrounded-unexplained-failure","env":{"gate":{"baseline_status":"unexplained_failure","open_codes":[]},"invariants":["a queue is never empty"],"principle_violations":[{"principle":1,"diagnostic_codes":["E0308"]}],"invalid_states":[{"state":"s","diagnostic_codes":["clippy::ptr_arg"]},{"state":"t","diagnostic_codes":[]}]},"expected":{"verdict":"ungrounded","unexplained_codes":[],"invariants":1}}
  ```
- `pass` — at least one invariant, the baseline ran, and every open diagnostic code is cited by a principle violation or an invalid state.
- `incomplete` — no invariant was listed, or `unexplained_codes` names diagnostics the assessment does not account for. Re-run the inquiry once with those codes named in `iteration_focus`; a second `incomplete` stops the run and is reported with the codes.
- `ungrounded` — the baseline did not run. The design may proceed, and the report says it is unverified; `IR-2` will return `undetermined`.

### IR-2 — convergence

```lisp
(begin (define codes-of (lambda (rows) (if (is_null rows) (list) (append (assoc! "diagnostic_codes" (car rows)) (codes-of (cdr rows)))))) (define without (lambda (xs ys) (if (is_null xs) (list) (if (member (car xs) ys) (without (cdr xs) ys) (cons (car xs) (without (cdr xs) ys)))))) (define confirmed-in (lambda (rows codes) (if (is_null rows) 0 (+ (if (and (not (is_null (assoc! "diagnostic_codes" (car rows)))) (is_null (without (assoc! "diagnostic_codes" (car rows)) codes))) 1 0) (confirmed-in (cdr rows) codes))))) (define open-in (lambda (rows) (if (is_null rows) (list) (if (member (assoc! "status" (car rows)) (list "fixed" "justified")) (open-in (cdr rows)) (cons (assoc! "guideline" (car rows)) (open-in (cdr rows))))))) (let ((open (assoc! "open_codes" gate)) (findings (append gaps edge_cases)) (history (assoc! "history" gate)) (iteration (assoc! "iteration" gate)) (miri (assoc! "miri" gate)) (has-unsafe (> (assoc! "unsafe_lines" gate) 0))) (let ((confirmed (confirmed-in findings open)) (unsupported (without (codes-of findings) open)) (open-guidelines (open-in guideline_violations))) (let ((series (append history (list confirmed))) (reasons (append (if (> (assoc! "compile_errors" gate) 0) (list "compile_errors") (list)) (if (> (assoc! "new_lints" gate) 0) (list "new_lints") (list)) (if (= (length reference_results) 0) (list "references_not_examined") (list)) (if (is_null open-guidelines) (list) (list "guideline_open")) (if (and has-unsafe (string= miri "ub")) (list "miri_ub") (list)) (if (and has-unsafe (not (string= miri "passed")) (not (string= miri "ub"))) (list "miri_not_passed") (list))))) (let ((n (length series))) (list (list "verdict" (cond ((> iteration 3) "stop_bound") ((or (not (string= (assoc! "baseline_status" gate) "ran")) (not (string= (assoc! "proposed_status" gate) "ran"))) "undetermined") ((and (not (is_null reasons)) (>= iteration 3)) "stop_bound") ((not (is_null reasons)) "continue") ((and (>= n 3) (< (* (- (nth (- n 2) series) (nth (- n 3) series)) (- (nth (- n 1) series) (nth (- n 2) series))) 0)) "oscillating") (t "converged"))) (list "reasons" reasons) (list "iteration" iteration) (list "confirmed" confirmed) (list "unsupported_citations" unsupported) (list "open_guidelines" open-guidelines) (list "notes" (list))))))))
```

- env: `{ "gate": <facts.json's gate>, "gaps": <challenge output>, "edge_cases": <challenge output>, "guideline_violations": <design + challenge outputs>, "reference_results": <the list passed to the challenge render> }`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"IR-2","case":"converged","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"compile-error","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":["E0308"],"miri":"not_run","compile_errors":1,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["compile_errors"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"new-lint","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":2,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["new_lints"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"no-references","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":[]},"expected":{"verdict":"continue","reasons":["references_not_examined"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"open-guideline","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[{"guideline":"C-CONV","status":"open"},{"guideline":"C-DEBUG","status":"fixed"},{"guideline":"C-SEND-SYNC","status":"justified"}],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["guideline_open"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":["C-CONV"],"notes":[]}}
  {"gate":"IR-2","case":"miri-ub","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"ub","compile_errors":0,"new_lints":0,"unsafe_lines":2,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["miri_ub"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"open-guideline-names-row","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[{"guideline":"C-CONV","status":"open"},{"guideline":"C-DEBUG","status":"fixed"}],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["guideline_open"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":["C-CONV"],"notes":[]}}
  {"gate":"IR-2","case":"unknown-guideline-status","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[{"guideline":"C-CONV","status":"waived"}],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["guideline_open"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":["C-CONV"],"notes":[]}}
  {"gate":"IR-2","case":"settled-guidelines","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[{"guideline":"C-DEBUG","status":"fixed"},{"guideline":"C-SEND-SYNC","status":"justified"}],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"stale-miri","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"ub","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"proposal-not-applied","env":{"gate":{"baseline_status":"ran","proposed_status":"not_run","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"undetermined","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"build-failed-silently","env":{"gate":{"baseline_status":"ran","proposed_status":"unexplained_failure","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"undetermined","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"no-baseline","env":{"gate":{"baseline_status":"not_run","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"undetermined","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"third-iteration-open","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":1,"unsafe_lines":0,"history":[0,0],"iteration":3},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"stop_bound","reasons":["new_lints"],"iteration":3,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"second-iteration-open","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":1,"unsafe_lines":0,"history":[0],"iteration":2},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["new_lints"],"iteration":2,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"third-iteration-clean","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[0,0],"iteration":3},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":3,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"fourth-iteration","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[0,0,0],"iteration":4},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"stop_bound","reasons":[],"iteration":4,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"confirmation","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":["clippy::ptr_arg","unused_variables"],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[],"iteration":1},"gaps":[{"gap":"a","diagnostic_codes":["clippy::ptr_arg"]},{"gap":"b","diagnostic_codes":["clippy::ptr_arg","unused_variables"]},{"gap":"c","diagnostic_codes":["clippy::ptr_arg","E9999"]}],"edge_cases":[{"scenario":"d","diagnostic_codes":[]},{"scenario":"e","diagnostic_codes":["unused_variables"]}],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":1,"confirmed":3,"unsupported_citations":["E9999"],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"oscillation-1-4","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":["clippy::ptr_arg"],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[1,4],"iteration":3},"gaps":[{"gap":"a","diagnostic_codes":["clippy::ptr_arg"]},{"gap":"b","diagnostic_codes":["clippy::ptr_arg"]}],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"oscillating","reasons":[],"iteration":3,"confirmed":2,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"oscillation-4-1","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":["clippy::ptr_arg"],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[4,1],"iteration":3},"gaps":[{"gap":"a","diagnostic_codes":["clippy::ptr_arg"]},{"gap":"b","diagnostic_codes":["clippy::ptr_arg"]}],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"oscillating","reasons":[],"iteration":3,"confirmed":2,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"oscillation-4-3","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":["clippy::ptr_arg"],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[4,3],"iteration":3},"gaps":[{"gap":"a","diagnostic_codes":["clippy::ptr_arg"]},{"gap":"b","diagnostic_codes":["clippy::ptr_arg"]}],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":3,"confirmed":2,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"oscillation-2-2","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":["clippy::ptr_arg"],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":0,"history":[2,2],"iteration":3},"gaps":[{"gap":"a","diagnostic_codes":["clippy::ptr_arg"]},{"gap":"b","diagnostic_codes":["clippy::ptr_arg"]}],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":3,"confirmed":2,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"unsafe-not-run","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_lines":1,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["miri_not_passed"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"unsafe-failed","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"failed","compile_errors":0,"new_lints":0,"unsafe_lines":1,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["miri_not_passed"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"unsafe-passed","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"passed","compile_errors":0,"new_lints":0,"unsafe_lines":1,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"rustdoc-only-preexisting-unsafe","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_capture":"ran","unsafe_lines":0,"pre_existing_unsafe_lines":3,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"changed-unsafe-context-open","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_capture":"ran","unsafe_lines":0,"pre_existing_unsafe_lines":1,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[{"guideline":"unsafe_context:ownership","status":"open"}],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["guideline_open"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":["unsafe_context:ownership"],"notes":[]}}
  {"gate":"IR-2","case":"changed-unsafe-context-justified","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_capture":"ran","unsafe_lines":0,"pre_existing_unsafe_lines":1,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[{"guideline":"unsafe_context:ownership","status":"justified"}],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"converged","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"introduced-unsafe-with-preexisting-context","env":{"gate":{"baseline_status":"ran","proposed_status":"ran","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_capture":"ran","unsafe_lines":1,"pre_existing_unsafe_lines":2,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"continue","reasons":["miri_not_passed"],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"unsafe-capture-not-run","env":{"gate":{"baseline_status":"not_run","proposed_status":"not_run","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_capture":"not_run","unsafe_lines":0,"pre_existing_unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"undetermined","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  {"gate":"IR-2","case":"unsafe-capture-failed","env":{"gate":{"baseline_status":"not_run","proposed_status":"not_run","open_codes":[],"miri":"not_run","compile_errors":0,"new_lints":0,"unsafe_capture":"failed","unsafe_lines":0,"pre_existing_unsafe_lines":0,"history":[],"iteration":1},"gaps":[],"edge_cases":[],"guideline_violations":[],"reference_results":["Found 3 references to `Queue`"]},"expected":{"verdict":"undetermined","reasons":[],"iteration":1,"confirmed":0,"unsupported_citations":[],"open_guidelines":[],"notes":[]}}
  ```
- Run it after every challenge. `verdict`, in the form's clause order:
  - `stop_bound` — this would be a fourth iteration, or it is the third and `reasons` is not empty. Stop; report the reasons to the operator.
  - `undetermined` — the baseline or the proposal did not run (the proposal was not applied, or its build failed without a diagnostic). Never converged: report the design as unverified. If the cause is a failed capture, repeat the capture once and run the gate again.
  - `continue` — `reasons` lists what is open: `compile_errors`, `new_lints`, `references_not_examined` (no `find_references` output was passed), `guideline_open` (`open_guidelines` names the rows neither `fixed` nor `justified`), `miri_ub` (either memory model reported undefined behavior), and `miri_not_passed` (an `unsafe` design does not have a clean pass from both memory models). Write the experiment record and re-enter inquiry.
  - `oscillating` — the confirmed-finding count went up then down, or down then up, across the last three iterations. Goes to the operator rather than looping.
  - `converged`.
- `confirmed` counts the gaps and edge cases whose cited codes are all in `open_codes`; a finding with an empty citation list is unconfirmed. `unsupported_citations` lists cited codes the compiler did not report: those findings are unconfirmed, and the report says so.
- `notes` is retained as an empty compatibility field. `gate.unsafe_lines` now
  counts only proposal-introduced `unsafe`; a converged verdict with introduced
  lines requires `miri` to be `passed`, which the compiler-facts filter emits
  only when both memory models pass. `miri_not_passed` and `miri_ub` block
  convergence instead of producing an `unsafe_not_miri_checked` note.
- `gate.pre_existing_unsafe_lines` never independently triggers Miri or deep
  review. When the diff or references show changed callers, ownership,
  threading, layout, re-entrancy, target architecture or other safety
  invariants, the challenge adds an `unsafe_context:*` guideline row. `open`
  blocks through the existing `guideline_open` reason; `justified` requires
  inspected evidence and limitations in `reasoning`. No relevant context change
  means no row and no review solely because old `unsafe` exists.
- If `gate.unsafe_capture` is not `ran`, stop as unverified before Miri or
  `IR-2`. Independently, compiler facts forces the gate's build statuses to
  `not_run` for that input, so the existing `undetermined` branch also fires on
  accidental invocation; never hand-edit a gate env to bypass it. The gate checks
  declaration shape, not whether the model found every changed invariant or
  whether the code is safe. Target-specific SIMD/FFI limitations and alternative
  evidence remain explicit; no model-granted exemption exists.
- The gate checks that a `find_references` output was passed, not what it says, and that a guideline row is marked `fixed` or `justified`, not whether the justification is sound. Those remain judgment.

## Experiment record

After each `IR-2`, append one line to `<run_dir>/experiments.jsonl`, taking
`iteration` and `confirmed` from the gate's result:

```
jq -n -c --argjson iteration <IR-2 iteration> --argjson confirmed <IR-2 confirmed> --arg outcome <IR-2 verdict> --arg next_step "<the single change the challenge prescribes>" --arg prediction "<what that change is expected to do to the next gate>" '$ARGS.named' >> <run_dir>/experiments.jsonl
```

Write it after the gate runs, so `outcome` is observed rather than predicted.
Never rewrite a line — a changed prediction is a new iteration. The record is
what makes the three-iteration bound hold: the filter derives `iteration` and
`history` from it, so a resumed session continues the count instead of
restarting it. A new design problem starts a new run directory and a new
record; a record is never shared between problems, and nothing is written to
the skill folder.

## Instructions

### idiomatic-rust-inquiry

1. Create the run directory, save the filter, and capture the baseline before any edit; on a later iteration, the captures already hold the current state. Run the **Compiler facts** filter.
2. Use `go_to_definition` to trace the ownership graph through the codebase. Issue it together with the baseline capture: neither reads the other.
3. Set `iteration_focus`: empty on the first iteration; afterwards, the previous challenge's `refinement_directives` and the last experiment record's `next_step`, `prediction` and `outcome`.
4. Render `idiomatic-rust/idiomatic-rust-inquiry` with `facts.json` as `compiler_facts` and the code as it now stands as `existing_code`, and execute it: evaluate the design against each of the eight principles; list the invariants; identify the invalid states; map who creates, observes, mutates and destroys each value; define the error domain; list the violations; list the improvement targets. Cite the diagnostic codes behind each compiler-confirmed entry. Do not assign `severity`, `impact`, `effort`, or `expected_improvement` labels: the contracts omit them, IR-2 is the adjudication oracle for convergence, and prioritization among confirmed findings is an operator decision.
5. Run `IR-1`.

### idiomatic-rust-design

1. Run `get_code_actions` on the types the improvement targets name. Rust-analyzer's refactor suggestions are compiler-verified starting points; pass each output as returned in `code_actions`.
2. Design types that make wrong usage impossible by replacing `String` with validating newtypes, `bool` with two-variant enums, `Vec<T>` with non-empty types, raw integers with unit-aware newtypes, and invalid `Option<T>` with non-nullable types. Where a plain replacement type is not enough, extend the same move with the deeper pattern menu (absorbed from actionbook/rust-skills `m05-type-driven`): typestate — state machines as type parameters so invalid transitions do not compile (`Connection<Disconnected>` consumed to produce `Connection<Connected>`); sealed traits — a closed implementor set without closing use (`mod private { pub trait Sealed {} }`); marker traits — compile-time capability flags (`trait Validated {}`); `PhantomData<T>` — type-level relationships at zero runtime cost; ZST markers — unit structs as compile-time tags (`struct Invariant;`). Evaluate and extend the compiler's suggestions against the design goals.
3. Map the ownership DAG for each value, explicitly choosing single owners, shared immutable access, shared mutable access, or borrowed access.
4. Ensure every fallible function returns `Result<T, E>`, using `thiserror` for libraries and `anyhow` for applications, avoiding `unwrap()` in library code, and documenting all panics.
5. Design traits that define capabilities rather than taxonomies, preferring many small traits, using `impl Trait` in return positions, deriving common traits, and implementing `From<T>` for conversions.
6. Reference the current Rust ecosystem for each design decision, citing std library patterns, key crates, relevant RFCs, and API guidelines.
7. Record which design decisions were compiler-suggested vs LLM-originated in `compiler_actions_used`.
8. **Run the Rust API Guidelines checklist** against the proposed public API (https://rust-lang.github.io/api-guidelines/checklist.html). Record every violated guideline in `guideline_violations` with its guideline ID, the proposed item and a `status`: `fixed`, `justified`, or `open`. `IR-2` does not converge while a row is `open`.

### idiomatic-rust-challenge

1. **Apply the proposal to the crate** with `edit_file`, so the compiler can see it. Applying edits the working tree: do it when the request is to make the change. When the request is for a design only, do not apply — `IR-2` then returns `undetermined`, and the design is delivered as unverified with the offer to apply it.
2. If preflight found the LSP tools unavailable, do not run this step and do not claim convergence: report `lsp_tools_unavailable` / `unverified` with `reference_results: []`. Otherwise issue together, since none reads another's result: the clippy capture into `proposed.jsonl`, **`find_references`** on each type being changed (pass each output as returned in `reference_results`), and the pathspec-scoped unsafe captures. If `capture-status.txt` is not `ran`, stop as unverified; do not run Miri or `IR-2`. If `unsafe-introduced.txt` is not empty, run Miri under both memory models and record both:

   - `cargo +nightly miri test -p <crate>` (Stacked Borrows, default)
   - `MIRIFLAGS="-Zmiri-tree-borrows" cargo +nightly miri test -p <crate>`

   For allocation-free unsafe cores, add a bounded Kani harness. For FFI-heavy
   code, consider `cargo-careful`. A single Miri configuration is not sufficient
   evidence for introduced `unsafe`. Pre-existing lines in `unsafe.txt` do not
   independently trigger Miri or deep review. Then run the **Compiler facts**
   filter. Never substitute grep output for `find_references` output.
3. Render `idiomatic-rust/idiomatic-rust-challenge` with the new `facts.json` and execute it: find the gaps where the design fails the original problem, misses scenarios or leaves state transitions unhandled, citing specific types or functions and the diagnostic codes that confirm them; test edge cases for each type (empty inputs, maximum values, concurrent access, errors at each step, mid-operation shutdown); challenge the proposal's claims of correctness, performance and safety with counterexamples; connect the design to std types, popular crates, RFCs and API guidelines; produce a refinement directive for each gap or edge case. For pre-existing `unsafe`, inspect the diff and references for changed callers, ownership, threading, layout, re-entrancy, target architecture or other safety invariants. Add an `unsafe_context:*` row to `guideline_violations` only when such context changed: `open` until inspected, then `justified` with evidence and limitations in `reasoning`. Age is not justification, and the declaration is not a semantic safety proof.
4. Run `IR-2`, then append the experiment record.
5. If the run ends on anything but `converged` with `compile_errors` among the reasons, the tree must not be left broken: undo your own edits with `edit_file` and say so in the report.

## Curated external idiom annex

Six rules from leonardomso/rust-skills (MIT), pinned to upstream commit
`0e94a9e517cb2539bfd30694f5d785f610c27374` (master as of 2026-11-26; 268 rules,
"current for Rust 1.100 / 2024 edition" per the upstream README). Selected from
categories clippy does not lint — the gap the codified-lint oracle cannot
close. Every entry is intrinsic guidance (P) until verified against the
compiler/clippy oracles: cite the rule, then check the code.

**Refresh trigger:** refresh this annex when the local toolchain's minor
version advances past the pinned Rust version (the workspace is on 1.100.0), or
when upstream changes a pinned rule. Last refreshed 2026-12-04. The pinned
commit is what the links below resolve against; update the pin and the links
together.

- [serde-enum-representation](https://raw.githubusercontent.com/leonardomso/rust-skills/0e94a9e517cb2539bfd30694f5d785f610c27374/rules/serde-enum-representation.md) — choose enum tagging deliberately: externally, internally, adjacently tagged, or untagged.
- [serde-try-from-validate](https://raw.githubusercontent.com/leonardomso/rust-skills/0e94a9e517cb2539bfd30694f5d785f610c27374/rules/serde-try-from-validate.md) — validate while deserializing with `#[serde(try_from = "Raw")]`.
- [mem-drop-order](https://raw.githubusercontent.com/leonardomso/rust-skills/0e94a9e517cb2539bfd30694f5d785f610c27374/rules/mem-drop-order.md) — struct fields drop top-to-bottom, locals in reverse declaration order; control drop order deliberately.
- [unsafe-extern-block](https://raw.githubusercontent.com/leonardomso/rust-skills/0e94a9e517cb2539bfd30694f5d785f610c27374/rules/unsafe-extern-block.md) — Rust 2024: wrap `extern` blocks in `unsafe extern { }` and annotate each item `safe` or `unsafe`.
- [unsafe-no-mangle-unsafe](https://raw.githubusercontent.com/leonardomso/rust-skills/0e94a9e517cb2539bfd30694f5d785f610c27374/rules/unsafe-no-mangle-unsafe.md) — Rust 2024: `#[unsafe(no_mangle)]`, `#[unsafe(export_name = "...")]`, `#[unsafe(link_section = "...")]` — not the bare attribute forms.
- [async-cancel-safety](https://raw.githubusercontent.com/leonardomso/rust-skills/0e94a9e517cb2539bfd30694f5d785f610c27374/rules/async-cancel-safety.md) — futures used in `tokio::select!` branches must be cancellation-safe.

Do not enable `clippy::pedantic` wholesale as a gate. On `hkask-types`
(2026-12-04) it produced 623 warnings, dominated by `doc_markdown` (296) and
`must_use_candidate` (200). Prefer a small named lint set with a baseline
ratchet; treat `pedantic` as an audit signal, not a merge gate.

## Reference models — Rust guides retrieval

`zk-ref-open` carries the published Rust sources behind this skill's guidance.
The exact entity refs below were re-resolved through
`curator_federated_search` on 2026-12-14; the returned corpus rows carry run
`afb8e27ef86cc900d7c50cb9421ffb04614b3db782772f5667aa28fdd95458e2`:

- Microsoft Pragmatic Rust Guidelines (MIT) —
  `corpus:zk-ref-open::fine:utf8-6d6963726f736f66742d727573742d67756964656c696e65732e68746d6c:1`.
- Google Rust Style Guide (CC BY 3.0) —
  `corpus:zk-ref-open::fine:utf8-676f6f676c652d727573742d7374796c652d67756964652e68746d6c:0`.
- Rust Design Patterns (MPL-2.0) —
  `corpus:zk-ref-open::fine:utf8-727573742d64657369676e2d7061747465726e732e706466:34`.
- Effective Rust (David Drysdale) — operator-owned definitional commentary,
  `corpus:zk-ref-open::fine:utf8-6566666563746976652d727573742d636f6d6d656e746172792e6d64:2`.
  The origin text is **not** shipped: the online edition's CC BY-NC-ND 4.0 label
  could not be verified beyond © 2024 Galloglass Consulting Limited, so the
  corpus carries the project's own-words commentary with its `Reference model
  origin` and `Stands in for` header. Cite the commentary, never the origin
  work as if its text were in the corpus.

Entity-ref suffixes are chunk positions, not stable document identifiers:
a rebuild may move them. If a cited suffix is absent, retrieve the named
title and record the new exact ref; a semantic-search miss is not evidence
of fabrication.

Retrieve these through `curator_federated_search`; do not substitute
BeautifulRust's secondary digests for the originals.

## Framework annex: GPUI

`references/gpui.md` is the framework-exception annex for GPUI work. It records
(a) GPUI conventions that general Rust advice must leave alone and (b) GPUI bug
classes that compile cleanly. Read it when the crate depends on `gpui`. Every
entry cites the workspace GPUI source or a local test against the workspace
GPUI version recorded in the file; unverified entries are omitted, not guessed.
`gpui-bench` owns benchmarking; this annex owns idiom and correctness only.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `idiomatic-rust-inquiry.j2` | Assess the design problem against the eight principles, starting from the measured diagnostics. Returns invariants, invalid states, the ownership graph, the error domain, principle violations and improvement targets; each compiler-confirmed entry cites its diagnostic codes. Severity/impact/effort labels are intentionally absent — IR-2 adjudicates convergence and prioritization is the operator's. |
| `idiomatic-rust-design.j2` | Propose type-driven solutions with code examples, informed by the `get_code_actions` output. Returns the design, its rationale, ecosystem references, the code actions used, and the API-guideline rows with a `status`. |
| `idiomatic-rust-challenge.j2` | Adversarial review of the proposal against what the compiler, clippy, `find_references` and Miri measured on it. Returns gaps, edge cases, challenged assumptions, connections and refinement directives; each compiler-confirmed finding cites its diagnostic codes. |

Render with `render_template`. For each copyable context shape below, write the
JSON object document to a UTF-8 file and pass that file's path as `context_path`
(the contexts carry code and tool output, too large to inline); do not pass the
object itself as `context`. When using `context` instead, pass the complete JSON
text string encoding the same object. Variable names come from each template's
`[inference]` contract:

`idiomatic-rust/idiomatic-rust-inquiry`:
```json
{ "design_problem": "<the problem>", "existing_code": "<the code under design>", "design_constraints": {}, "compiler_facts": { "<the whole facts.json>": "" }, "iteration_focus": "" }
```

`idiomatic-rust/idiomatic-rust-design`:
```json
{ "design_problem": "<the problem>", "existing_code": "<the code under design>", "assessment": { "<the whole inquiry output>": "" }, "code_actions": ["<each get_code_actions output, as returned>"], "iteration_focus": "" }
```

`idiomatic-rust/idiomatic-rust-challenge`:
```json
{ "design_problem": "<the problem>", "design_proposal": { "<the whole design output>": "" }, "assessment": { "<the whole inquiry output>": "" }, "design_constraints": {}, "compiler_facts": { "<the whole facts.json>": "" }, "reference_results": ["<each find_references output, as returned>"] }
```

`code_actions` and `reference_results` are `[]` only when the tool was not run.

## Regression case

The tests evaluate the forms and the filter authored in this file, and render
the templates:

- `bash kask/scripts/check-skill-lisp-forms.sh` — `IR-1` and `IR-2` through the `lisp-receipts` blocks beside the forms (the receipts carry the cases, the SKILL.md owns them, per the 2026-09-30 ruling): a passing inquiry, an uncited diagnostic code, no invariants, no baseline; a converged proposal, each `continue` reason alone, a finding citing an unmeasured code, an empty citation list, the third-iteration stop, the iteration-four stop, an uncompiled proposal, a tail oscillation, `unsafe` with and without a Miri result, rustdoc-only pre-existing `unsafe`, opened and justified changed-context review, and introduced `unsafe` beside pre-existing context. Invalid capture status stops before Miri; compiler facts forces the gate build statuses to `not_run`, and the invalid-capture receipts expect `undetermined`.
- `bash kask/scripts/cargo-test-nonzero.sh -p agent --lib idiomatic_rust_` — the **Compiler facts** filter over cargo JSON records (a clean build, lints, a type error, a build that fails with no diagnostic, non-JSON lines mixed in, a lint present in both captures, the experiment-record sequence, the three Miri outcomes), introduced versus pre-existing unsafe counts, capture states, and the three templates in their not-run, clean and reported states.
- `bash kask/scripts/check-rust-skill-examples.sh` — compiles the Rust patterns this skill teaches from `kask/scripts/rust-skill-examples.json` in a temporary crate, and fails if an example's anchor text has drifted out of the skill or templates. The skill's examples are inline fragments, not fenced blocks, so the harness is curated and drift-checked rather than extracted.
- Behavioral eval cases live outside the git tree at `{artifacts_dir}/skills/idiomatic-rust/eval-cases/`; run artifacts and experiment records live under `{artifacts_dir}/experiments/`. They are experiment instruments, not skill-folder content. The first controlled run (experiment `exp_f4bcf33b2326499787c38476a5de3bef`, 18 runs, 2026-12-06) found: no-skill baseline 0.80 selection / 0.70 held-out; current skill 1.00 / 1.00; a revised challenger 1.00 / 0.95 at higher token cost. The challenger was rejected. The library case is a ceiling smoke test; `compile-clean-bugs` and `compile-clean-bugs-2` are the regression cases for the bug-class guidance.

The first three are computation and handoff checks. No test establishes that a
design the gates pass is a good design; the eval case is the outcome check, and
its result is evidence about one task, not proof of general design quality.

## Constraints

- The loop targets inquiry, not design — challenge findings must re-inform the assessment.
- `IR-2` runs after every challenge, never only at the end; `oscillating` and `stop_bound` go to the operator rather than looping.
- The gates read the saved facts and the templates' outputs as returned. Never type a count, a status or a diagnostic code into an env.
- Without the compiler the skill still produces a design, labelled for what it is: `IR-1` returns `ungrounded` and `IR-2` returns `undetermined`, and the report says the design is unverified.
- Without the LSP tools the same applies: stop at preflight with `lsp_tools_unavailable`, leave `code_actions` and `reference_results` empty, and report `unverified`. Never substitute another tool's output.
- Unsafe capture is pathspec-scoped and fail-closed. Introduced lines drive Miri; pre-existing lines drive review only when safety context changed. Age, unchanged text, and a model's say-so are not safety evidence.
- Run artifacts live in the run directory, never in the skill folder.
