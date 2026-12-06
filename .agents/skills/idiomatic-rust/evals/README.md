# idiomatic-rust evals

Behavioral evals for the `idiomatic-rust` skill. These are model runs, not CI
gates: they cost tokens and their result is evidence about one task, not proof
of general design quality. The computation/handoff checks live in the skill's
Regression case.

## Cases

| Case | Purpose | 2026-12-06 baseline |
|---|---|---|
| `library-api-design` | Ceiling smoke test: a validated `RetryPolicy` library type | 8/8 with, 8/8 without — did not discriminate |
| `compile-clean-bugs` | Regression case: refactor a module with planted compile-clean defects | 6/10 with, 6/10 without — shared misses on public `bool` parameters, unchecked arithmetic, and collection-level trait-contract tests |

## Case layout

```
evals/<case>/
├── case.yaml       name, prompt file, expected outcome, grader list
├── prompt.md       the task given to the agent, verbatim
├── files/          input fixtures, when the case needs them
└── graders/
    └── NN-<assertion>.md   one pass/fail assertion per file
```

Each grader file states one assertion. A grader answers `pass` only when the
assertion holds, and cites the evidence (file, type, or snippet) it used.

## With/without protocol

1. Create a run directory
   `~/Documents/zk-data/skills/idiomatic-rust/evals/{date}-{case}/`.
2. **With skill:** in a fresh agent session, invoke `idiomatic-rust` on
   `prompt.md`. Save the produced files and the final answer under
   `<run>/with-skill/`.
3. **Without skill:** in another fresh session, give the same `prompt.md` with
   no skill invocation and no access to the skill text. Save under
   `<run>/without-skill/`.
4. Blind the two outputs (for example `run-1`, `run-2` in shuffled order) and
   have a reviewer who does not know which is which grade every assertion.
   Record one JSON object per run in `<run>/results.jsonl`:
   `{"case": "...", "run": "run-1", "skill": "with|without", "assertion": "NN-...", "pass": true|false, "evidence": "..."}`.
   The `skill` field is filled in after grading, from the key.
5. Report pass counts per assertion, total pass rate, any regression (an
   assertion that passes without the skill and fails with it), and token cost
   when the harness exposes it. One case is a smoke test; do not generalize
   from it.

## Honesty

- Do not record a run that did not happen. A missing run is `not_run`.
- Keep the prompt identical across the pair; the only intended difference is
  skill availability.
- A self-graded, unblinded run is labelled as such and is weaker evidence than
  a blinded one.
