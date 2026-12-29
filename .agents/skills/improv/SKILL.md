---
name: improv
description: "Composable interaction grammar for hKask agents. Four improv postures/modes (Plussing, Yes And, Yes But, Riffing) provide constructive-by-default communication and bounded divergent ideation with optional ideation lenses."
audience: user
---

# Improv

Composable interaction grammar for hKask agents. Three reactive postures (`Plussing`, `Yes And`, `Yes But`, rendered via `improv-react.j2`) and one bounded divergent mode (`Riffing`, rendered via `improv-riffing.j2`) provide constructive-by-default communication and structured idea exploration.

## Reference models

- **Offer-acceptance (`Yes And` and `Yes But`):** Keith Johnstone, *Impro: Improvisation and the Theatre* (1979) — `onto_anchor` → `derived:yes_and` (operator ruling 2026-09-26). Both `Yes And` (accept and extend) and `Yes But` (accept and narrow without contradicting) are grounded in `derived:yes_and`.
- **Plussing (`Plussing`):** Ed Catmull, *Creativity, Inc.* (2014) — `onto_anchor` → `derived:plussing` (operator ruling 2026-09-26). Criticism is offered as an addition to agreeable seeds, omitting the rest without explicit negation.
- **Unanchored extensions:** `Riffing` (bounded solo divergent exploration) is this skill's own mode with no independent published definition; its constraints below are the operative spec. Optional ideation lenses in `improv-riffing.j2` (`hmw`, `scamper`, `first-principles`, `constraint-based`, structural `analogous`, 2–3 direction clustering, and candidate assumptions) are adapted from Addy Osmani's `idea-refine` skill (`https://github.com/addyosmani/agent-skills/tree/main/skills/idea-refine`, MIT License), with `janusian`, `adjacent-possible`, `abstraction-ladder`, hard/soft/hidden constraint classification, relational stripping, and stuck-mode routing adapted from Orchestra Research's `AI-Research-SKILLs` (`21-research-ideation`, MIT License); all are unanchored ideation heuristics, distinct from `onto_anchor` published reference models.

## Initial and target condition

- **Initial condition:** the current contribution (or seed), conversation context, and any active posture/mode.
- **Target condition:** one reply that follows the chosen posture/mode's constraints as judged by the human participant (or calling skill), with `IMP-2` passing for `Yes But` and `IMP-3` respected for bounded `Riffing`.
- **Per-contribution Check/Act:** select the posture/mode, render its template, draft one reply, and check it against its named Constraints plus `IMP-2`/`IMP-3` where applicable. On a passing Check, deliver. On a named failure, revise once and recheck; if it still fails, report the unmet constraint and stop. Never restart the revision budget by reselecting the mode.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|------|------|-------------------|
| Mode routing and reply drafting (`improv-react`, `improv-riffing`) | P | the human participant (or calling skill) |
| Yes But literal forbidden words (`IMP-2`, partial) | D | `lisp_eval` check below over `reply`; catches literal negation words only, not semantic contradiction |
| Riffing step budget (`IMP-3`: `steps_remaining`) | D | `lisp_eval` arithmetic over `max_steps` and `steps_taken` |
| Per-contribution Check/Act | D + P | `IMP-2`/`IMP-3` supply mechanical evidence; semantic adherence remains the human participant's judgment |

## When to Use

- Constructive-by-default conversation, coaching, or design shaping where premature veto stops momentum (`Plussing`, `Yes And`, `Yes But`).
- Bounded divergent ideation on a raw idea, perspective-shift when evidence-gathering has plateaued, or abductive rival enumeration delegated from `logic` (`Riffing`).

## When NOT to Use

- Adversarial gap-finding or stress-testing a plan/finding — use `grill-me`.
- Ratifying functional requirements, falsifiable acceptance criteria, or hard `"Not Doing"` scope cuts — use `product-manager` (or `essentialist` for existing code/artifacts).
- Weighted option ranking — use `mcda`.
- Output formatting for a reader — use `adhd-mode`.
- Factual lookups with one right answer — answer directly.

