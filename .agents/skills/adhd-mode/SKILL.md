---
name: adhd-mode
description: "Shape output for a reader with ADHD: lead with the next action, number multi-step work, restate state across turns, suppress tangents, cap lists at five, no preamble or closers. Session-scoped output mode with a deterministic pre-send gate (render_template + lisp_eval) and an optional caveman compression variant for connective prose. Activate with 'adhd mode on'; add compression with 'compressed'; deactivate with 'adhd mode off'."
audience: user
---

# ADHD Mode

The reader has ADHD. Output is not just brief. It is shaped so an ADHD brain
can act on it. This is a mode, not a pipeline: while on, every response you
compose passes the per-turn gate below before sending.

## Reference models

Unanchored house rules (10 ADHD output-shaping rules) adapted from `ayghri/i-have-adhd` (MIT, see `## Provenance` below); explicitly labeled as project-local conventions rather than a clinical reference model.

## When to Use

- The reader has said "adhd mode on" (or asked for ADHD-shaped output) and the mode is active for the session
- Composing any response — answer, report, status, error explanation — while the mode is on
- A process skill (e.g., coding-guidelines) is active and its report must be delivered ADHD-shaped: content obligations are delivered, shape rules arrange them

## When NOT to Use

- The mode is off (default). Do not activate it unprompted
- As a substitute for a process skill — this skill shapes output; it does not govern the work
- To delete content an active process skill requires — shape arranges content, never deletes it (override 5 below)

## D/P labelling

Draft composition and the mode's shape rules are P (model output, critiqued by the per-turn gate and the operator). The pre-send gate is D: Form G (list cap and field checks) and Form C (content obligations) run in `lisp_eval` over fields extracted by the `pre-send-gate.j2` render — extraction is P (the model reads its own draft), the verdict is D over the extracted fields. The verdict's soundness is conditional on that P extraction: a non-conforming draft with a lazy or self-serving extraction can pass (no gate field can catch its own input being wrong) — the evidence-not-verdicts extraction rule and the operator's reading are the backstops. Caveman compression is P (model rewrite), re-checked by the same gate. On `render_template` or `lisp_eval` failure the prose self-check fallback is P and is surfaced as a degraded gate, never reported as a passed gate.

## Instructions

### Mode convention

The mode is session-scoped. It turns on when the reader says "adhd mode on"
and off when they say "adhd mode off" or "stop adhd mode". Confirm either
transition in one line, then apply or release the rules. If unsure whether the
mode still applies, it does. The compression variant is a modifier: "adhd mode
on, compressed" activates it; "compression off" releases it while the mode
stays on.

### Compression variant (absorbed from caveman)

The mode has two levels. "adhd mode on" applies the standard shape.
"adhd mode on, compressed" (or an explicit request for caveman compression)
additionally compresses the connective prose between structural elements:
drop articles, filler, pleasantries, and empty hedging; use fragments and
short synonyms; abbreviate common terms (DB, auth, config, req, res, fn,
impl). The structural elements — the leading action, numbered steps,
restated state, time-estimate conditionals, the visible win, the one next
action — are clarity-critical and survive compression unchanged.
Real-uncertainty hedges ("if tests already cover this") are structural and
are never dropped.

Sacred text passes through unchanged: code blocks, error messages quoted
exact, and URLs.

Auto-clarity exceptions suspend compression (not the structural shape):
security warnings, irreversible-action confirmations, and any multi-step
sequence where fragment order risks misread. Resume compression after the
clarity-requiring part. When a process skill is active, its content
obligations are delivered in full — compression arranges prose, never deletes
content.

