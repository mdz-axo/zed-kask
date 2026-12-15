---
name: prompt-enhance
description: "General-purpose prompt enhancement for the zed-kask platform. Typed routing over a 7-type prompt taxonomy with a 3-tier effort knob. Use when enhancing prompts for skill templates, agent system prompts, or chat REPL prompts."
audience: user
---

# Prompt Enhance

Classifies a prompt against a 7-type local routing taxonomy (mapped onto Liu et al.'s four aspects, *Frontiers of Computer Science* 20(3), 2003601, 2026, doi:10.1007/s11704-025-50058-z), rewrites it with an inline audit, verifies at `medium`/`high` via a decoupled `grill-me` critic (`spawn_agent`), and delivers the result directly.

## Initial and target condition

- **Initial condition:** the user's original prompt, intended use, effort tier (`low`|`medium`|`high`), output format (`inline`|`file`|`both`), and `unfold_mode`. Missing user intent is a clarifying question (`clarify_first`), never invented scope.
- **Target condition:** a self-contained enhanced prompt preserving user intent, resolving all `Prohibition`-tier defects, marking proposed checks **not run** unless executed, and delivering with an honest verdict (`pass` at `medium`/`high` via decoupled critic + `PE-State`; `skipped` at `low`). File output (`file`/`both`) counts only after a successful `write_file`.
- **Delivery guarantee (operator ruling 2026-10-30):** every invocation terminates by delivering an enhanced prompt. A `pass` delivers with its verdict; a `fail`, exhausted, pending, or blocked verify delivers the last rewrite with that state honestly labeled. On interruption, the next turn's first action is delivering the last rewrite with its verify state labeled. The one explicit exception is `clarify_first`: when critical intent is missing or untestable, the delivery is the discriminating `clarifying_questions` with `delivery_verdict: "clarify_first"` — no `enhanced_prompt` is emitted, no rewrite/verify/write runs, and the user's answer starts a new invocation.

## When to Use

- When enhancing a prompt destined for zed-kask (skill `.j2` template, agent system prompt, chat/REPL prompt) using typed moves across the 7-type taxonomy.
- When you want effort-scaled verification: `low` (1 pass, no critic), `medium` (1 pass + decoupled critic), or `high` (reference-model unfolding + up to 3 gated critic attempts).
- **When NOT to use:** training-config prompts (out of scope for the co-researcher mandate).

## Inputs & Effort Tiers

| Input | Default | Values / Notes |
|---|---|---|
| `prompt` | *(required)* | Prompt to enhance |
| `effort` | `medium` | `low` (1 pass, no critic → `skipped`), `medium` (1 pass + 1 critic; +1 correction only on `Prohibition`/`Gap`), `high` (unfolded + up to 3 gated critic attempts). Never silently downgrade `high`. |
| `output_format` | `inline` | `inline` \| `file` \| `both` |
| `output_path` | *(derived)* | Default: `~/Documents/zk-data/skills/prompt-enhance/{date}-{run}/enhanced-<type>.md` |
| `unfold_mode` | `auto` | `auto` (defaults to `rewrite_only`; escalates to `inquiry`/`task_graph` only for genuinely multi-stage research/engineering or `high`) \| `rewrite_only` \| `inquiry` \| `task_graph` |

## The 7-Type Taxonomy

The seven types are a **local routing adaptation** mapped onto Liu et al.'s
four aspects (profile & instruction, knowledge, reasoning & planning,
reliability). Liu does not publish a seven-type taxonomy; the seven-value enum
and its mapping are this skill's own.

| Type | Aspect (Liu et al. 2026) | Rewrite Focus | Key Risk |
|---|---|---|---|
| `coding` | reasoning & planning | contract clarity, I/O spec, error cases, test-first criteria | vague acceptance criteria |
| `reasoning` | reasoning & planning | decomposition, explicit assumptions, counterfactual check | hidden assumptions |
| `creative` | profile & instruction | persona/audience depth, constraints as creative tension (prefer removals) | over-constraining |
| `classification` | profile & instruction | explicit label space, edge cases, tie-breaking, output format | label leakage |
| `extraction` | knowledge | schema-first output, field definitions, missing-field policy | underspecified schema |
| `agent-task` | reliability | tool contracts, failure modes, bounded loops, termination criteria | unbounded tool loops |
| `meta` | reliability | self-reference safety, eval harness, critic decoupling, convergence | self-confirming loop |

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|---|---|---|
| 1 Classify & Rewrite | P | decoupled critic in Step 2 (`medium`/`high`); generator Lens-0 check at `low` (`skipped`) |
| 1.5 Anchor (`onto_anchor` + `zk-ref-open`) | D+P | `onto_anchor` (D) + `curator_federated_search` filtered to `zk-ref-open` (D retrieval, P binding); skipped at `low` or `rewrite_only` |
| 2.5 DAG validation (`unfold_plan`) | D | `unfold_plan` validates acyclicity, unique IDs, and ≤7 cap (skipped when `unfolded_plan` is empty) |
| 2 Verify (`spawn_agent` critic + `PE-State`) | P + D | critic ratings/findings are P; `PE-State` (file-backed `check-skill-lisp-forms --eval`) validates attempt budget, transition rules, digest match, and pass eligibility (D) |
| 3 Direct Delivery & optional `write_file` | D | `PE-State` SHA-256 digest binding + `write_file` receipt |

## Instructions

### Step 1 — Classify & Rewrite (single pass for `low` and `medium`/`rewrite_only`)

Do **not** burn `render_template` round-trips for `low` or `medium`/`rewrite_only`—execute directly in one pass:

1. **Classify:** pick one dominant `prompt_type` from the table above; flag fragile Inference-tier claims or OUGHT/IS conflicts in `risks`. Resolve `unfold_mode`: if critical intent is missing/untestable → `clarify_first`, return 2–4 discriminating `clarifying_questions` with `delivery_verdict: "clarify_first"` and stop (no rewrite, verify, or write); under `auto`, default to `rewrite_only` unless clearly multi-stage research (`inquiry`) or multi-step engineering (`task_graph`) or `effort == high`.
2. **Optional Anchor (`Step 1.5`) — ONLY when `unfold_mode` is `inquiry` or `task_graph` (or `high`):**
   - Call `onto_anchor` in parallel on 2–4 domain terms and run one `curator_federated_search(query, limit=5)` filtered to `source_id == "zk-ref-open"` / `source_kind == "corpus"`.
   - Record coarse/missing matches as `coarse_anchor` / `unanchored_in_zk_ref_open` and note that an operator ruling is required—never fabricate citations.
3. **Inline Audit & Typed Rewrite:**
   - **Lens 0 (Prohibition):** eliminate unresolved placeholders (`<UPPERCASE>`, `{{ var }}`) outside syntax examples by adding explicit substitution instructions or requiring user input.
   - **Lens 1 (Guardrail):** address `risks` from classification.
   - **Lens 2 (Essentialist):** cap at ≤ 7 top-level sections and ≤ 7 unfolded items; cut pass-through sections.
   - Apply the `prompt_type` rewrite focus; one mutation per finding; defer `Hypothesis`-tier suggestions. Make `enhanced_prompt` self-contained.
4. **Optional DAG Check (`Step 2.5`) — ONLY when `unfolded_plan` is non-empty:** validate it with `unfold_plan` before proceeding; never execute or ship an invalid DAG.
5. **At `low` tier:** skip Step 2, check Lens 0 once, and jump directly to **Step 3 — Direct Delivery** with `grill_verdict: "skipped"`.

### Step 2 — Verify (`medium`/`high` only, decoupled `spawn_agent` critic + `PE-State`)

1. **Save revision & hash:** write `enhanced_prompt` to `{run_dir}/revisions/rev-0.txt` (under `~/Documents/zk-data/skills/prompt-enhance/{date}-{run}/`) and compute its 64-char lowercase SHA-256 digest with `sha256sum`. Initialize `{run_dir}/review-state.json` with `prompt_revisions: [<digest>]` and `critique_runs: []`.
2. **Pre-dispatch `admit` (`PE-State`, 1 file-backed repo-engine eval — no `jq`):** extract the `PE-State` form verbatim from this file to `{run_dir}/pe-state.lisp` using the command below, then evaluate it with `MAX_STEPS=2000000`, `MAX_DEPTH=1024`, `action: "admit"` + `request: {attempt_id, kind, level, reviewed_revision, reviewed_prompt_digest}`. Require `input_valid: true` AND `admit: true`. Then append the pending record (`status: "pending"`) to `review-state.json` before dispatch.
3. **Dispatch decoupled critic (`spawn_agent`):** send the critic `enhanced_prompt`, `original_prompt`, `prompt_type`, `acceptance_criteria`, and the admitted `round` (using `kask/registry/templates/prompt-enhance/enhance-verify.j2` or its rubric inline). Copyable `prompt-enhance/enhance-verify` context (every required field):
   ```json
   {"enhanced_prompt": "<rewritten prompt>", "original_prompt": "<original prompt>", "prompt_type": "coding", "effort_tier": "medium", "acceptance_criteria": [], "checkability_map": [], "attempt_id": 1, "reviewed_revision": 0, "round": 1}
   ```
   - **Round 1** (`medium`/`high`): `Recall` + `Mechanism`. **Round 2** (`high` only, requires `>=80% Solid` on non-pass): `+ Rationale`. **Round 3** (`high` only): `+ Edge Cases + Synthesis`.
   - **Verdict rule:** `pass` = zero `Gap` ratings AND zero `Prohibition` findings (`Partial` ratings with `Guardrail`/`Guideline` notes still **`pass`** and surface verbatim in the Change Log). `rewrite_needed` = one or more `Gap` ratings or `Prohibition` findings.
   - On transport failure or malformed critic output, mark that attempt `status: "failed"` in `review-state.json` (consumes budget; never deleted).
4. **Correction (1 maximum, ONLY on `Prohibition` or `Gap`):** if Attempt 1 returns `rewrite_needed` or `fail` with named `Prohibition`/`Gap` findings, rewrite once into `revisions/rev-1.txt`, hash it, append to `prompt_revisions[1]`, run `PE-State` `action: "admit"` for `kind: "correction"` on revision 1, and dispatch Critic #2. Do not loop on stylistic/Guardrail suggestions.
5. **Final `settle` (`PE-State`, 1 file-backed repo-engine eval):** update `review-state.json` with the settled critic outcome and run the same extracted `PE-State` file with `MAX_STEPS=2000000`, `MAX_DEPTH=1024`, `action: "settle"` and `request: {}`. Use the returned `delivery_verdict`, `selected_attempt_id`, and `verification_gap` verbatim at delivery—never upgrade a `fail`/`rewrite_needed` or reuse revision 0's `pass` for revision 1.

*(Streamlined `PE-State` gate — explicit `action: "admit"|"settle"` eliminates `raw-shape.jq`; the file-backed eval receives `2000000 1024` as its budget arguments.)*

**Never hand-transcribe or paste the gate form into `lisp_eval`.** Execute the exact bytes from this file. Extract the first `lisp` fence after the Step 2 heading to `{run_dir}/pe-state.lisp`, then invoke the repo engine with the env JSON and the gate budget (`{skill_dir}` is the directory containing this `SKILL.md`):

```bash
awk '/^### Step 2 — Verify/{in_step=1} in_step && /^```lisp$/{capture=1; next} capture && /^```$/{exit} capture {print}' {skill_dir}/SKILL.md > {run_dir}/pe-state.lisp
cargo run -q -p hkask-lisp --bin check-skill-lisp-forms -- --eval {run_dir}/pe-state.lisp '<env-json>' 2000000 1024
```

The optional final arguments are `MAX_STEPS MAX_DEPTH` (defaults 100000/1024); the explicit `2000000 1024` preserves the gate's multi-attempt budget. The CLI reads the file directly, so model transcription cannot alter the form. Hand-transcription of ~6.5 KB of parens is the recorded failure mode (`bdba3ef0`, and the 2026-12-04 `pe-ok` extra-`)'` incident): one dropped paren surfaces as `parse error: unexpected ')'`, an off-by-one as `arity error: define expects (name value)` — both pointing at an innocent line. If extraction or evaluation fails, report the raw error and mark verification as `not run`; do not debug the form by editing it in place. The `lisp-receipts` block below remains the regression oracle.

```lisp
(begin
  (define pe-get (lambda (r k) (assoc! k r)))
  (define pe-areas (lambda (n) (if (= n 1) (quote ("Recall" "Mechanism")) (if (= n 2) (quote ("Recall" "Mechanism" "Rationale")) (quote ("Recall" "Mechanism" "Rationale" "Edge Cases" "Synthesis"))))))
  (define pe-remove (lambda (xs v) (if (is_null xs) (list) (if (string= (car xs) v) (cdr xs) (cons (car xs) (pe-remove (cdr xs) v))))))
  (define pe-rating-rows (lambda (rs rem) (if (is_null rs) (= (length rem) 0) (let ((r (car rs))) (and (listp r) (stringp (pe-get r "area")) (member (pe-get r "area") rem) (member (pe-get r "rating") (quote ("Solid" "Partial" "Gap"))) (stringp (pe-get r "evidence")) (pe-rating-rows (cdr rs) (pe-remove rem (pe-get r "area"))))))))
  (define pe-ratings (lambda (rs lvl) (and (listp rs) (= (length rs) (length (pe-areas lvl))) (pe-rating-rows rs (pe-areas lvl)))))
  (define pe-count-rating (lambda (rs val) (if (is_null rs) 0 (+ (if (string= (pe-get (car rs) "rating") val) 1 0) (pe-count-rating (cdr rs) val)))))
  (define pe-findings (lambda (xs) (and (listp xs) (if (is_null xs) true (let ((f (car xs))) (and (listp f) (stringp (pe-get f "area")) (> (length (pe-get f "area")) 0) (stringp (pe-get f "gap")) (> (length (pe-get f "gap")) 0) (member (pe-get f "severity") (quote ("Prohibition" "Guardrail" "Guideline"))) (stringp (pe-get f "suggested_fix_direction")) (pe-findings (cdr xs))))))))
  (define pe-blocking (lambda (xs) (if (is_null xs) 0 (+ (if (string= (pe-get (car xs) "severity") "Prohibition") 1 0) (pe-blocking (cdr xs))))))
  (define pe-correction-eligible (lambda (o) (or (> (pe-count-rating (pe-get o "ratings") "Gap") 0) (> (pe-blocking (pe-get o "findings")) 0))))
  (define pe-outcome (lambda (r) (let ((o (pe-get r "outcome"))) (and (listp o) (not (is_null o)) (pe-ratings (pe-get o "ratings") (pe-get r "level")) (pe-findings (pe-get o "findings")) (member (pe-get o "verdict") (quote ("pass" "rewrite_needed" "fail"))) (if (string= (pe-get o "verdict") "pass") (and (= (pe-count-rating (pe-get o "ratings") "Gap") 0) (= (pe-blocking (pe-get o "findings")) 0)) true)))))
  (define pe-limit (if (string= effort_tier "low") 0 3))
  (define pe-last (lambda (xs) (nth (- (length xs) 1) xs)))
  (define pe-identity (lambda (r idx) (and (listp r) (not (is_null r)) (= (pe-get r "attempt_id") (+ idx 1)) (member (pe-get r "level") (quote (1 2 3))) (member (pe-get r "reviewed_revision") (quote (0 1))) (< (pe-get r "reviewed_revision") (length prompt_revisions)) (stringp (pe-get r "reviewed_prompt_digest")) (= (length (pe-get r "reviewed_prompt_digest")) 64) (string= (pe-get r "reviewed_prompt_digest") (nth (pe-get r "reviewed_revision") prompt_revisions)))))
  (define pe-transition (lambda (prior r) (and (< (length prior) pe-limit) (pe-identity r (length prior)) (if (is_null prior) (and (string= (pe-get r "kind") "initial") (= (pe-get r "level") 1) (= (pe-get r "reviewed_revision") 0)) (let ((p (pe-last prior))) (and (= (pe-get p "reviewed_revision") 0) (not (string= (pe-get p "status") "pending")) (if (string= (pe-get r "kind") "retry") (and (string= (pe-get p "status") "failed") (= (pe-get r "level") (pe-get p "level")) (= (pe-get r "reviewed_revision") (pe-get p "reviewed_revision"))) (and (string= (pe-get p "status") "completed") (not (string= (pe-get (pe-get p "outcome") "verdict") "pass")) (if (string= (pe-get r "kind") "correction") (and (= (pe-get r "reviewed_revision") 1) (= (pe-get r "level") (pe-get p "level")) (pe-correction-eligible (pe-get p "outcome"))) (and (string= effort_tier "high") (= (pe-get r "reviewed_revision") 0) (let ((rs (pe-get (pe-get p "outcome") "ratings"))) (if (string= (pe-get r "kind") "escalate") (and (= (pe-get r "level") (+ 1 (pe-get p "level"))) (>= (* 5 (pe-count-rating rs "Solid")) (* 4 (length rs)))) (and (string= (pe-get r "kind") "reprobe") (= (pe-get r "level") (pe-get p "level")) (< (* 5 (pe-count-rating rs "Solid")) (* 2 (length rs))))))))))))))))
  (define pe-history (lambda (rem prior) (if (is_null rem) true (let ((r (car rem))) (and (pe-transition prior r) (member (pe-get r "status") (quote ("pending" "failed" "completed"))) (if (string= (pe-get r "status") "completed") (pe-outcome r) (if (string= (pe-get r "status") "pending") (is_null (cdr rem)) true)) (pe-history (cdr rem) (append prior (list r))))))))
  (define pe-last-done (lambda (xs found) (if (is_null xs) found (pe-last-done (cdr xs) (if (string= (pe-get (car xs) "status") "completed") (car xs) found)))))
  (define pe-ok (and (member action (quote ("admit" "settle"))) (member effort_tier (quote ("low" "medium" "high"))) (listp prompt_revisions) (or (= (length prompt_revisions) 1) (= (length prompt_revisions) 2)) (stringp (car prompt_revisions)) (= (length (car prompt_revisions)) 64) (if (= (length prompt_revisions) 2) (and (stringp (nth 1 prompt_revisions)) (= (length (nth 1 prompt_revisions)) 64) (not (string= (car prompt_revisions) (nth 1 prompt_revisions)))) true) (listp critique_runs) (<= (length critique_runs) pe-limit) (pe-history critique_runs (list))))
  (if (not pe-ok)
    (list (list "input_valid" false) (list "admit" false) (list "verified_current_revision" false) (list "attempts_used" (if (listp critique_runs) (length critique_runs) 0)) (list "selected_attempt_id" 0) (list "delivery_verdict" "fail") (list "error" "invalid_review_state"))
    (let ((review (pe-last-done critique_runs (list))))
      (let ((verified (and (> (length critique_runs) 0) (string= (pe-get (pe-last critique_runs) "status") "completed") (= (pe-get (pe-last critique_runs) "reviewed_revision") (- (length prompt_revisions) 1)) (string= (pe-get (pe-get (pe-last critique_runs) "outcome") "verdict") "pass"))))
        (list (list "input_valid" true)
          (list "admit" (and (string= action "admit") (pe-transition critique_runs request) (= (pe-get request "reviewed_revision") (- (length prompt_revisions) 1))))
          (list "attempts_used" (length critique_runs))
          (list "attempts_remaining" (- pe-limit (length critique_runs)))
          (list "verified_current_revision" verified)
          (list "selected_attempt_id" (if (is_null review) 0 (pe-get review "attempt_id")))
          (list "delivery_verdict" (if (string= effort_tier "low") "skipped" (if verified "pass" (if (is_null review) "fail" (if (string= (pe-get (pe-get review "outcome") "verdict") "pass") "fail" (pe-get (pe-get review "outcome") "verdict"))))))
          (list "verification_gap" (if (or verified (string= effort_tier "low")) "" "Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly.")))))))
```

```lisp-receipts
{"gate":"PE-State","case":"low-skipped","env":{"action":"settle","effort_tier":"low","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[],"request":{}},"expected":{"input_valid":true,"admit":false,"attempts_used":0,"attempts_remaining":0,"verified_current_revision":false,"selected_attempt_id":0,"delivery_verdict":"skipped","verification_gap":""}}
{"gate":"PE-State","case":"medium-initial-admit","env":{"action":"admit","effort_tier":"medium","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[],"request":{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000"}},"expected":{"input_valid":true,"admit":true,"attempts_used":0,"attempts_remaining":3,"verified_current_revision":false,"selected_attempt_id":0,"delivery_verdict":"fail","verification_gap":"Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly."}}
{"gate":"PE-State","case":"pending-blocks-concurrent-admit","env":{"action":"admit","effort_tier":"medium","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"pending"}],"request":{"attempt_id":2,"kind":"retry","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000"}},"expected":{"input_valid":true,"admit":false,"attempts_used":1,"attempts_remaining":2,"verified_current_revision":false,"selected_attempt_id":0,"delivery_verdict":"fail","verification_gap":"Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly."}}
{"gate":"PE-State","case":"medium-pass-with-partial-guardrail","env":{"action":"settle","effort_tier":"medium","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"completed","outcome":{"ratings":[{"area":"Recall","rating":"Solid","evidence":"clear"},{"area":"Mechanism","rating":"Partial","evidence":"minor polish"}],"findings":[{"area":"Mechanism","gap":"minor phrasing","severity":"Guardrail","suggested_fix_direction":"tighten wording"}],"verdict":"pass"}}],"request":{}},"expected":{"input_valid":true,"admit":false,"attempts_used":1,"attempts_remaining":2,"verified_current_revision":true,"selected_attempt_id":1,"delivery_verdict":"pass","verification_gap":""}}
{"gate":"PE-State","case":"pass-rejected-on-prohibition","env":{"action":"settle","effort_tier":"medium","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"completed","outcome":{"ratings":[{"area":"Recall","rating":"Solid","evidence":"clear"},{"area":"Mechanism","rating":"Solid","evidence":"ok"}],"findings":[{"area":"Lens 0","gap":"placeholder left","severity":"Prohibition","suggested_fix_direction":"remove"}],"verdict":"pass"}}],"request":{}},"expected":{"input_valid":false,"admit":false,"verified_current_revision":false,"attempts_used":1,"selected_attempt_id":0,"delivery_verdict":"fail","error":"invalid_review_state"}}
{"gate":"PE-State","case":"pass-rejected-on-gap","env":{"action":"settle","effort_tier":"medium","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"completed","outcome":{"ratings":[{"area":"Recall","rating":"Solid","evidence":"clear"},{"area":"Mechanism","rating":"Gap","evidence":"broken"}],"findings":[{"area":"Mechanism","gap":"missing gate","severity":"Guardrail","suggested_fix_direction":"add gate"}],"verdict":"pass"}}],"request":{}},"expected":{"input_valid":false,"admit":false,"verified_current_revision":false,"attempts_used":1,"selected_attempt_id":0,"delivery_verdict":"fail","error":"invalid_review_state"}}
{"gate":"PE-State","case":"correction-admit-on-rev1","env":{"action":"admit","effort_tier":"medium","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000","1111111111111111111111111111111111111111111111111111111111111111"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"completed","outcome":{"ratings":[{"area":"Recall","rating":"Solid","evidence":"ok"},{"area":"Mechanism","rating":"Gap","evidence":"missing"}],"findings":[{"area":"Mechanism","gap":"missing transition","severity":"Prohibition","suggested_fix_direction":"add it"}],"verdict":"rewrite_needed"}}],"request":{"attempt_id":2,"kind":"correction","level":1,"reviewed_revision":1,"reviewed_prompt_digest":"1111111111111111111111111111111111111111111111111111111111111111"}},"expected":{"input_valid":true,"admit":true,"attempts_used":1,"attempts_remaining":2,"verified_current_revision":false,"selected_attempt_id":1,"delivery_verdict":"rewrite_needed","verification_gap":"Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly."}}
{"gate":"PE-State","case":"correction-refused-guardrail-only","env":{"action":"admit","effort_tier":"medium","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000","1111111111111111111111111111111111111111111111111111111111111111"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"completed","outcome":{"ratings":[{"area":"Recall","rating":"Solid","evidence":"ok"},{"area":"Mechanism","rating":"Partial","evidence":"polish"}],"findings":[{"area":"Mechanism","gap":"minor phrasing","severity":"Guardrail","suggested_fix_direction":"tighten wording"}],"verdict":"rewrite_needed"}}],"request":{"attempt_id":2,"kind":"correction","level":1,"reviewed_revision":1,"reviewed_prompt_digest":"1111111111111111111111111111111111111111111111111111111111111111"}},"expected":{"input_valid":true,"admit":false,"attempts_used":1,"attempts_remaining":2,"verified_current_revision":false,"selected_attempt_id":1,"delivery_verdict":"rewrite_needed","verification_gap":"Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly."}}
{"gate":"PE-State","case":"stale-rev0-pass-does-not-verify-rev1","env":{"action":"settle","effort_tier":"medium","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000","1111111111111111111111111111111111111111111111111111111111111111"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"completed","outcome":{"ratings":[{"area":"Recall","rating":"Solid","evidence":"ok"},{"area":"Mechanism","rating":"Solid","evidence":"ok"}],"findings":[],"verdict":"pass"}}],"request":{}},"expected":{"input_valid":true,"admit":false,"attempts_used":1,"attempts_remaining":2,"verified_current_revision":false,"selected_attempt_id":1,"delivery_verdict":"fail","verification_gap":"Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly."}}
{"gate":"PE-State","case":"failed-attempt-allows-retry","env":{"action":"admit","effort_tier":"medium","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"failed"}],"request":{"attempt_id":2,"kind":"retry","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000"}},"expected":{"input_valid":true,"admit":true,"attempts_used":1,"attempts_remaining":2,"verified_current_revision":false,"selected_attempt_id":0,"delivery_verdict":"fail","verification_gap":"Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly."}}
{"gate":"PE-State","case":"high-escalate-requires-80pct-solid","env":{"action":"admit","effort_tier":"high","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"completed","outcome":{"ratings":[{"area":"Recall","rating":"Solid","evidence":"ok"},{"area":"Mechanism","rating":"Solid","evidence":"ok"}],"findings":[{"area":"Mechanism","gap":"prohibition","severity":"Prohibition","suggested_fix_direction":"fix"}],"verdict":"rewrite_needed"}}],"request":{"attempt_id":2,"kind":"escalate","level":2,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000"}},"expected":{"input_valid":true,"admit":true,"attempts_used":1,"attempts_remaining":2,"verified_current_revision":false,"selected_attempt_id":1,"delivery_verdict":"rewrite_needed","verification_gap":"Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly."}}
{"gate":"PE-State","case":"high-reprobe-under-40pct-solid","env":{"action":"admit","effort_tier":"high","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"completed","outcome":{"ratings":[{"area":"Recall","rating":"Gap","evidence":"unclear"},{"area":"Mechanism","rating":"Gap","evidence":"broken"}],"findings":[{"area":"Recall","gap":"unclear","severity":"Prohibition","suggested_fix_direction":"rewrite"}],"verdict":"rewrite_needed"}}],"request":{"attempt_id":2,"kind":"reprobe","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000"}},"expected":{"input_valid":true,"admit":true,"attempts_used":1,"attempts_remaining":2,"verified_current_revision":false,"selected_attempt_id":1,"delivery_verdict":"rewrite_needed","verification_gap":"Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly."}}
{"gate":"PE-State","case":"high-reprobe-rejected-at-50pct-solid","env":{"action":"admit","effort_tier":"high","prompt_revisions":["0000000000000000000000000000000000000000000000000000000000000000"],"critique_runs":[{"attempt_id":1,"kind":"initial","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000","status":"completed","outcome":{"ratings":[{"area":"Recall","rating":"Solid","evidence":"ok"},{"area":"Mechanism","rating":"Gap","evidence":"broken"}],"findings":[{"area":"Mechanism","gap":"broken","severity":"Prohibition","suggested_fix_direction":"fix"}],"verdict":"rewrite_needed"}}],"request":{"attempt_id":2,"kind":"reprobe","level":1,"reviewed_revision":0,"reviewed_prompt_digest":"0000000000000000000000000000000000000000000000000000000000000000"}},"expected":{"input_valid":true,"admit":false,"attempts_used":1,"attempts_remaining":2,"verified_current_revision":false,"selected_attempt_id":1,"delivery_verdict":"rewrite_needed","verification_gap":"Current prompt has no accepted pass; report failed, pending, stale, or budget-exhausted review explicitly."}}
```

### Step 3 — Direct Delivery (no `enhance-output-render` call)

When `unfold_mode_resolved` is `clarify_first`, deliver only the
`clarifying_questions` and `delivery_verdict: "clarify_first"` (the explicit
exception to the enhanced-prompt delivery guarantee). Otherwise deliver the
enhanced prompt directly in Markdown—never spend a `render_template`
round-trip formatting the final reply:

1. **Enhanced Prompt:** fenced code block containing the exact text of the final revision (verified against the `PE-State` SHA-256 digest at `medium`/`high`).
2. **Change Log:**
   - **Summary:** `type=<prompt_type> effort=<effort_tier> unfold_mode=<mode> verdict=<delivery_verdict>` (+ `sha256=<digest>` at `medium`/`high`, and `verification_gap` if non-empty).
   - **Mutations applied & deferred** (concise bullets) + **Reference models / Unfolded plan** (only if non-empty).
   - **Critic ratings & findings:** preserve the selected attempt's `ratings` and `findings` verbatim (or `_Skipped (low tier)._`).
3. **File output (`file`/`both`):** write the enhanced prompt with `write_file` and report the path only after the write succeeds.

### User Amendments

- **Post-delivery or mid-run explicit user amendment:** starts a new invocation with the last rewrite as baseline, `critique_runs: []`, and a fresh `prompt_revisions` digest. Void any admitted-but-undispatched attempt with zero attempts consumed. Critic suggestions or agent initiative never reopen the loop.

## Executor Discipline

- **Artifact placement:** write working files (`revisions/rev-<n>.txt`, `review-state.json`, optional context JSON) only under `~/Documents/zk-data/skills/prompt-enhance/{date}-{run}/`—never inside `.agents/skills/prompt-enhance/`.
- **Large contexts (`>2 KB`):** if calling `render_template` (e.g., `high` tier), write the context to an absolute path (expand `~` to `/home/...`) and pass `context_path`.
- **Stop bound:** stop after 3 consecutive identical tool failures and deliver the last rewrite with the blocker labeled.

## Constraints

- Never silently downgrade a requested `high` effort tier to save cost.
- Keep reference models (academic papers, standards, or built exemplars) distinct from ontological anchors (`onto_anchor`): never fabricate a reference-model citation on `unanchored_in_zk_ref_open`, and never fabricate an ontology URI on `coarse_anchor`; disclose either gap separately and note that an operator ruling is required.
- Never upgrade a `fail`, `rewrite_needed`, pending, or stale verdict to `pass`, and never claim a proposed check ran unless executed.
- Retained artifacts per run live only in `~/Documents/zk-data/skills/prompt-enhance/{date}-{run}/` (`revisions/rev-<n>.txt`, `review-state.json`, optional `enhanced-<type>.md`); delete any ad-hoc scratch files before closing.

## Registry Templates & Reference

| Template | When used |
|---|---|
| `enhance-classify.j2` | Optional explicit classify render (`high` tier or multi-stage triage). |
| `enhance-rewrite.j2` | Optional explicit rewrite render (`high` tier or complex unfolding). |
| `enhance-verify.j2` | Decoupled `spawn_agent` critic rubric (`medium`/`high`). |

Copyable `render_template` contexts (required fields from each contract):

- `prompt-enhance/enhance-classify`:
  ```json
  {"prompt": "<input prompt>", "effort": "medium", "output_format": "inline", "output_path": "", "context": {"target_model": "<optional>", "intended_consumer": "<optional>"}, "task": "<original user task>", "unfold_mode": "auto"}
  ```
- `prompt-enhance/enhance-rewrite`:
  ```json
  {"prompt": "<original input prompt>", "prompt_type": "coding", "effort_tier": "high", "risks": [], "checkability_map": [], "task": "<original user task>", "prior_enhanced_prompt": "", "critic_feedback": [], "unfold_mode_resolved": "rewrite_only", "finer_pico_framing": null, "reference_models": []}
  ```
- `prompt-enhance/enhance-verify`:
  ```json
  {"enhanced_prompt": "<rewritten prompt>", "original_prompt": "<original prompt>", "prompt_type": "coding", "effort_tier": "medium", "acceptance_criteria": [], "checkability_map": [], "attempt_id": 1, "reviewed_revision": 0, "round": 1, "unfold_mode_resolved": "rewrite_only", "reference_models": [], "unfolded_plan": []}
  ```

Regression scenarios and historical rulings live in `regression.md` (next to this file).
