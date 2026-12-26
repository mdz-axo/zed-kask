---
name: gemba-walk
core: true
description: "Human-in-the-loop skill gemba walk and algedonic-signal review through the Gemba walk kanban board. The board is the worklist and durable review record; skill evaluation happens only in this review."
audience: curator
---

# Gemba Walk

The **Gemba walk** board in the kanban panel is the shared worklist for the operator and Curator. The regulation loop places new alerts in Backlog and records changed repeat observations or hourly unchanged-condition checkpoints as comments on the same open card; identical ten-second ticks do not each add a comment. Skill-change proposals also enter this board, not a separate folder. The capped algedonic log is context, not the review backlog; it self-evicts and is never cleared merely to finish a review.

## Reference model, conditions and labels

Beer, *Brain of the Firm* (1972) — the algedonic channel (`onto_anchor` → derived `algedonic_signal`, operator ruling 2026-09-25): an alarm from System 1 to System 5 that carries only the signal that something breached; the policy level (the operator) decides. Rother, *Toyota Kata* (2010) for the gemba walk (`onto_anchor` → derived `gemba_walk`). Formal Lean spec pin `kask/lean/kanban_transitions.lean` proves Done-gate soundness for the Gemba walk board.

- **Initial condition:** the board's columns as read by `kanban_task_list` with `view: "full"` (compact rows drop `description`/`criteria`/`activity`, which the gates here read), the `curator_status` `loop_reading` field, and the `reg.skill` window — or an explicit visibility gap where a read failed.
- **Incident-record ruling (2026-12-02, operator):** the `skill_use_issue:*` incident log read via `curator_list_skill_use_issues` is the canonical record of tool/skill failures. The automatic `reg.skill.*.tool_failure` stream is triage input, never the record — it carries no attribution. A `reg.skill` cluster in the review window must end in exactly one of: a filed incident (`curator_report_skill_use_issue`) or an explicit dismissal with the reason, stated in the walk's notes. Silence is a defect, not a triage outcome.
- **Target condition:** every card in Review carries the observation that settles it, every open alert names its next action, and every proposal card has an operator verdict recorded on the card.
- **D/P labelling:** board reads, column moves, `kanban_task_verify` receipts, the Step 2 (`ALG-1`) SENSE-health gate over `curator_status`'s `loop_reading`, the board-hygiene gate (`ALG-3`), the Step 8a (`ALG-4`) recurrence/evidence gate, and the Step 10 (`ALG-2`) closure gate over the `kanban_board_gate_summary` response are D (the tool's output is the oracle; the gates read it as returned); severity triage, the fix decision, tag-end consolidation/merge approval, and the skill verdict are P — the operator's, never this session's. The one bounded loop: steps 1–10, including 8a/8b (plus board hygiene when `ALG-3` flags `action_needed`), run once per review; a card whose settling observation is missing re-enters at step 3 at most once per review for that card only. If the recheck still lacks the observation, report the named gap on the card and stop that card's loop; the review ends when the target condition holds or the remaining gaps are named on their cards.

## When to Use

- The operator asks for a gemba walk or an algedonic-signal review.
- `curator_status` reports cards awaiting review, a non-homeostatic loop reading, or alert-log cap pressure.
- Proposal cards on the Gemba walk board await an operator verdict, or a `reg.skill` cluster needs disposition under the 2026-12-02 incident-record ruling.
- A scheduled review window (default seven days) over skill execution and feedback is due.

## Proposal intake (for proposing skills)

All skill-change proposals enter the single **Gemba walk** board; there is
no file fallback or second proposal queue. A proposing skill delegates the
mechanics here and keeps its own evidence, measurement and verdict rules.

1. Call `kanban_board_list` first. A failed lookup is a blocked filing, not an
   absent board. Use the ID of the one board named `Gemba walk`. During
   migration only, if no canonical board exists, one legacy `Algedonic review`
   board may be used without creating a second board; record that legacy name
   on the card and request operator rename/migration. If neither name exists,
   create `Gemba walk` with `kanban_board_create`, default columns, and the
   shared `idempotency_key: "gemba-walk-board"` so concurrent first use cannot
   create a second board. If both names occur, or more than one board matches
   either name, stop and request resolution rather than guessing.
2. Call `kanban_task_create` with the board ID, a descriptive title, a
   description carrying the target, full diff or complete prompt change,
   evidence and its limits, missing evidence and verification criteria;
   `criteria` listing the observable checks; `advances: []` unless citing a
   known goal criterion; and a stable caller-supplied `idempotency_key` reused
   unchanged on retries. Keep the returned card ID as the proposal reference.
3. Use the **Skill-change evidence contract** section below. Material proposals
   carry its evidence ladder, read/write identity matrix and stable-tree/
   cleanup receipts in their existing report/manifest; attach hashed drafts
   with `kanban_task_add_deliverable`. Continue on the existing card when
   one is supplied. Missing evidence stays unknown; each later stage
   produces or rechecks its own observations. Never replace a failed
   filing with a file, dated review note or another board. Only explicit
   operator direction may re-target it. Implementation requires recorded
   authorization; reuse an existing scoped authorization rather than asking
   again for unchanged assigned work. Result acceptance remains separate;
   these forms grant no write power.
4. Intake is not acceptance. The card remains the durable review record; the
   operator (or the Curator only under a recorded grant) decides it in the
   gemba walk, and execution/verification follows step 10 below.

## Instructions

### SENSE — Read the worklist