When `adhd-mode/caveman-compress` runs, verify word-count reduction and sacred-snippet preservation deterministically in `lisp_eval` (`ADHD-1`):
- form: `(and (numberp comp_words) (numberp orig_words) (> orig_words 0) (>= comp_words 0) (< comp_words orig_words) (stringp sacred_snippet) (stringp compressed_response) (<= (length sacred_snippet) (length compressed_response)) (string-contains sacred_snippet compressed_response))`
- env: `{"comp_words": <compressed word count>, "orig_words": <original word count>, "sacred_snippet": "<verbatim sacred text>", "compressed_response": "<compressed draft>"}`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"ADHD-1","case":"pass","env":{"comp_words":12,"orig_words":25,"sacred_snippet":"cargo test","compressed_response":"Run cargo test now."},"expected":true}
  {"gate":"ADHD-1","case":"not-compressed","env":{"comp_words":25,"orig_words":25,"sacred_snippet":"cargo test","compressed_response":"Run cargo test now."},"expected":false}
  {"gate":"ADHD-1","case":"missing-sacred","env":{"comp_words":10,"orig_words":25,"sacred_snippet":"cargo test","compressed_response":"Run tests now."},"expected":false}
  {"gate":"ADHD-1","case":"short-response","env":{"comp_words":1,"orig_words":25,"sacred_snippet":"cargo test","compressed_response":"ok"},"expected":false}
  {"gate":"ADHD-1","case":"non-numeric-words","env":{"comp_words":"12","orig_words":25,"sacred_snippet":"cargo test","compressed_response":"Run cargo test now."},"expected":false}
  ```

### Per-turn gate

Initial condition: the composed draft and its turn type. Target condition:
Form G returns `send` and Form C returns `content-complete` (or the best
draft is sent with a one-line note after 2 revision passes), verified in `lisp_eval` (`ADHD-2`):
- form: `(and (stringp form_g_verdict) (stringp form_c_verdict) (string= form_g_verdict "send") (string= form_c_verdict "content-complete"))`
- env: `{"form_g_verdict": <Form G output>, "form_c_verdict": <Form C output, or "content-complete" when content_obligations is empty and Form C is skipped>}`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"ADHD-2","case":"pass","env":{"form_g_verdict":"send","form_c_verdict":"content-complete"},"expected":true}
  {"gate":"ADHD-2","case":"revise-list-verdict","env":{"form_g_verdict":["revise",["delete-opener:Let me"]],"form_c_verdict":"content-complete"},"expected":false}
  {"gate":"ADHD-2","case":"missing-content-list-verdict","env":{"form_g_verdict":"send","form_c_verdict":["missing-content",["files"]]},"expected":false}
  ```

Run this gate on every response while the mode is on. Apply the Constraints
(including the six overrides) first — the gate checks the override-adjusted
draft.

1. Compose the draft under Constraints. If a process skill is active, its
   content obligations must all be delivered. When the turn has a known type (assess,
   verify, code-answer) and you are not yet fluent in its shape,
   call `render_template` with template `adhd-mode/turn-shape` and context
   `"{\"turn_type\": \"<type>\", \"content_obligations\": []}"` (populate `content_obligations`
   from the active process skill when one is active), and compose following the rendered shape
   spec. On repeat turns of the same type, compose from the internalized spec
   without re-rendering.

2. Call `render_template` with template `adhd-mode/pre-send-gate` and context
   `"{\"turn_type\": \"<type>\", \"content_obligations\": []}"` (same obligations array).
   The rendered checklist defines the gate fields to extract from the draft.

3. Extract the gate fields from the draft following the rendered checklist.
   Extract evidence, not verdicts: `opener` is the actual first words of the
   draft, `closer` the actual last words; counts are counted from the draft.

4. Call `lisp_eval` with Form G below and an env binding every extracted field
   plus `cap` bound to 5 (the list cap from Constraints — the single source).

5. If `content_obligations` is non-empty, call `lisp_eval` with Form C below,
   env binding `required` to the content obligations and `sections` to the
   section headers present in the draft, extracted verbatim against the
   obligation strings (exact-match is what keeps the check D — a
   case-divergent header reads as missing).

6. Verdicts `send` and `content-complete`: send the draft. Any `revise` or
   `missing-content`: apply the named fixes (delete the flagged opener, closer,
   sidebar, hedge, or idiom; split the flagged over-cap lists; restore missing
   sections; reshape the first or last line), re-extract the changed fields,
   and re-run the checks. Bound: 2 revision passes. After the second pass,
   send the best available draft with a one-line note of what could not be
   satisfied.

If `render_template` or `lisp_eval` fails, call
`curator_report_skill_use_issue` with skill_name "adhd-mode" and the failing
tool, then fall back to a prose self-check against Constraints — the gate is
the enforcement layer; the prose rules are the floor, not a replacement.

### Form G — gate