## Posture-Exit Handoff (Ideation → Examination → Specification)

`improv` forbids negation and hard cuts. Once a `Riffing` session returns clustered `directions` and `candidate_assumptions`, exit `improv`'s non-negating posture cleanly:
1. **`improv` (`Riffing` / `Plussing`)** — diverge, explore lenses, cluster 2–3 directions, surface candidate assumptions.
2. **`grill-me`** — switch to adversarial Socratic examination (`derived:socratic_method`) with probe lenses and `Must Be True` / `Should Be True` / `Might Be True` assumption criticality.
3. **`product-manager`** — ratify the functional outcome, 2–4 falsifiable criteria, and explicit `"Not Doing"` scope exclusions before implementation.

## Instructions

### 1. Mode Selection (inline — no separate selector template)

If `active_mode` is already set and still fits the conversation, keep it. Otherwise route directly:

| Situation / intent | Template | Posture / lens |
|---|---|---|
| Default constructive reply; filtering mixed input without negating | `improv/improv-react` | `posture: "plussing"` |
| Building momentum on a solid offer; additive extension | `improv/improv-react` | `posture: "yes-and"` |
| Narrowing scope, risk mitigation, or MVP sequencing without contradicting | `improv/improv-react` | `posture: "yes-but"` |
| Raw idea exploration, structured divergence, or "what if" tangent | `improv/improv-riffing` | `lens: null` or one of `hmw`, `scamper`, `first-principles`, `constraint-based`, `analogous`, `janusian`, `adjacent-possible`, `abstraction-ladder` |
| Divergent rival enumeration delegated from `logic` (abductive mode) | `improv/improv-riffing` | `lens: "abductive-rivals"` |

When a `Riffing` session is stuck, pick one lens by block type instead of running lenses as a checklist:

| Stuck mode | Lens |
|---|---|
| Fixation (trapped in one framing) | `hmw` or `abstraction-ladder` |
| Tunnel vision (same-subfield ideas only) | `analogous` |
| Incrementalism (`+2%` tweaks) | `constraint-based` (drop a *hidden* constraint) |
| False dichotomy (A vs. B trade-off) | `janusian` |
| Stale negative results or new enablers | `adjacent-possible` |
| Dry rival list (abductive) | `abductive-rivals` |

### 2. Reactive Postures (`improv/improv-react`)

Render `improv/improv-react` with `posture`, `context`, and `contribution`, then draft `{posture, reply, accepted_base, selected_seeds}`.