1. Call `kanban_board_list` to find **Gemba walk**, then `kanban_task_list` with `view: "full"` for every column (compact is the default and omits `description`, `criteria`, and `activity` — the card reads below need them). During migration, one legacy **Algedonic review** board is readable as the same worklist only when no canonical board exists; if both names or duplicates occur, stop and request resolution rather than selecting one. For the ALG-2/ALG-3 gates, call `kanban_board_gate_summary` once — it returns per-board status counts and open-task activity computed server-side; do not collate task rows by hand (the deterministic ETL belongs to the tool, not the caller). If the board/tool cannot be read, report the backlog as unknown, not empty. Open the board in the kanban panel with the operator; the panel and its existing kanban widget are the visual artifact. `curator_status` supplies loop health, the awaiting-review count (all board cards not Done), and log-cap readings; `curator_algedonic_log` is the read-only MCP child view of recent diagnostic events. `curator_clear_algedonic_log` is a separate built-in Curator maintenance action (reviewed-clear by default; `clear_all` requires permission), never part of finishing a review, and requires an explicit operator decision. Do not confuse latest-cycle new alerts with cards awaiting review.
2. Gate SENSE health via `lisp_eval` (`ALG-1`) over the `curator_status` field as returned:
   - form: `(cond ((not (stringp loop_reading)) "unobserved") ((member loop_reading (list "wiring-closed" "broken")) "investigate_wiring") ((string= loop_reading "unobserved") "unobserved") (t "proceed"))`
   - env: `{"loop_reading": <curator_status.loop_reading, verbatim — null when the field is absent>}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate": "ALG-1", "case": "homeostatic-proceeds", "env": {"loop_reading": "homeostatic"}, "expected": "proceed"}
     {"gate": "ALG-1", "case": "turning-proceeds", "env": {"loop_reading": "turning"}, "expected": "proceed"}
     {"gate": "ALG-1", "case": "broken-investigates", "env": {"loop_reading": "broken"}, "expected": "investigate_wiring"}
     {"gate": "ALG-1", "case": "wiring-closed-investigates", "env": {"loop_reading": "wiring-closed"}, "expected": "investigate_wiring"}
     {"gate": "ALG-1", "case": "unobserved-stays-unknown", "env": {"loop_reading": "unobserved"}, "expected": "unobserved"}
     {"gate": "ALG-1", "case": "null-stays-unknown", "env": {"loop_reading": null}, "expected": "unobserved"}
     ```
   - `investigate_wiring` (`wiring-closed` or `broken`): investigate the loop wiring before judging its alerts. `unobserved` (the reading is `unobserved` or absent): state the uncertainty; a quiet loop that cannot be observed is not a healthy one. `proceed` otherwise. A board that could not be read is reported as unknown at step 1; it is not an input here.
3. Read each open card's description, comments, deliverables and verification criteria. An unreadable card is unknown. Backlog means arrived, Ready triaged, In Progress decided/delegated, Review fixed or self-recovered with evidence, Done verified.

### TRIAGE and ACT — Work the standard columns

4. Brief the operator using card IDs, observed severity, evidence and next action. Missing/invalid severity stays unknown; confidence is not a severity substitute. Record triage in a comment and move Backlog → Ready. Ask the operator for the actual decision; do not infer it.
5. For a decided item, record the decision and source observation on its card, assign it or use `kanban_task_spawn` / `spawn_agent` with clear instructions when work is delegated, and move Ready → In Progress. Attach outputs with `kanban_task_add_deliverable`. Do not create a second worklist, a dashboard or a dated review note.
6. After a fix or self-recovery, attach the fresh observation to that card and move to Review through the standard columns. Self-recovery is evidence for review, **not** authorization to mark Done. If the condition worsens again before verification, the connector comments on the same card and moves it from Review back to In Progress; investigate the fresh observation before verifying. A 7-day post-advice observation is recorded as the verification evidence on this same card using `kanban_task_verify` only when the operator (or Curator under a recorded grant) actually judges the evidence; do not recreate an advice baseline/receipt/publication protocol in comments.
7. Done requires `kanban_task_verify` on a card in Review with the actual observation. The operator verifies by default. A Curator verification requires a grant recorded on that card with its scope; if verification is explicitly skipped under an authorized grant, record who skipped and why without pretending that an unverified change is verified. **Operator standing grant (2026-11-02, recorded in-walk):** for the regulation loop's own alert cards — escalations and threshold trips — whose settling observation is recorded on the card, the Curator verifies to Done without re-asking; the grant's scope is exactly that card class. **Operator standing grant (2026-11-28, recorded in-walk):** for non-standing project boards with zero open tasks (`ALG-3` `auto_delete_done` when `verdict` is `action_needed` and `unread_boards` is empty), the Curator deletes the board via `kanban_board_delete`, re-reads `kanban_board_list`, and reports the deleted boards in the walk summary without re-asking; tag-end consolidations and duplicate-name merges remain outside this grant and stay operator-confirmed. Skill-proposal cards are outside both standing grants: they change agent behavior, and their acceptance stays with the operator under the designer-cannot-judge rule. Re-query `kanban_task_list` after actions; tool-call intent is not a receipt and failed reads do not prove clearance. The board itself enforces the receipt: its Done column is verification-gated (`done_requires_verification`), so `kanban_task_move` to Done is refused and only `kanban_task_verify` with non-empty evidence reaches it — a card in Done has a verify receipt by construction. The grant and the self-recovery rule are the operator's and this session's discipline, recorded on the card; no tool output carries them, so no gate claims to count them.

### BOARD HYGIENE — Keep the board list bounded (≤ 5)

Step 1's `kanban_board_list` already returns every board. Before Step 9's batched briefing, call `kanban_board_gate_summary` once — it returns, per board, the status counts and open-task activity computed server-side (the deterministic ETL the gates need; never collate task rows by hand) — and classify the board set via `lisp_eval` (`ALG-3`). Standing boards (`Gemba walk` and, during migration, legacy `Algedonic review`; `Ongoing Work`; `Open Questions`) are protected from auto-deletion; canonical+legacy coexistence is a duplicate-name action, not two standing worklists. Target steady-state count is ≤ 5 boards:

- form: `(begin  (define is-array (lambda (v) (or (eq v (list)) (and (listp v) (not (is_null v))))))  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))  (define text-of (lambda (row key) (if (and (listp row) (not (is_null row)) (stringp (assoc key row))) (assoc key row) "")))  (define count-of (lambda (row key) (if (and (listp row) (not (is_null row)) (numberp (assoc key row))) (assoc key row) -1)))  (define standing (list "Gemba walk" "Algedonic review" "Ongoing Work" "Open Questions"))  (define name-class (lambda (nm) (if (string= nm "Algedonic review") "Gemba walk" nm)))  (define counts-ok (lambda (sc) (and (listp sc) (not (is_null sc)) (>= (count-of sc "backlog") 0) (>= (count-of sc "ready") 0) (>= (count-of sc "in_progress") 0) (>= (count-of sc "review") 0) (>= (count-of sc "done") 0))))  (define board-ok (lambda (b) (and (listp b) (not (is_null b)) (nonblank (text-of b "board_id")) (nonblank (text-of b "name")) (counts-ok (assoc "status_counts" b)) (= (count-of b "undecodable_tasks") 0))))  (define board-unread (lambda (b) (not (board-ok b))))  (define sc-of (lambda (b) (assoc "status_counts" b)))  (define total-of (lambda (b) (+ (count-of (sc-of b) "backlog") (count-of (sc-of b) "ready") (count-of (sc-of b) "in_progress") (count-of (sc-of b) "review") (count-of (sc-of b) "done"))))  (define open-of (lambda (b) (- (total-of b) (count-of (sc-of b) "done"))))  (define active-of (lambda (b) (+ (count-of (sc-of b) "backlog") (count-of (sc-of b) "ready") (count-of (sc-of b) "in_progress"))))  (define count-name (lambda (nm bs) (if (is_null bs) 0 (+ (if (string= (name-class (text-of (car bs) "name")) (name-class nm)) 1 0) (count-name nm (cdr bs))))))  (define collect-unread (lambda (bs) (if (is_null bs) (list) (if (board-unread (car bs)) (cons (if (nonblank (text-of (car bs) "board_id")) (text-of (car bs) "board_id") "<malformed>") (collect-unread (cdr bs))) (collect-unread (cdr bs))))))  (define collect-undecodable (lambda (us) (if (is_null us) (list) (cons (text-of (car us) "board_id") (collect-undecodable (cdr us))))))  (define collect-dups (lambda (bs all) (if (is_null bs) (list) (if (and (board-ok (car bs)) (> (count-name (text-of (car bs) "name") all) 1)) (cons (text-of (car bs) "board_id") (collect-dups (cdr bs) all)) (collect-dups (cdr bs) all)))))  (define collect-done (lambda (bs all) (if (is_null bs) (list) (if (and (board-ok (car bs)) (not (member (text-of (car bs) "name") standing)) (= (count-name (text-of (car bs) "name") all) 1) (= (open-of (car bs)) 0)) (cons (text-of (car bs) "board_id") (collect-done (cdr bs) all)) (collect-done (cdr bs) all)))))  (define collect-tag-end (lambda (bs all) (if (is_null bs) (list) (let ((b (car bs))) (if (and (board-ok b) (not (member (text-of b "name") standing)) (= (count-name (text-of b "name") all) 1) (> (open-of b) 0) (or (<= (open-of b) 3) (<= (active-of b) 1))) (cons (text-of b "board_id") (collect-tag-end (cdr bs) all)) (collect-tag-end (cdr bs) all))))))  (if (not (is-array boards))      (list (list "verdict" "boards_unread") (list "board_count" 0) (list "over_board_cap" false) (list "auto_delete_done" (list)) (list "tag_end_candidates" (list)) (list "duplicate_name_boards" (list)) (list "unread_boards" (list)))      (let ((unread (append (collect-unread boards) (collect-undecodable undecodable_boards))) (dups (collect-dups boards boards)) (done-del (collect-done boards boards)) (tag-ends (collect-tag-end boards boards)) (over-cap (> (length boards) 5)))        (list (list "verdict" (cond ((not (is_null unread)) "boards_unread") ((or over-cap (not (is_null dups)) (not (is_null done-del)) (not (is_null tag-ends))) "action_needed") (t "hygiene_clean"))) (list "board_count" (length boards)) (list "over_board_cap" over-cap) (list "auto_delete_done" done-del) (list "tag_end_candidates" tag-ends) (list "duplicate_name_boards" dups) (list "unread_boards" unread)))))`
- env: `{"boards": <kanban_board_gate_summary.boards verbatim; null when the call failed>, "undecodable_boards": <kanban_board_gate_summary.undecodable_boards verbatim; [] when absent>}`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate": "ALG-3", "case": "clean-three-standing-boards", "env": {"boards":[{"board_id":"a","name":"Gemba walk","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":1},"open_tasks":[],"undecodable_tasks":0},{"board_id":"o","name":"Ongoing Work","status_counts":{"backlog":4,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"q","name":"Open Questions","status_counts":{"backlog":0,"ready":1,"in_progress":1,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"hygiene_clean","board_count":3,"over_board_cap":false,"auto_delete_done":[],"tag_end_candidates":[],"duplicate_name_boards":[],"unread_boards":[]}}
  {"gate": "ALG-3", "case": "mixed-done-tagend-duplicate-and-active", "env": {"boards":[{"board_id":"a","name":"Gemba walk","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":1},"open_tasks":[],"undecodable_tasks":0},{"board_id":"d","name":"Done Project","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":2},"open_tasks":[],"undecodable_tasks":0},{"board_id":"v","name":"Visual transcript","status_counts":{"backlog":0,"ready":0,"in_progress":1,"review":5,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"p","name":"Active Project","status_counts":{"backlog":2,"ready":1,"in_progress":1,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"q1","name":"Open Questions","status_counts":{"backlog":0,"ready":1,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"q2","name":"Open Questions","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"action_needed","board_count":6,"over_board_cap":true,"auto_delete_done":["d"],"tag_end_candidates":["v"],"duplicate_name_boards":["q1","q2"],"unread_boards":[]}}
  {"gate": "ALG-3", "case": "over-cap-active-only-still-flags", "env": {"boards":[{"board_id":"a","name":"Gemba walk","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"o","name":"Ongoing Work","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"q","name":"Open Questions","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"p1","name":"P1","status_counts":{"backlog":4,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"p2","name":"P2","status_counts":{"backlog":4,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"p3","name":"P3","status_counts":{"backlog":4,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"action_needed","board_count":6,"over_board_cap":true,"auto_delete_done":[],"tag_end_candidates":[],"duplicate_name_boards":[],"unread_boards":[]}}
  {"gate": "ALG-3", "case": "null-boards-fails-closed-unread", "env": {"boards":null,"undecodable_boards":[]}, "expected": {"verdict":"boards_unread","board_count":0,"over_board_cap":false,"auto_delete_done":[],"tag_end_candidates":[],"duplicate_name_boards":[],"unread_boards":[]}}
  {"gate": "ALG-3", "case": "undecodable-tasks-fails-closed", "env": {"boards":[{"board_id":"b1","name":"Done Board","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":1},"open_tasks":[],"undecodable_tasks":0},{"board_id":"b2","name":"Failed Read Board","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":2}],"undecodable_boards":[]}, "expected": {"verdict":"boards_unread","board_count":2,"over_board_cap":false,"auto_delete_done":["b1"],"tag_end_candidates":[],"duplicate_name_boards":[],"unread_boards":["b2"]}}
  {"gate": "ALG-3", "case": "undecodable-boards-fails-closed", "env": {"boards":[],"undecodable_boards":[{"board_id":"b9","reason":"board row failed to decode"}]}, "expected": {"verdict":"boards_unread","board_count":0,"over_board_cap":false,"auto_delete_done":[],"tag_end_candidates":[],"duplicate_name_boards":[],"unread_boards":["b9"]}}
  {"gate": "ALG-3", "case": "malformed-board-fails-closed", "env": {"boards":[{"board_id":"b1","name":"Bad Status"}],"undecodable_boards":[]}, "expected": {"verdict":"boards_unread","board_count":1,"over_board_cap":false,"auto_delete_done":[],"tag_end_candidates":[],"duplicate_name_boards":[],"unread_boards":["b1"]}}
  {"gate": "ALG-3", "case": "small-open-tail-is-tag-end-candidate", "env": {"boards":[{"board_id":"b1","name":"Small Tail","status_counts":{"backlog":0,"ready":0,"in_progress":2,"review":0,"done":1},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"action_needed","board_count":1,"over_board_cap":false,"auto_delete_done":[],"tag_end_candidates":["b1"],"duplicate_name_boards":[],"unread_boards":[]}}
  {"gate": "ALG-3", "case": "legacy-review-board-remains-standing", "env": {"boards":[{"board_id":"old","name":"Algedonic review","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":1},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"hygiene_clean","board_count":1,"over_board_cap":false,"auto_delete_done":[],"tag_end_candidates":[],"duplicate_name_boards":[],"unread_boards":[]}}
  {"gate": "ALG-3", "case": "canonical-and-legacy-review-boards-are-duplicates", "env": {"boards":[{"board_id":"new","name":"Gemba walk","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":1},"open_tasks":[],"undecodable_tasks":0},{"board_id":"old","name":"Algedonic review","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":1},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"action_needed","board_count":2,"over_board_cap":false,"auto_delete_done":[],"tag_end_candidates":[],"duplicate_name_boards":["new","old"],"unread_boards":[]}}
  ```
- Disposition by verdict:
  - `hygiene_clean`: no board cleanup needed; omit from the walk ask.
  - `boards_unread`: report the unreadable board(s) as a visibility gap; do **not** auto-delete any board while `boards_unread` holds (an unread sibling could share a name or hold open work).
  - `action_needed`: (1) delete each `auto_delete_done` board under the 2026-11-28 standing grant, re-read `kanban_board_list`, and note the deletions in the walk summary; (2) inspect `tag_end_candidates` (≤ 3 open tasks, or ≤ 1 non-Review open task) and `duplicate_name_boards`, and include a single batched consolidation/merge recommendation in Step 9 (Review/decision tag-ends → `Gemba walk`; active backlog → `Ongoing Work`; superseded items cited by replacing task ID). **Never** call `kanban_board_delete` on a board with open tasks until the operator confirms and every surviving task is verified created on the target board.

### GEMBA WALK — Skill evaluation with the operator

8. Go to skill execution: call `reg_query` for `reg.skill` over the review window (default seven days), then `curator_list_skill_use_issues` (filters: `skill`, `since`, `failure_origin`) for the classified incident reports, and look at prior `record_skill_feedback` entries. Activation means the skill loaded, not that its work was good. Classify tool failures by `failure_origin` before blaming a skill. **Per the 2026-12-02 ruling: disposition every `reg.skill` cluster from the window — file an incident for it or dismiss it with a stated reason; list both in the walk notes.** When a cluster ends in a fix or dismissal, close the incident with `curator_resolve_skill_use_issue` (outcome + `resolved_by` naming the card/commit) so `curator_list_skill_use_issues` with `status=open` stays a true worklist. Read skill-proposal cards and their linked evidence from the same Gemba walk board; a self-assessment on a card is a claim, not independent evidence.
8a. **Consolidate C1+C2 — derive recurring skill-change candidates from the trace.** For each candidate cluster, assemble the `records` from the tool reads above and the operator-reviewed `cluster` below, then call `lisp_eval` (`ALG-4`). Every record carries nonblank `record_id`, `skill_id`, `failure_origin`, and `outcome`; record IDs are unique. The cluster carries its `cluster_id`, skill ID, outcome and failure origin, the operator-recorded `review_window_days` (default seven days) and `recurrence_threshold` (integer ≥ 2), supporting and contrary excerpts (an explicit `no contrary record found` note is acceptable), `owner_route` (`skill`, `tool/implementation`, `capability-gap`, or `insufficient-evidence`), `candidate_version`, present `parent_version` (string or null), preservation constraints (`preserve`), `applicability`, `procedure`, `expected_effect`, `boundary`, same-case `replay_evidence` or an `unavailable:` reason, `missing_evidence` (nonblank string; `none` means no gaps), and `commit_decision` (`pending` for a draft). The draft card must also carry ALG-4's tool-derived `source_record_ids` and `recurrence_count`; never type a count from the model. ALG-4 derives both only from records matching the cluster's skill ID, failure origin, and outcome. Single incidents remain incidents. Missing or unreadable evidence is unknown, never pass. Supply trimmed nonblank strings beginning with visible content; an `unavailable:` replay value must include a reason after the prefix.
   - form: ``(begin
  (define is-array (lambda (v) (or (eq v (list)) (and (listp v) (not (is_null v))))))
  (define json-null (lambda (v) (and (is_null v) (not (eq v (list))))))
  (define pair-ok (lambda (p) (and (listp p) (not (is_null p)) (= (length p) 2) (stringp (car p)))))
  (define rows-ok (lambda (rows) (if (is_null rows) true (if (pair-ok (car rows)) (rows-ok (cdr rows)) false))))
  (define object-ok (lambda (v) (and (is-array v) (not (is_null v)) (rows-ok v))))
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0) (boundary-ok "" v))))
  (define strings-ok (lambda (rows) (if (is_null rows) true (if (nonblank (car rows)) (strings-ok (cdr rows)) false))))
  (define string-array-ok (lambda (v) (and (is-array v) (strings-ok v))))
  (define nonempty-string-array-ok (lambda (v) (and (string-array-ok v) (not (is_null v)))))
  (define int-valued (lambda (v) (and (numberp v) (not (eq v (/ v 1))))))
  (define has-key (lambda (key obj) (if (is_null obj) false (if (pair-ok (car obj)) (if (string= key (car (car obj))) true (has-key key (cdr obj))) false))))
  (define record-ok (lambda (r) (and (object-ok r) (nonblank (assoc "record_id" r)) (nonblank (assoc "skill_id" r)) (nonblank (assoc "failure_origin" r)) (nonblank (assoc "outcome" r)))))
  (define records-valid (lambda (rows seen) (if (is_null rows) true (if (record-ok (car rows)) (if (member (assoc "record_id" (car rows)) seen) false (records-valid (cdr rows) (cons (assoc "record_id" (car rows)) seen))) false))))
  (define missing-if (lambda (ok field) (if ok (list) (list field))))
  (define replay-ok (lambda (v) (and (nonblank v) (if (starts-with "unavailable:" v) (or (boundary-ok "unavailable:" v) (boundary-ok "unavailable: " v)) true))))
  (define parent-ok (lambda (c) (and (has-key "parent_version" c) (or (json-null (assoc "parent_version" c)) (stringp (assoc "parent_version" c))))))
  (define matching (lambda (r c) (and (string= (assoc "skill_id" r) (assoc "skill_id" c)) (string= (assoc "failure_origin" r) (assoc "failure_origin" c)) (string= (assoc "outcome" r) (assoc "outcome" c)))))
  (define collect-matching (lambda (rows c) (if (is_null rows) (list) (if (matching (car rows) c) (cons (assoc "record_id" (car rows)) (collect-matching (cdr rows) c)) (collect-matching (cdr rows) c)))))
  (define verdict (lambda (v) (list (list "verdict" v))))
  (define incomplete (lambda (fields) (list (list "verdict" "incomplete_evidence") (list "missing_fields" fields))))
  (define route-owner (lambda (c) (list (list "verdict" "route_owner") (list "owner_route" (assoc "owner_route" c)))))
  (define draft-ready (lambda (count ids c) (list (list "verdict" "draft_ready") (list "recurrence_count" count) (list "source_record_ids" ids) (list "review_window_days" (assoc "review_window_days" c)) (list "recurrence_threshold" (assoc "recurrence_threshold" c)))))
  (if (not (and (is-array records) (object-ok cluster) (int-valued consecutive_empty_windows) (>= consecutive_empty_windows 0)))
      (verdict "invalid_alg4_input")
      (if (not (records-valid records (list)))
          (verdict "invalid_alg4_input")
          (let ((missing
                  (append
                    (missing-if (nonblank (assoc "cluster_id" cluster)) "cluster_id")
                    (missing-if (nonblank (assoc "skill_id" cluster)) "skill_id")
                    (missing-if (nonblank (assoc "failure_origin" cluster)) "failure_origin")
                    (missing-if (nonblank (assoc "outcome" cluster)) "outcome")
                    (missing-if (and (int-valued (assoc "recurrence_threshold" cluster)) (>= (assoc "recurrence_threshold" cluster) 2)) "recurrence_threshold")
                    (missing-if (and (int-valued (assoc "review_window_days" cluster)) (>= (assoc "review_window_days" cluster) 1)) "review_window_days")
                    (missing-if (nonempty-string-array-ok (assoc "supporting_excerpts" cluster)) "supporting_excerpts")
                    (missing-if (nonempty-string-array-ok (assoc "contrary_evidence" cluster)) "contrary_evidence")
                    (missing-if (member (assoc "owner_route" cluster) (list "skill" "tool/implementation" "capability-gap" "insufficient-evidence")) "owner_route")
                    (missing-if (nonblank (assoc "candidate_version" cluster)) "candidate_version")
                    (missing-if (parent-ok cluster) "parent_version")
                    (missing-if (nonblank (assoc "preserve" cluster)) "preserve")
                    (missing-if (nonblank (assoc "applicability" cluster)) "applicability")
                    (missing-if (nonblank (assoc "procedure" cluster)) "procedure")
                    (missing-if (nonblank (assoc "expected_effect" cluster)) "expected_effect")
                    (missing-if (nonblank (assoc "boundary" cluster)) "boundary")
                    (missing-if (replay-ok (assoc "replay_evidence" cluster)) "replay_evidence")
                    (missing-if (nonblank (assoc "missing_evidence" cluster)) "missing_evidence")
                    (missing-if (nonblank (assoc "commit_decision" cluster)) "commit_decision"))))
            (if (not (is_null missing))
                (incomplete missing)
                (let ((source-record-ids (collect-matching records cluster)))
                  (let ((recurrence-count (length source-record-ids))
                        (declared-gaps (assoc "missing_evidence" cluster)))
                    (let ((extra-gaps
                            (if (and (stringp declared-gaps) (not (string= declared-gaps "none")))
                                (list declared-gaps)
                                (list))))
                      (cond
                        ((>= consecutive_empty_windows 2)
                         (verdict "stop_no_recurring_clusters"))
                        ((< recurrence-count (assoc "recurrence_threshold" cluster))
                         (verdict "singleton_or_below_threshold"))
                        ((not (string= (assoc "owner_route" cluster) "skill"))
                         (route-owner cluster))
                        ((not (and (stringp (assoc "commit_decision" cluster)) (string= (assoc "commit_decision" cluster) "pending")))
                         (incomplete (append extra-gaps (list "commit_decision"))))
                        ((not (is_null extra-gaps))
                         (incomplete extra-gaps))
                        (t
                         (draft-ready recurrence-count source-record-ids cluster)))
                    )
                  )
                )
              )
            )
          )
        )
  )``
   - env: `{"records":[{"record_id":"<source record ID>","skill_id":"<skill ID>","failure_origin":"<classified origin>","outcome":"<recorded outcome>"}],"cluster":{"cluster_id":"<cluster ID>","skill_id":"<skill ID>","failure_origin":"<classified origin>","outcome":"<recorded outcome>","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["<supporting excerpt>"],"contrary_evidence":["<contrary excerpt or no-contrary-record-found note>"],"owner_route":"skill","candidate_version":"<candidate version>","parent_version":null,"preserve":"<preservation constraints>","applicability":"<where the candidate applies>","procedure":"<proposed procedure>","expected_effect":"<expected effect>","boundary":"<boundary and preservation limit>","replay_evidence":"<same-case replay receipt, or unavailable: reason>","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"ALG-4","case":"complete-recurring-draft","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r3","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"draft_ready","recurrence_count":3,"source_record_ids":["r1","r2","r3"],"review_window_days":7,"recurrence_threshold":2}}
     {"gate":"ALG-4","case":"singleton-remains-incident","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"singleton_or_below_threshold"}}
     {"gate":"ALG-4","case":"missing-evidence-is-incomplete","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"operator review-window record unreadable","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"incomplete_evidence","missing_fields":["operator review-window record unreadable"]}}
     {"gate":"ALG-4","case":"malformed-empty-object-evidence-is-incomplete","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r3","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":{},"commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"incomplete_evidence","missing_fields":["missing_evidence"]}}
     {"gate":"ALG-4","case":"missing-threshold-is-incomplete","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"incomplete_evidence","missing_fields":["recurrence_threshold"]}}
     {"gate":"ALG-4","case":"threshold-boundary-is-recurring","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"unavailable: no same-case harness is configured","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"draft_ready","recurrence_count":2,"source_record_ids":["r1","r2"],"review_window_days":7,"recurrence_threshold":2}}
     {"gate":"ALG-4","case":"null-unreadable-records-invalid","env":{"records":null,"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"invalid_alg4_input"}}
     {"gate":"ALG-4","case":"duplicate-record-ids-invalid","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"invalid_alg4_input"}}
     {"gate":"ALG-4","case":"nonmatching-records-excluded","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r3","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"different_outcome"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"draft_ready","recurrence_count":2,"source_record_ids":["r1","r2"],"review_window_days":7,"recurrence_threshold":2}}
     {"gate":"ALG-4","case":"wrong-owner-routes-to-owner","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"tool/implementation","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"route_owner","owner_route":"tool/implementation"}}
     {"gate":"ALG-4","case":"one-empty-window-below-stop","env":{"records":[],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":1},"expected":{"verdict":"singleton_or_below_threshold"}}
     {"gate":"ALG-4","case":"two-empty-windows-stop","env":{"records":[],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":2},"expected":{"verdict":"stop_no_recurring_clusters"}}
     {"gate":"ALG-4","case":"missing-contrary-evidence-is-incomplete","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":[],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"incomplete_evidence","missing_fields":["contrary_evidence"]}}
     {"gate":"ALG-4","case":"missing-replay-evidence-is-incomplete","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"","missing_evidence":"none","commit_decision":"pending"},"consecutive_empty_windows":0},"expected":{"verdict":"incomplete_evidence","missing_fields":["replay_evidence"]}}
     {"gate":"ALG-4","case":"nonpending-commit-decision-is-incomplete","env":{"records":[{"record_id":"r1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"},{"record_id":"r2","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass"}],"cluster":{"cluster_id":"c1","skill_id":"gemba-walk","failure_origin":"skill_contract","outcome":"false_pass","recurrence_threshold":2,"review_window_days":7,"supporting_excerpts":["recorded failure excerpt"],"contrary_evidence":["no contrary record found in the recorded window"],"owner_route":"skill","candidate_version":"2026-12-18.1","parent_version":null,"preserve":"human acceptance and incident history","applicability":"recurring skill-owned false passes","procedure":"revise the named step after acceptance","expected_effect":"the false pass is rejected","boundary":"no automatic edit or verdict","replay_evidence":"same-case replay receipt: replay-001","missing_evidence":"none","commit_decision":"accepted"},"consecutive_empty_windows":0},"expected":{"verdict":"incomplete_evidence","missing_fields":["commit_decision"]}}
     ```
8b. **Disposition C1+C2 without self-acceptance.** Only a recurring, complete, skill-owned `draft_ready` cluster may produce a human-editable draft card on the existing Gemba walk board through Proposal intake (or the single legacy board during migration); the card carries every cluster field plus ALG-4's derived count/source IDs and the actual review window and threshold. Never edit SKILL.md automatically and never create a second queue. `singleton_or_below_threshold` leaves the incident as an incident; `invalid_alg4_input` and `incomplete_evidence` report unknown with the named gaps; `route_owner` sends `tool/implementation` and `capability-gap` routes to their owning workstreams (and `insufficient-evidence` to evidence collection), not to a skill draft. Two consecutive windows without recurring clusters return `stop_no_recurring_clusters`: stop this sub-step and report the negative result. Before an edit, record the operator's implementation authorization on the card; reuse an existing grant while its scope still holds. ALG-4 never authenticates or replaces that authorization or human result acceptance. Cite the actual implementation commit once it exists; until then report uncommitted work, not committed completion. Accepted candidates use the existing experimentation MCP path (`experiment_propose` → `variant_register` (every arm before measurement) → `fitness_record` (baseline only, `seal_id=null`) → `experiment_seal` → `fitness_record` (post-seal, `seal_id=active`) → `final_evaluation_record` (disjoint held-out runs) → `selection_record` (after human review)) for efficacy comparisons; structural checks and these receipts are not efficacy evidence.
9. Present observed outcomes, operator feedback, issues, missing evidence, any `declared_assumptions` recorded on reviewed experiments (`lineage_read` fitness records) or goal judgments, and each proposal card to the operator. **Skill evaluation happens only here**, separately from the executing session. Wait for the operator's actual verdict; **record every evaluated skill's disposition via `record_skill_feedback`** (populating `operator_feedback` spans toward Curator S4's `label_validity_min_operator_samples` floor — default 3, paired with `label_validity_min_outcome_samples` = 5 — so label-validity divergence sensing has live data at gemba-walk cadence; PDCA-3) and on the proposal card with a cited observation. Batch the asks: one briefing for the whole walk, with a recommended disposition per card, so the operator can answer in a word — and under the standing grant (step 7), settled alert cards need no ask at all. Observed 2026-11-02: a fourteen-item per-card ask drew "this seems like stuff that should be automated"; the batched-plus-standing-grant form is the accepted correction. The operator holds proposal authority unless a scoped grant to the Curator is recorded on the card. As a standing question, sample a few decisions from the review window against the values charter's discernment test — does this make human life more human? (`kask/docs/architecture/core/magnifica-humanitas.md`) — and present any misfit as its own observation.
10. An accepted proposal or schema-evolution request is executed through an assigned or spawned agent from its card, with affected files, evidence and verification criteria recorded there. Move it to In Progress; attach the result, then move to Review. Verify through `kanban_task_verify` only after the operator or authorized Curator checks the predeclared work. An undecided or unverified card remains open for the next review. Before closing the review session, call `kanban_board_gate_summary` once (it carries the open-task activity flags and status counts for every board, computed server-side; no per-column `kanban_task_list` collation) and check the target condition via `lisp_eval` (`ALG-2`) over the summary as returned:
    - form: `(begin  (define is-array (lambda (v) (or (eq v (list)) (and (listp v) (not (is_null v))))))  (define text-of (lambda (row key) (if (and (listp row) (not (is_null row)) (stringp (assoc key row))) (assoc key row) "")))  (define count-of (lambda (row key) (if (and (listp row) (not (is_null row)) (numberp (assoc key row))) (assoc key row) -1)))  (define flag-of (lambda (row key) (if (and (listp row) (not (is_null row))) (assoc key row) false)))  (define review-name (lambda (nm) (or (string= nm "Gemba walk") (string= nm "Algedonic review"))))  (define find-review-boards (lambda (bs) (if (is_null bs) (list) (if (review-name (text-of (car bs) "name")) (cons (car bs) (find-review-boards (cdr bs))) (find-review-boards (cdr bs))))))  (define board-readable (lambda (b) (and (listp b) (not (is_null b)) (is-array (assoc "open_tasks" b)) (>= (count-of (assoc "status_counts" b) "done") 0) (= (count-of b "undecodable_tasks") 0))))  (define silent (lambda (rows) (if (is_null rows) (list) (if (flag-of (car rows) "has_activity") (silent (cdr rows)) (cons (text-of (car rows) "task_id") (silent (cdr rows)))))))  (define in-status (lambda (status rows) (if (is_null rows) (list) (if (string= (text-of (car rows) "status") status) (cons (car rows) (in-status status (cdr rows))) (in-status status (cdr rows))))))  (define review-boards (find-review-boards (if (is-array boards) boards (list))))  (define board (if (= (length review-boards) 1) (car review-boards) (list)))  (define unread (or (not (is-array boards)) (not (is-array undecodable_boards)) (not (is_null undecodable_boards)) (not (= (length review-boards) 1)) (not (board-readable board))))  (define rows (if (board-readable board) (assoc "open_tasks" board) (list)))  (define review-gap (silent (in-status "review" rows)))  (define open-gap (append (silent (in-status "backlog" rows)) (silent (in-status "ready" rows)) (silent (in-status "in_progress" rows))))  (list (list "verdict" (cond (unread "board_unread") ((and (is_null review-gap) (is_null open-gap)) "target_met") (t "gaps_remain"))) (list "review_without_observation" review-gap) (list "open_without_next_action" open-gap) (list "cards_read" (if unread 0 (+ (length rows) (count-of (assoc "status_counts" board) "done"))))))`
    - env: `{"boards": <kanban_board_gate_summary.boards verbatim; null when the call failed>, "undecodable_boards": <kanban_board_gate_summary.undecodable_boards verbatim; [] when absent>}`
    - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly; the observed cards' activity carries kind "comment"):
     ```lisp-receipts
     {"gate": "ALG-2", "case": "mixed-board-names-review-and-open-gaps", "env": {"boards":[{"board_id":"b","name":"Gemba walk","status_counts":{"backlog":1,"ready":0,"in_progress":1,"review":2,"done":1},"open_tasks":[{"task_id":"a","status":"review","has_activity":true},{"task_id":"b","status":"review","has_activity":false},{"task_id":"c","status":"backlog","has_activity":false},{"task_id":"d","status":"in_progress","has_activity":true}],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"gaps_remain","review_without_observation":["b"],"open_without_next_action":["c"],"cards_read":5}}
     {"gate": "ALG-2", "case": "ready-without-observation-is-an-open-gap", "env": {"boards":[{"board_id":"b","name":"Gemba walk","status_counts":{"backlog":0,"ready":1,"in_progress":0,"review":0,"done":0},"open_tasks":[{"task_id":"r","status":"ready","has_activity":false}],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"gaps_remain","review_without_observation":[],"open_without_next_action":["r"],"cards_read":1}}
     {"gate": "ALG-2", "case": "observed-review-and-open-in-progress-is-target-met", "env": {"boards":[{"board_id":"b","name":"Gemba walk","status_counts":{"backlog":0,"ready":0,"in_progress":1,"review":1,"done":0},"open_tasks":[{"task_id":"a","status":"review","has_activity":true},{"task_id":"d","status":"in_progress","has_activity":true}],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"target_met","review_without_observation":[],"open_without_next_action":[],"cards_read":2}}
     {"gate": "ALG-2", "case": "empty-board-is-target-met", "env": {"boards":[{"board_id":"b","name":"Gemba walk","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"target_met","review_without_observation":[],"open_without_next_action":[],"cards_read":0}}
     {"gate": "ALG-2", "case": "failed-read-is-board-unread", "env": {"boards":null,"undecodable_boards":[]}, "expected": {"verdict":"board_unread","review_without_observation":[],"open_without_next_action":[],"cards_read":0}}
     {"gate": "ALG-2", "case": "no-gemba-walk-board-is-board-unread", "env": {"boards":[{"board_id":"x","name":"Other","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"board_unread","review_without_observation":[],"open_without_next_action":[],"cards_read":0}}
     {"gate": "ALG-2", "case": "undecodable-tasks-is-board-unread", "env": {"boards":[{"board_id":"b","name":"Gemba walk","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":1}],"undecodable_boards":[]}, "expected": {"verdict":"board_unread","review_without_observation":[],"open_without_next_action":[],"cards_read":0}}
     {"gate": "ALG-2", "case": "undecodable-boards-is-board-unread", "env": {"boards":[],"undecodable_boards":[{"board_id":"b9","reason":"x"}]}, "expected": {"verdict":"board_unread","review_without_observation":[],"open_without_next_action":[],"cards_read":0}}
     {"gate": "ALG-2", "case": "legacy-review-board-is-target-met", "env": {"boards":[{"board_id":"old","name":"Algedonic review","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"target_met","review_without_observation":[],"open_without_next_action":[],"cards_read":0}}
     {"gate": "ALG-2", "case": "canonical-and-legacy-review-boards-are-unread", "env": {"boards":[{"board_id":"new","name":"Gemba walk","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0},{"board_id":"old","name":"Algedonic review","status_counts":{"backlog":0,"ready":0,"in_progress":0,"review":0,"done":0},"open_tasks":[],"undecodable_tasks":0}],"undecodable_boards":[]}, "expected": {"verdict":"board_unread","review_without_observation":[],"open_without_next_action":[],"cards_read":0}}
     ```
    - `board_unread`: a read failed, no review board exists, or canonical+legacy/duplicate review boards exist — report the backlog as unknown, not clear, and never select one to bypass the duplicate. `gaps_remain`: `review_without_observation` lists the Review cards with no activity at all (no comment carries a settling observation), `open_without_next_action` the Backlog/Ready/In Progress cards with none (no triage or decision was recorded) — return to step 3 for each named card. `target_met`: exactly one canonical or legacy review board is readable and every open card carries a recorded comment; whether that comment is the right observation or verdict is the operator's reading, not the gate's.

## Regression case

Receipt executed live (2026-10-01, batch-14 audit), read-only:

- SENSE phase board read: `kanban_board_list` returns the **Algedonic
  review** board (5 columns: Backlog / Ready / In Progress / Review /
  Done) — the shared worklist the skill documents, read without
  mutating it. A failed read would be reported as a visibility gap,
  never as an empty backlog.

The skill's oracle is the kanban tool receipts themselves (board reads,
column moves, `kanban_task_verify`) plus the four gates, which
`bash kask/scripts/check-skill-lisp-forms.sh` evaluates over the authored
forms (their `lisp-receipts` blocks beside the forms): `ALG-1` over `homeostatic` and `turning`
(`proceed`), `broken` and `wiring-closed` (`investigate_wiring`),
`unobserved` and an absent field (`unobserved`); `ALG-2` over a
`kanban_board_gate_summary` response whose Gemba walk board carries
commented and uncommented cards (`gaps_remain`), an all-commented or empty
board (`target_met`), a single legacy board (recognized during migration),
a canonical+legacy pair (`board_unread`), and missing or undecodable reads;
`ALG-3` over clean standing boards, done/tag-end/duplicate/over-cap sets,
a legacy standing board, a canonical+legacy duplicate pair, and null,
malformed, or undecodable reads; and `ALG-4` over a complete recurring
draft, singleton, missing evidence/threshold/contrary/replay evidence,
threshold equality, null records, duplicate IDs, nonmatching-record
exclusion, wrong-owner routing, and one versus two empty windows. These
are structural receipts, not efficacy evidence. The review never mutates
the board merely to produce a receipt.

## Skill-change evidence contract

Shared report forms for `create-skill`, `skill-maintenance`, and `gemba-walk`.
This is project machinery, not a new ontology or acceptance authority.
SEPIO assertion (`SEPIO:0000001`), evidence line (`SEPIO:0000002`), and
provenance (`SEPIO:0000058`, release 2023-06-13) supply the published senses;
`dcterms:identifier` (DCMI 2020-01-20) supplies the reference sense. The row
classes below are project distinctions, not an ontology-derived ranking.

### Use and authority

For a new skill or material skill change, keep these three forms in the
existing run report/manifest and attach them to the existing proposal card.
Do not make another queue, board, or acceptance protocol. The producer fills
observations, the follow-up verifier produces or rechecks their own evidence,
and the operator decides scope and acceptance. A prior stage's pass never
passes a later stage. An explicit non-applicability reason is not a pass.
Stop and report missing/contradictory evidence or an unbounded moving tree;
do not expand a documentation task into deployment, probes, or implementation.
Any efficacy comparison uses experimental-design, hypothesis-testing and the
experimentation MCP chain; structural fixtures/trials cannot establish it.

### A. Evidence ladder

Keep all five classes as separate rows, even when unrun. Each row has:
`evidence_id`, `class`, `stage`, `claim_ids`, `producer`, `oracle`,
`observed_at` (UTC or null with reason), `status`, `locator`, `sha256`
(file bytes, or null with reason), `observation`, `limitations`, and
`rechecks` (prior evidence IDs plus this stage's new observation).
Each linked claim has `claim_id`, exact text, scope, falsifier and oracle.
Use distinct statuses: `pass`, `fail`, `unknown`, `blocked`, `not_run`;
never coerce missing evidence to false or pass. Historical evidence retains
its producer/time/status and is labeled historical, not run this session.

| Class | Required content | Does not establish |
|---|---|---|
| source | Commit or uncommitted marker, diff hash and method, files and lines | Deployment or a test execution |
| deployment | Live skill resolution, alias warning, ontology and status readbacks where affected | Binary-to-HEAD identity or correctness |
| deterministic | Exact command/tool inputs, exit/result, complete log and counts; tests, Lisp receipts, renders | Live boundary behavior or efficacy |
| live_probe | Authorized negative/boundary input, response, expected result, side effects and cleanup read-back | All paths, efficacy or acceptance |
| human_acceptance | Exact ruling/decision locator, actor, scope, time and authority/grant | Acceptance outside that scope |

The human row distinguishes a scoped policy ruling from implementation
approval, a task verify receipt and native goal closure. A worker calling
`kanban_task_verify` is not proof of a human decision: cite the actual
operator decision or recorded scoped grant separately. Unknown acceptance
remains unknown. Goal closure, if involved, follows GOAL_INTERFACE.md and
the native human gate; none of these forms closes a goal or task.

### B. Read/write identity matrix

Record `identity_scope`, `ruling_ref`, `observed_at`, `source_evidence_ids`,
`live_evidence_ids`, and rows for the affected canonical, legacy, variant
and ordinary identities. If no identity behavior changes, record that scope
and a `not_applicable` reason rather than inventing aliases or probes.
Separate board names from skill IDs; a board name is not a skill alias.
Each row has `input`, `create`, `mermaid_import`, `nip100_import`, `rename`,
`read_identity`, `done_gate`, `nostr_export_protection`, `alias_warning`,
`evidence_ids`, and `limitations`. Every behavior cell states its scope,
expected result and source/test/live evidence IDs or `unknown`/`not_run`.
Use `not_applicable` only with a reason (e.g. skill alias warning for boards).
Distinguish proposed contract, inspected source, executed unit result and
live observation. Signed-import prerequisites are not name-validation proof.

Worked Gemba-board example, required when that identity is affected, not a
universal test for unrelated skills: the pinned operator ruling is that new writes trim and
ASCII-case-normalize/reserve `Gemba walk`; read-side identity remains exact.
Exact legacy `Algedonic review` is refused on new writes and protected on
existing reads. Populate cells from current code and that ruling, never the
superseded blanket variant wording. Include the mixed-case/whitespace live
duplicate-refusal receipt and exact-read unit assertions with their times;
mark historical runs as historical and unexecuted current tests `not_run`.
Changes to names/aliases require their own operator decision; this form does
not authorize migration or a new reserved identity. Unrelated changes do
not need to rerun or attach this example's historical probes.

### C. Stable-tree and cleanup receipts

Record before and after each validation stage, not merely once per report:
- `observed_at`, `head`, `branch` (or detached marker), `unstaged_sha256`,
  `staged_sha256`, exact diff commands, `modified_paths`, `untracked_paths`,
  per-path `numstat`, relevant source `mtimes` and content hashes. Hash relevant
  untracked/binary inputs separately; a diff hash alone does not cover them.
- `stage`, `start_at`, `end_at`, command/tool inputs, exit/result,
  complete `log_paths`/hashes, artifact paths/hashes and retention reasons.
- `board_ids_before`, `board_ids_after`, per-board status counts and
  undecodable counts from tool readbacks, plus protected historical-card
  inventory hashes before/after. Exclude only explicitly authorized proposal
  comments/deliverables; record their exact IDs/delta separately.
- `probe_board_id` (null with reason when no probe), deletion response,
  `tasks_deleted`, residual-board/task read-back and evidence IDs; never
  delete a historical board to obtain a clean receipt.
- `concurrent_edits_preserved`, ownership limits, authorized-change list,
  unexpected deltas and their disposition; no stash/reset/restore of others.

Tree status is `moving_tree` when HEAD, relevant bytes/mtimes, index or diff
hashes change; state the affected check's limitation, never stable-tree
verification. Equal endpoint hashes mean `endpoint_match`, not proof that
nothing changed transiently. Record monitoring gaps; a stable-tree claim
requires evidence covering the claimed interval, otherwise it is unknown.
Cleanup status is `complete`, `incomplete`, `unknown`, or `not_applicable`
with reason. For state that was created, complete requires its deletion
receipt, no probe residue on fresh read-back, and protected historical cards
unchanged. Board counts alone do not prove card-content preservation.
When no state was created, record the
empty created-state inventory and supporting readbacks instead of inventing
a deletion. Preserve cited evidence; list authorized keeps and reasons under
the canonical storage cleanup rule. A green suite cannot override a moving
tree or missing cleanup evidence.

## Registry Templates

This skill owns no registry templates — the worklist remains the Gemba
walk board and the kanban/curator tools. The shared contract section above
is bundled with this core skill; it is not a parallel worklist.

## Constraints

- A failed status/board/log/memory read remains an explicit visibility gap. The algedonic log approaching its cap triggers review, not deletion of the log.
- A memory-maintenance finding proposed from this review names the memory-architecture valve it replicates or adjusts (decay setting, distillation cadence, forgetting horizon, manual prune valve, alarm sensors) and reconciles the store's state against that valve — routine architecture behavior is not a finding (operator correction 2026-10-13).