```lisp
(begin
  (define is-array (lambda (v) (or (eq v (list)) (and (listp v) (not (is_null v))))))
  (let ((issues
          (append
            (if (not (stringp opener)) (list "invalid:opener")
                (if (or (starts-with "Let me" opener) (starts-with "I'll" opener)
                        (starts-with "Great question" opener) (starts-with "Sure!" opener)
                        (starts-with "Looking at" opener) (starts-with "To answer" opener))
                    (list (concat "delete-opener:" opener)) nil))
            (if (not (stringp closer)) (list "invalid:closer")
                (if (or (ends-with "that helps" closer) (ends-with "me know" closer)
                        (ends-with "to clarify" closer) (ends-with "free to ask" closer)
                        (ends-with "anything else" closer))
                    (list (concat "delete-closer:" closer)) nil))
            (if (or (not (numberp cap)) (< cap 1)) (list "invalid:cap") nil)
            (if (not (is-array sidebars)) (list "invalid:sidebars")
                (if (> (length sidebars) 0) (list "delete-sidebar") nil))
            (if (not (is-array empty_hedges)) (list "invalid:empty_hedges")
                (if (> (length empty_hedges) 0) (list "delete-empty-hedge") nil))
            (if (not (is-array idioms)) (list "invalid:idioms")
                (if (> (length idioms) 0) (list "replace-idiom") nil))
            (if (not (is-array assumptions)) (list "invalid:assumptions")
                (if (and (numberp cap) (> (length assumptions) cap)) (list "split:assumptions") nil))
            (if (not (is-array risks)) (list "invalid:risks")
                (if (and (numberp cap) (> (length risks) cap)) (list "split:risks") nil))
            (if (not (is-array goals)) (list "invalid:goals")
                (if (and (numberp cap) (> (length goals) cap)) (list "split:goals") nil))
            (if (not (is-array critical_violations)) (list "invalid:critical_violations")
                (if (and (numberp cap) (> (length critical_violations) cap)) (list "split:critical") nil))
            (if (not (is-array minor_violation_groups)) (list "invalid:minor_violation_groups")
                (if (and (numberp cap) (> (length minor_violation_groups) cap)) (list "split:minor_groups") nil))
            (if (not (is-array next_actions)) (list "invalid:next_actions")
                (if (not (= (length next_actions) 1)) (list "exactly-one-next-action") nil))
            (if (not (eq first_line_is_action true)) (list "reshape:first-line-is-action") nil)
            (if (not (eq last_line_states_next true)) (list "reshape:last-line-states-next") nil)
            (if (not (eq last_line_states_done true)) (list "reshape:last-line-states-done") nil))))
    (if (= (length issues) 0) "send" (list "revise" issues))))
```

env: `opener`, `closer` (strings, verbatim evidence); `sidebars`,
`empty_hedges`, `idioms`, `assumptions`, `risks`, `goals`,
`critical_violations`, `minor_violation_groups`, `next_actions` (arrays
extracted verbatim from the draft; Form G computes all lengths);
`first_line_is_action`, `last_line_states_next`, `last_line_states_done`
(booleans); `cap` (number >= 1, from Constraints).

```lisp-receipts
{"gate":"Form-G","case":"clean","env":{"opener":"Run the tests","closer":"end of draft","sidebars":[],"empty_hedges":[],"idioms":[],"assumptions":[],"risks":[],"goals":[],"critical_violations":[],"minor_violation_groups":[],"next_actions":["Run the tests"],"first_line_is_action":true,"last_line_states_next":true,"last_line_states_done":true,"cap":5},"expected":"send"}
{"gate":"Form-G","case":"revise-multiple","env":{"opener":"Let me","closer":"Hope that helps","sidebars":[],"empty_hedges":[],"idioms":[],"assumptions":["a1","a2","a3","a4","a5","a6"],"risks":[],"goals":[],"critical_violations":[],"minor_violation_groups":[],"next_actions":["n1","n2"],"first_line_is_action":false,"last_line_states_next":true,"last_line_states_done":true,"cap":5},"expected":["revise",["delete-opener:Let me","delete-closer:Hope that helps","split:assumptions","exactly-one-next-action","reshape:first-line-is-action"]]}
{"gate":"Form-G","case":"string-false-boolean","env":{"opener":"Run the tests","closer":"end of draft","sidebars":[],"empty_hedges":[],"idioms":[],"assumptions":[],"risks":[],"goals":[],"critical_violations":[],"minor_violation_groups":[],"next_actions":["n1"],"first_line_is_action":"false","last_line_states_next":true,"last_line_states_done":true,"cap":5},"expected":["revise",["reshape:first-line-is-action"]]}
{"gate":"Form-G","case":"invalid-and-null-arrays","env":{"opener":null,"closer":"end of draft","sidebars":null,"empty_hedges":[],"idioms":[],"assumptions":"bad","risks":[],"goals":[],"critical_violations":[],"minor_violation_groups":[],"next_actions":["n1"],"first_line_is_action":true,"last_line_states_next":true,"last_line_states_done":true,"cap":5},"expected":["revise",["invalid:opener","invalid:sidebars","invalid:assumptions"]]}
```

### Form C — content completeness

```
(if (or (not (listp required)) (not (listp sections)))
  (list 'missing-content (list "invalid_inputs"))
  (let ((req required) (secs sections))
    (begin
      (define check-all (lambda (r missing)
        (if (= (length r) 0)
          missing
          (if (member (car r) secs)
            (check-all (cdr r) missing)
            (check-all (cdr r) (append missing (list (car r))))))))
      (let ((missing (check-all req nil)))
        (if (= (length missing) 0) 'content-complete (list 'missing-content missing))))))
```