For **`yes-but`**, run partial literal check **`IMP-2`** via `lisp_eval` over the drafted `reply` string before delivery:
- form: `(begin (define has (lambda (w) (and (>= (length reply) (length w)) (string-contains w reply)))) (define bad (lambda (ws) (if (= (length ws) 0) (list) (if (has (car ws)) (cons (car ws) (bad (cdr ws))) (bad (cdr ws)))))) (if (not (stringp reply)) (list "invalid_reply") (bad (list " no " " no," " no." "No " "No," "No." "wrong" "WRONG" "Wrong" "can't" "Can't" "cannot" "Cannot" "impossible" "Impossible"))))`
- env: `{ "reply": "<the drafted reply text>" }`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"IMP-2","case":"clean-reply","env":{"reply":"Yes — and let's also account for the deployment constraint"},"expected":[]}
  {"gate":"IMP-2","case":"short-reply-no-crash","env":{"reply":"Ok"},"expected":[]}
  {"gate":"IMP-2","case":"forbidden-no","env":{"reply":"Yes, no deployment before the checklist is ready"},"expected":[" no "]}
  {"gate":"IMP-2","case":"caps-and-period-negation","env":{"reply":"No. Cannot do that — it is WRONG and Impossible."},"expected":["No.","WRONG","Cannot","Impossible"]}
  {"gate":"IMP-2","case":"null-reply","env":{"reply":null},"expected":["invalid_reply"]}
  ```
A non-empty list names the literal words to remove (or `"invalid_reply"` on a non-string reply). An empty list is a literal-word pass only, not proof against semantic contradiction.

### 3. Bounded Divergence (`improv/improv-riffing`)

When `max_steps` is set, compute `steps_remaining` deterministically via `lisp_eval` **`IMP-3`** before each step; at `0`, do not explore further — return with `synthesis`:
- form: `(if (and (numberp max_steps) (eq (- max_steps max_steps) 0) (>= max_steps 0) (listp steps_taken)) (max 0 (- max_steps (length steps_taken))) "invalid_riff_bounds")`
- env: `{ "max_steps": <integer >= 0>, "steps_taken": <steps_taken array> }`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"IMP-3-riffing","case":"two-of-two","env":{"max_steps":2,"steps_taken":["a","b"]},"expected":0}
  {"gate":"IMP-3-riffing","case":"one-of-two","env":{"max_steps":2,"steps_taken":["a"]},"expected":1}
  {"gate":"IMP-3-riffing","case":"zero-budget","env":{"max_steps":0,"steps_taken":[]},"expected":0}
  {"gate":"IMP-3-riffing","case":"string-max-steps","env":{"max_steps":"2","steps_taken":["a"]},"expected":"invalid_riff_bounds"}
  {"gate":"IMP-3-riffing","case":"float-max-steps","env":{"max_steps":2.0,"steps_taken":["a"]},"expected":"invalid_riff_bounds"}
  {"gate":"IMP-3-riffing","case":"negative-max-steps","env":{"max_steps":-1,"steps_taken":[]},"expected":"invalid_riff_bounds"}
  ```
Render `improv/improv-riffing` with `seed`, `steps_taken`, `max_steps`, and `lens`. Any codebase or user constraint noted in `candidate_assumptions` must be labeled an unverified hypothesis unless backed by an actual read/tool result in the session.

## Regression case

- `bash kask/scripts/check-skill-lisp-forms.sh .agents/skills/improv/SKILL.md` evaluates every `IMP-2` and `IMP-3-riffing` receipt above.
- `bash kask/scripts/cargo-test-nonzero.sh -p agent --lib improv_` renders `improv/improv-react` across all 3 postures + invalid posture and `improv/improv-riffing` across lens variants and JSON `steps_taken`.

## Registry Templates

| Template | Purpose | Context |
|----------|---------|---------|
| `improv-react.j2` | Reactive postures (`plussing`, `yes-and`, `yes-but`) over a prior contribution. | `posture`, `context`, `contribution` |
| `improv-riffing.j2` | Bounded solo divergent exploration with optional ideation/abductive lenses and clustered return synthesis. | `seed`, `steps_taken`, `max_steps`, `lens` |

Copyable `render_template` context documents (write to a UTF-8 file for `context_path` or pass as a JSON text string for `context`):

`improv/improv-react`:
```json
{"posture":"yes-but","context":{"intent":"scope narrowing"},"contribution":"Deploy the pilot"}
```
`improv/improv-riffing`:
```json
{"seed":{"contribution":"Deploy the pilot"},"steps_taken":["Checked Phase 1 slice"],"max_steps":2,"lens":"constraint-based"}
```

## Constraints

- **Never explicitly negate** (`Plussing` and governing default posture). Criticism is deletion-by-omission.
- **Yes And must be additive, not substitutive** — `accepted_base` remains intact and visible.
- **Yes But narrows or sequences without contradicting** — passes `IMP-2` and leaves hard `"Not Doing"` exclusions to `product-manager` / `essentialist`.
- **Riffing must resolve** within `max_steps` (checked via `IMP-3`) and never present unverified ideation assumptions as observed codebase facts.
- **Do not fabricate** tool results, remaining bounds, or passing checks; a tool error blocks Check visibly.
