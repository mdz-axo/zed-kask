---
title: "Prompt Enhance — Regression Cases & Historical Rulings"
audience: [developers, agents]
last_updated: 2026-11-30
version: "1.0.0"
status: "Active"
domain: "Composition"
mds_categories: [composition, lifecycle, trust]
---

# Prompt Enhance — Regression Cases & Historical Rulings

Extracted from `.agents/skills/prompt-enhance/SKILL.md` so test scenarios and historical incident logs stay referenceable without inflating the skill's runtime context window on every activation.

## Regression Cases

1. **Medium mixed request with one correction:**
   - Run a mixed request (e.g., improve a proof skill, check a finite invariant with `lisp_eval`, check an example with Lean, and decide which additions are useful) at `medium` effort.
   - Include a run whose Attempt 1 critic returns `rewrite_needed` (a `Gap` or `Prohibition` finding): verify it drives exactly one corrective rewrite (`rev-1.txt`) and one re-verify (`attempt_id: 2, kind: "correction"`).
   - Check that proposed checks remain explicitly marked unrun, critic findings are preserved verbatim in the delivered Change Log, and the delivered prompt matches the SHA-256 digest bound by `PE-State`.
2. **Low-effort `file` output:**
   - Single-pass classify + rewrite with `grill_verdict: "skipped"`, empty critic ratings/findings, and `output_path` reported only after a successful `write_file`.
3. **Verdict honesty:**
   - A `fail` or unresolved `rewrite_needed` verdict must remain visible at delivery and never be upgraded to `pass`.
   - `Partial` ratings with `Guardrail`/`Guideline` notes (zero `Gap`, zero `Prohibition`) deliver as `pass` with those notes surfaced verbatim in the Change Log.
4. **Post-delivery and mid-run user amendments:**
   - Agent-generated stylistic suggestions after one correction never reopen the loop.
   - An explicit user amendment starts a new invocation with a fresh `critique_runs: []`, a fresh one-digest `prompt_revisions`, and the prior rewrite as baseline; any admitted-but-undispatched attempt is voided with zero attempts consumed.
5. **Interruption delivery guarantee (operator ruling 2026-10-30):**
   - Any interruption during verify makes the next turn's first action the delivery of the last rewrite with the verify state honestly labeled.
6. **`PE-State` deterministic gate (`check-skill-lisp-forms --eval`):**
   - Verified via the inline `lisp-receipts` block beside `PE-State` in `.agents/skills/prompt-enhance/SKILL.md`: low skipped, initial admit, pending blocks concurrent dispatch, pass with all Solid, pass with Partial + Guardrail, pass rejected on Prohibition or Gap, correction admit on revision 1, stale revision 0 pass rejected for revision 1, failed retry, 3-attempt cap, high-tier escalation (`>=80% Solid`) and reprobe (`<40% Solid`, exclusive at 40%).
   - Execute the gate from an `awk`-extracted file, never from a model-pasted `lisp_eval` string. The CLI's optional `MAX_STEPS MAX_DEPTH` arguments carry the required `2000000 1024` budget; a regression fixture proves the default 100,000-step ceiling fails where the explicit budget succeeds.
7. **`clarify_first` delivery shape:**
   - When critical functional intent is missing or untestable, the invocation
     returns 2–4 `clarifying_questions` with
     `delivery_verdict: "clarify_first"` and stops. No `enhanced_prompt` is
     emitted and no rewrite, verify, or write runs. The user's answer starts a
     new invocation; the delivery guarantee's enhanced-prompt rule is not
     silently applied to this exception.

## Historical Rulings

- **2026-10-19 (Lockout run):** Keep all working artifacts under `~/Documents/zk-data/skills/prompt-enhance/{date}-{run}/`; never write scratch files to `.agents/skills/prompt-enhance/`. Pass `context_path` (absolute path) whenever a `render_template` context exceeds ~2 KB. Stop after 3 consecutive identical tool failures and deliver the last rewrite with the blocker labeled.
- **2026-10-23 (`max_steps`):** `PE-State` requires a 2,000,000-step ceiling so valid multi-attempt ledgers never trip the 100,000 default. Since 2026-12-04 this is passed to the file-backed `check-skill-lisp-forms --eval` as `MAX_STEPS`, not by pasting the form into `lisp_eval`.
- **2026-10-30 (Delivery guarantee & digest binding):** Every terminal state delivers an enhanced prompt (with verify state honestly labeled), except the explicit `clarify_first` shape: 2–4 discriminating `clarifying_questions` with `delivery_verdict: "clarify_first"`, no rewrite/verify/write. `PE-State` binds 64-char SHA-256 digests of `revisions/rev-<n>.txt` rather than full prompt texts.
- **2026-11-29 (Efficiency audit):** Retired `raw-shape.jq` (replaced `null` sentinels with explicit `action: "admit" | "settle"`), retired `enhance-output-render.j2` (direct final Markdown delivery), dropped `proxy_eval_set`, collapsed classify+rewrite for `low` and `medium`/`rewrite_only`, and gated Attempt 2 corrections on `Prohibition`/`Gap` findings only.
- **2026-12-04 (Transcription root cause):** A live `PE-State` `parse error: unexpected ')'` was root-caused to one extra `)` in the model-emitted `pe-ok` definition; the verbatim extracted file passed both `hkask_lisp` and the real `lisp_eval` tool path. `PE-State` now executes from an `awk`-extracted file via `check-skill-lisp-forms --eval` with explicit budget arguments. Never paste the gate into `lisp_eval`.