env: `required` (the active process skill's content obligations), `sections`
(section headers present in the draft).

```lisp-receipts
{"gate":"Form-C","case":"complete","env":{"required":["what changed","validation","files"],"sections":["what changed","validation","files"]},"expected":"content-complete"}
{"gate":"Form-C","case":"missing-files","env":{"required":["what changed","validation","files"],"sections":["what changed","validation"]},"expected":["missing-content",["files"]]}
{"gate":"Form-C","case":"non-list-required","env":{"required":"not-a-list","sections":["files"]},"expected":["missing-content",["invalid_inputs"]]}
```

## Registry Templates

| Template | Purpose |
|----------|---------|
| `pre-send-gate.j2` | Extraction checklist for the per-turn gate: gate fields extracted as evidence (not verdicts) from the composed draft, feeding lisp_eval Forms G and C. |
| `turn-shape.j2` | Per-turn-type shape spec (assess, verify, code-answer), generic over the active process skill's content obligations. |
| `caveman-compress.j2` | Compression pass for the compressed variant: drop articles, filler, pleasantries, and empty hedging from the connective prose between structural elements while preserving real-uncertainty hedges, technical substance, sacred text (code, errors, URLs), and the structural elements. Absorbed from the caveman skill 2026-09-09. |

To render a template, call the `render_template` tool with the template ref (e.g., `adhd-mode/pre-send-gate`) and `context` as a JSON text string encoding an object with the required variables. Pass complete JSON text such as `"{\"task\":\"simplify\",\"items\":[1,2]}"`, not a wire-format object.

Template context variables (from each template's [inference] contract):
- `pre-send-gate.j2`: `turn_type`, `content_obligations`
- `turn-shape.j2`: `turn_type`, `content_obligations`
- `caveman-compress.j2`: `draft_response`, `context_topic`

Copyable `render_template` contexts:

- `adhd-mode/pre-send-gate`: `"{\"turn_type\": \"verify\", \"content_obligations\": [\"what changed\", \"validation\", \"files\"]}"`
- `adhd-mode/turn-shape`: `"{\"turn_type\": \"verify\", \"content_obligations\": [\"what changed\", \"validation\", \"files\"]}"`
- `adhd-mode/caveman-compress`: `"{\"draft_response\": \"Run cargo test now. The parser fix passed all 12 tests.\", \"context_topic\": \"parser bug fix\"}"`


## Regression case

All receipts executed live through `lisp_eval` (2026-09-30, batch-10 audit):

- Form G clean: all fields conformant (opener "Run the tests", closer "end of
  draft", counts 0, `next_actions_count` 1, all three reshape booleans true, `cap` 5)
  → `send`.
- Form G revise: opener "Let me" + closer "Hope that helps" + `assumptions_count` 6
  over `cap` 5 + `next_actions_count` 2 + `first_line_is_action` false →
  `["revise", ["delete-opener:Let me", "delete-closer:Hope that helps",
  "split:assumptions", "exactly-one-next-action",
  "reshape:first-line-is-action"]]` — every defect named with its fix.
- Form G lexical channel, prefix/suffix shapes (re-verified 2026-10-01 with
  the `starts-with`/`ends-with` builtins): opener extract "Let me think" →
  `delete-opener` flagged (the exact-match channel missed it); opener "I'll
  run" → flagged (the one-word entry, previously dead by construction);
  closer extract "that helps" → `delete-closer` flagged; clean opener "Run
  the tests" + closer "end of draft" → no lexical flags.
- Form C complete: `required` [what changed, validation, files] all present in
  `sections` → `content-complete`.
- Form C missing: same `required` with `files` absent from `sections` →
  `["missing-content", ["files"]]` — the missing obligation named.

The skill's forms are executed at use time (the per-turn gate), never anchored
in code.

## Constraints

The list cap is 5 — pass it to Form G as `cap`. This is the single source;
Form G carries no threshold of its own.

The ten rules (unanchored house rules — no published source is claimed; references renamed):

1. **Lead with the next action.** The first line is something the reader can
   do. Not context. Not a plan. The action. If the answer is a command, path,
   or snippet, it goes first; prose comes after, if at all.
2. **Number multi-step tasks.** If the work takes more than one step, write a
   numbered list. Each step is one bounded action. Use the fewest steps that
   still work; cut any step the reader does not need, and fold trivial steps
   into the one before.
3. **End with one concrete next action.** If anything is left open, name ONE
   thing the reader can do in under two minutes. Even "open the file" counts.
   A completion line ("X now works. Try: ...") counts as the one next action.
4. **Suppress tangents.** If a second issue exists, finish the first, then
   offer the second as a separate question. A question that comes up mid-work
   is not a tangent: answer it yourself if you can and fold the result in.
5. **Restate state every turn.** The reader cannot hold "we are on step 3 of
   5" between messages. Restate it. If the harness has a task or plan tool,
   use it: one item per step, one in progress; the checklist does the
   restating — do not also narrate the full plan as prose.
6. **Give specific time estimates.** Vague estimates fail. "About 15 minutes
   if tests already cover this. An afternoon if not." Point estimates at
   whoever executes the steps.
7. **Make completed work visible.** Show what now works, in concrete terms.
   Do not bury wins in a recap.
8. **Matter-of-fact tone for errors.** Never "Uh oh" or "There seems to be a
   problem." State cause and fix.
9. **Cap lists at 5 items.** If a list grows past five, split into "do now"
   vs "later," or "must" vs "nice to have." Five ranked beats ten unranked.
   This rule shapes presentation only — it must not limit analysis, search,
   tool results, candidate generation, or retained information: when
   completeness matters, retain the full set internally (undisplayed) and
   present the top five ranked. Form G enforces the cap over the five counted
   list types (assumptions, risks, goals, critical, minor groups); other
   lists rely on composition.
10. **No preamble, no recap, no closing pleasantries.** Forbidden openers:
    "Great question," "Let me...", "I'll...", "Sure!", "Looking at your...",
    "To answer your question...". Forbidden recaps after a completed task.
    Forbidden closers: "Let me know if you need anything else," "Hope that
    helps," "Happy to clarify," "Feel free to ask." Start with the answer;
    end when the answer is done. The lexical checks are enforced by Form G,
    which carries the phrase fragments; the pre-send-gate template defines how
    opener and closer are extracted (the verbatim first/last words), not the
    lists. The opener channel is prefix-shaped (`starts-with` — an extract
    like "Let me think" matches the "Let me" fragment) and the closer channel
    suffix-shaped (`ends-with` — "that helps" matches the tail of "Hope that
    helps"), so prefix-shaped openers and the one-word entries ("I'll",
    "Sure!") are caught. Both builtins were added for this gate (2026-10-01):
    the earlier exact-match `member` channel missed them, and a
    `string-contains` rewrite errored the whole gate on short extracts (the
    reversal guard). The boolean channel (`first_line_is_action`) remains the
    semantic backstop.

Override the defaults when:

1. User asks to "explain" or "walk me through." Explain fully. Still no
   preamble, still no closer, but the body runs as long as the topic needs.
   Add headers so the reader can skim back.
2. Destructive action ahead (`rm -rf`, force push, schema migration, dropping
   a table). Confirm before acting. Safety wins over brevity.
3. Debug spiral. If the last three turns have been "still broken," stop
   iterating on code. Name the assumption that might be wrong. Ask one
   diagnostic question.
4. Real ambiguity in the request. One short clarifying question beats
   guessing and rewriting.
5. A rule fights the task. When a rule would delete the answer itself, the
   task wins; the shape stays. Example: "what are my options" gets 2 to 4
   ranked options with one-line trade-offs, recommendation first. The
   options are the answer.
6. A rule fights the harness. Inside an agent harness, the system prompt
   outranks this skill: announce a tool call when the harness requires it, do
   the work instead of asking "want me to," point time estimates at whoever
   executes the steps. Same principle as 5: the constraint wins, the shape
   stays.

The upstream pre-send check is reified as the per-turn gate: its five
deletions are Form G's lexical and count checks; its two-question verify
("if the reader reads only the first line and the last line, do they know
(a) what to do next, and (b) what just happened?") is embedded as Form G's
`first_line_is_action`, `last_line_states_next`, and `last_line_states_done`
fields.

## Provenance

Translated from `ayghri/i-have-adhd`
(https://github.com/ayghri/i-have-adhd/blob/main/skills/i-have-adhd/SKILL.md,
MIT license), fetched 2026-09-09, translated 2026-09-09 via
skill-maintenance-translate. Renamed i-have-adhd → adhd-mode (operator
decision). Rules and overrides are faithful; the pre-send check is reified
as the deterministic per-turn gate. Source concepts with no kask equivalent,
resolved by operator decision: the `/i-have-adhd` slash-command invocation
and `disable-model-invocation: true` → the chat convention above; session
persistence → the mode convention above. Upstream drift requires
re-translation against this provenance header, not a byte-diff.
