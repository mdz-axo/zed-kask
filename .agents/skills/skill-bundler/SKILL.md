---
name: skill-bundler
description: "Merge peer-level skill outputs into a grounded unified report, with a bounded correction if the merged report fails its target condition."
audience: platform
---

# Skill Bundler

Given peer-level skills' outputs on the same task, merge them into one report. The invoking agent obtains the outputs; `skill` retrieves instructions but does not execute a skill. This skill handles only the merge, not dispatch or composition. A satisfied merge closes after one pass; a measured gap allows one correction of the merge, never a rerun of the peer skills.

## When to Use

- You have run 3+ peer-level skills concurrently on the same task and need their outputs merged into one coherent report.
- You need per-skill summaries, cross-skill insights (what the combination reveals that no single skill did), explicit conflicts between skills' conclusions, and prioritized recommendations.
- You do NOT need skill composition, ordering resolution, or ontology anchoring — the bundler merges; it does not compose.

## When NOT to Use

- Composing or ordering skills — the bundler merges; it does not compose (its own constraint). Sequential skills with dependencies must run in order directly.
- A single skill's output — there is nothing to merge.
- Open-ended convergence or re-execution of peer skills — the bundler corrects its merge at most once.

## Instructions

### bundler-merge — bounded PDCA

1. **Plan (initial → target).** Record the initial condition: requested task, ordered `skill_names`, the corresponding `skill_outputs`, and explicit error states. Target condition: exactly one attributable summary for every named skill (including errors), no unsupported findings, and cross-skill insights and recommendations referencing only successful inputs. An absent output is not an errored output. Before rendering, call `lisp_eval` to verify non-empty paired inputs:
   - form: `(begin (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x)))))) (and (is-array skill_names) (is-array skill_outputs) (> (length skill_names) 0) (= (length skill_names) (length skill_outputs))))`
   - env: `{"skill_names": <array of skill names>, "skill_outputs": <paired array of skill outputs>}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"step-1-pairing","case":"matched","env":{"skill_names":["a","b"],"skill_outputs":[{},{}]},"expected":true}
     {"gate":"step-1-pairing","case":"missing-output","env":{"skill_names":["a","b"],"skill_outputs":[{}]},"expected":false}
     {"gate":"step-1-pairing","case":"null-fails-closed","env":{"skill_names":null,"skill_outputs":null},"expected":false}
     {"gate":"step-1-pairing","case":"empty-fails-closed","env":{"skill_names":[],"skill_outputs":[]},"expected":false}
     ```
   If false, stop and request the missing output or correct the input pairing; never synthesize a missing result.
2. **Do.** Render `skill-bundler/bundler-merge` using the paired inputs. For each skill, write 2-3 sentences capturing its key findings, verdict, or recommendations. Label each with the skill name. Every skill gets a summary, even if it errored.
3. **Do.** Identify points where successful outputs complement, contradict, or build on each other. Only include insights that require looking at 2+ successful skills together. Surface contradictory conclusions explicitly. Prioritize actionable recommendations and cite which successful skill(s) informed them. Write one cohesive report rather than stapling outputs together.
4. **Check.** Compare the produced report with the original pairs. Call `lisp_eval` on the ordered skill names and extracted report summary names:
   - form: `(begin (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x)))))) (define same-names (lambda (a b) (if (= (length a) 0) (= (length b) 0) (if (= (length b) 0) false (and (stringp (car a)) (stringp (car b)) (string= (car a) (car b)) (same-names (cdr a) (cdr b))))))) (and (is-array skill_names) (is-array summary_names) (> (length skill_names) 0) (same-names skill_names summary_names) (eq unsupported_names (list))))`
   - env: `{"skill_names": <ordered skill names>, "summary_names": <extracted report summary names>, "unsupported_names": <array of unsupported finding labels>}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"step-4-name-order","case":"green","env":{"skill_names":["a","b"],"summary_names":["a","b"],"unsupported_names":[]},"expected":true}
     {"gate":"step-4-name-order","case":"unsupported-finding","env":{"skill_names":["a","b"],"summary_names":["a","b"],"unsupported_names":["fabricated-finding"]},"expected":false}
     {"gate":"step-4-name-order","case":"null-unsupported-fails-closed","env":{"skill_names":["a","b"],"summary_names":["a","b"],"unsupported_names":null},"expected":false}
     {"gate":"step-4-name-order","case":"empty-names-fails-closed","env":{"skill_names":[],"summary_names":[],"unsupported_names":[]},"expected":false}
     ```
   Also verify in `lisp_eval` (`SB-1`) over the raw `bundler-merge` arrays and `wc -w` word count that no `cross_skill_insights` entry cites fewer than 2 skills, zero `errored_skills` appear in `cross_skill_insights` or `recommendations`, and the merged report stays under 2000 words:
   - form: `(begin (define is-array (lambda (v) (or (eq v (list)) (and (listp v) (not (is_null v)))))) (define any-in (lambda (xs ys) (if (is_null xs) false (if (member (car xs) ys) true (any-in (cdr xs) ys))))) (define single-count (lambda (xs) (if (is_null xs) 0 (+ (if (and (listp (car xs)) (is-array (assoc "skills" (car xs))) (>= (length (assoc "skills" (car xs))) 2)) 0 1) (single-count (cdr xs)))))) (define errored-in (lambda (xs errs) (if (is_null xs) 0 (+ (if (and (listp (car xs)) (is-array (assoc "skills" (car xs))) (any-in (assoc "skills" (car xs)) errs)) 1 0) (errored-in (cdr xs) errs))))) (and (is-array cross_skill_insights) (is-array recommendations) (is-array errored_skills) (numberp word_count) (= (single-count cross_skill_insights) 0) (= (errored-in cross_skill_insights errored_skills) 0) (= (errored-in recommendations errored_skills) 0) (>= word_count 0) (<= word_count 2000)))`
   - env: `{"cross_skill_insights": [{"skills": ["<skill-a>", "<skill-b>"]}], "recommendations": [{"skills": ["<skill-a>"]}], "errored_skills": ["<errored-skill>"], "word_count": <int from wc -w>}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"SB-1","case":"pass","env":{"cross_skill_insights":[{"skills":["a","b"]}],"recommendations":[{"skills":["a"]}],"errored_skills":["c"],"word_count":850},"expected":true}
     {"gate":"SB-1","case":"single-skill-insight-fails","env":{"cross_skill_insights":[{"skills":["a"]}],"recommendations":[],"errored_skills":[],"word_count":850},"expected":false}
     {"gate":"SB-1","case":"errored-skill-in-recommendation-fails","env":{"cross_skill_insights":[{"skills":["a","b"]}],"recommendations":[{"skills":["c"]}],"errored_skills":["c"],"word_count":850},"expected":false}
     {"gate":"SB-1","case":"over-word-limit","env":{"cross_skill_insights":[],"recommendations":[],"errored_skills":[],"word_count":2001},"expected":false}
     {"gate":"SB-1","case":"negative-words","env":{"cross_skill_insights":[],"recommendations":[],"errored_skills":[],"word_count":-5},"expected":false}
     {"gate":"SB-1","case":"null-insights-fails-closed","env":{"cross_skill_insights":null,"recommendations":[],"errored_skills":[],"word_count":500},"expected":false}
     ```
   Inspect every substantive finding against its source output and mark unsupported findings as gaps; names and counts cannot prove semantic grounding. Check that error entries remain identified and do not contribute findings.
5. **Act.** If every check passes, return the report after this one pass. If a merge-only gap remains, revise the report once using the named gap and recheck against the *same* inputs. If it still fails, stop with the report marked incomplete and the remaining gaps; never invent input data or re-run peer skills to make the merge look complete.

### Step types and reference model (D/P labelling)

| Step | Type | Oracle / critique |
|------|------|-------------------|
| 1 Pairing check, 4 name/order check | D | the `lisp_eval` forms (live-verified at use time) |
| 2–3 Summaries, cross-skill insights | P | step 4's per-finding source inspection; the operator |
| 4 Name/order check + per-finding source inspection | D + P | the name/order form is D (live-executed); each finding's grounding in its source output is P, critiqued by the operator |
| 5 One correction | P | the same step-4 checks against the same inputs |

Reference model: Dietterich, "Ensemble Methods in Machine Learning" (LNCS 1857, 2000, `doi:10.1007/3-540-45014-9_1` → `onto_anchor` `cso:ensemble_learning`): combining independent peer evaluators surfaces complementary coverage and explicit disagreement, provided failed/errored members are isolated from the synthesis and every claim is verified against its member source output.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `bundler-merge.j2` | Merge the outputs of N concurrently-executed skills into a single cohesive report with per-skill summaries, cross-skill insights, conflict surfacing, and prioritized recommendations. |

To render a template, call the `render_template` tool with the template ref (e.g., `skill-bundler/bundler-merge`) and `context` as a JSON text string encoding an object with the required variables. Pass complete JSON text such as `"{\"task\":\"simplify\",\"items\":[1,2]}"`, not a wire-format object.

Template context variables (from the template's [inference] contract):
- `bundler-merge.j2`: `skill_names`, `task`, `skill_outputs`

Copyable `render_template` context:

- `skill-bundler/bundler-merge`: `"{\"skill_names\": [\"code-review\", \"security-audit\", \"deep-module\"], \"task\": \"Audit parser crate\", \"skill_outputs\": [{\"skill\": \"code-review\", \"status\": \"ok\", \"summary\": \"No spec drift\"}, {\"skill\": \"security-audit\", \"status\": \"ok\", \"summary\": \"No untrusted input issues\"}, {\"skill\": \"deep-module\", \"status\": \"ok\", \"summary\": \"Depth score 120 (Deep)\"}]}"`

## Regression case

All receipts executed live through `lisp_eval` (2026-10-01, batch-12 audit):

- Pairing check, matched: two names, two outputs → `true`.
- Pairing check, missing output: two names, one output → `false` — stop and
  request the missing output; never synthesize a missing result.
- Name/order check, green: summary names identical to skill names in order,
  no unsupported findings → `true`.
- Name/order check, unsupported finding: same names but
  `unsupported_names: ["fabricated-finding"]` → `false` — names and counts
  cannot prove semantic grounding; the per-finding source inspection is the
  real check.

The skill's forms are executed at use time, never anchored in code.

## Constraints

- The local PDCA corrects the merged report at most once; it does not rerun peer skills or optimize the skill itself. Outcome evaluation and any skill change belong to the operator's gemba walk.
- Do not invent findings that no skill produced.
- Do not omit a skill from the summaries — every skill gets a summary, even if it errored.
- The merged report must reference each skill by name at least once.
- Keep the merged report under 2000 words.
