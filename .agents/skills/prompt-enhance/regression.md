---
title: "Prompt Enhance — Regression Cases & Historical Rulings"
audience: [developers, agents]
last_updated: 2026-12-21
version: "1.1.0"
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
   - Check that proposed checks remain explicitly marked unrun, critic findings are preserved verbatim in the delivered Change Log, and the delivered prompt matches the current SHA-256 digest bound by `PE-State` and `PE-Intent`.
2. **Low-effort `file` output:**
   - Single-pass classify + rewrite followed by exactly one intent-focused decoupled review and both `PE-State` and `PE-Intent`; no low-tier correction and no `skipped` verdict.
   - `output_path` is reported only after both gates pass and `write_file` succeeds. A failed or unrun review returns the original prompt and writes no enhanced-output file.
3. **Verdict honesty:**
   - A `fail` or unresolved `rewrite_needed` verdict must remain visible at delivery and never be upgraded to `pass`.
   - Delivery as `pass` requires the current-revision decoupled intent review, `PE-State`, and `PE-Intent` all to pass.
   - Unrelated `Partial` ratings with `Guardrail`/`Guideline` notes (zero `Gap`, zero `Prohibition`) may deliver as `pass` with those notes surfaced verbatim. Source/reference omissions and unsupported or blocking additions are always `Prohibition`, never polish.
4. **Post-delivery and mid-run user amendments:**
   - Agent-generated stylistic suggestions after one correction never reopen the loop.
   - An explicit user amendment starts a new invocation over the ORIGINAL prompt plus the amendment, with fresh `critique_runs: []`, a fresh one-digest `prompt_revisions`, rebuilt source delimiters, intent ledger, and reference set, and new independent review plus both gates; any admitted-but-undispatched attempt is voided with zero attempts consumed. Prior verdicts are provenance, never inherited passes.
5. **Fail-closed interruption and verification delivery (operator direction 2026-12-21):**
   - Any interruption or failed, pending, blocked, stale, exhausted, or unrun verification makes the next turn's first action delivery of the ORIGINAL prompt with findings and `intent_check_failed` or `verification_not_run` as applicable. The last rewrite is never delivered or written as enhanced output.
6. **`PE-State` deterministic gate (`check-skill-lisp-forms --eval-files`):**
   - Verified via the inline `lisp-receipts` block beside `PE-State` in `.agents/skills/prompt-enhance/SKILL.md`: low initial admit, low current-review pass, low failure returning the original, pending blocks concurrent dispatch, pass with all Solid, pass with Partial + Guardrail, pass rejected on Prohibition, Gap, or missing/non-passing current `intent_review`, correction admit on revision 1, stale revision 0 pass rejected for revision 1, failed retry, 3-attempt cap, high-tier escalation (`>=80% Solid`) and reprobe (`<40% Solid`, exclusive at 40%).
   - Execute the gate from an `awk`-extracted file, never from a model-pasted `lisp_eval` string. The CLI's optional `MAX_STEPS MAX_DEPTH` arguments carry the required `4000000 1024` budget; `--eval-files` also reads the environment ledger from a file. Regression fixtures prove the default 100,000-step ceiling fails where the explicit budget succeeds, the old 2,000,000-step ceiling fails where the doubled gate budget succeeds, and file-backed source/environment inputs above the public caps pass only within the doubled gate caps.
7. **`PE-Intent` deterministic source-intent gate (`check-skill-lisp-forms --eval-files`):**
   - Receipts cover canonical source plus non-binding clarification, alternate recorded delimiters, removed source goal, reference absent from the source/enhanced evidence, unauthorized or forged binding authorization, listed addition text omitted from the enhanced prompt, invented ledger excerpts, inside-delimiter injection, stale intent review, and empty ledger. A current independent `intent_review` and current digest are required.
   - The gate checks the exact canonical source-plus-ordered-additions envelope, recorded delimiter shape, listed references and ledger excerpts in both prompts, addition shape and binding authorization excerpts, and digest binding. Exact equality rejects inside-delimiter injection and unlisted, reordered, or altered additions. It does not prove delimiter collision freedom, reference/ledger completeness, or semantic equivalence; the independent critic checks those at every tier.
8. **Source-intent regression fixtures:**
   - Goal replacement, task/deliverable deletion, URL/path/identifier alteration, omitted reference metadata, unlisted additions, and unsupported blocking additions must fail and return the original.
   - A source-derived non-binding clarification passes with provenance; an explicitly user-authorized binding addition passes only with its exact authorization excerpt in the original prompt.
   - Missing critical intent uses `clarify_first`, never an invented goal. Source text containing the default delimiters uses recorded collision-free alternate delimiters checked by the independent critic; the canonical gate has a positive alternate-delimiter receipt.
9. **`clarify_first` delivery shape:**
   - When critical functional intent is missing or untestable, the invocation
     returns 2–4 `clarifying_questions` with
     `delivery_verdict: "clarify_first"` and stops. No `enhanced_prompt` is
     emitted and no rewrite, verify, or write runs. The user's answer starts a
     new invocation. Original-plus-findings delivery applies only to failed or unrun verification after rewriting, not to `clarify_first`.

10. **Enriched `task_graph` plans:**
   - A complete node carries `id`, short `title`, specific `action`, non-empty `inputs_or_context`, `d_p_mode`, a `depends_on` array, nullable `reference_model_id`, `verification_oracle`, and equal-length `failure_modes`/`mitigations` arrays with nonblank paired entries. The decoupled critic accepts it and `unfold_plan` accepts the extra JSON fields while validating graph structure.
   - Missing `action`, `inputs_or_context`, or `verification_oracle`, or a named failure mode without its paired mitigation is a critic `Gap`. Invalid acyclicity, duplicate IDs, unknown dependencies, or the item cap remains an `unfold_plan` failure, not a critic substitute.
   - When the analytical profile is active, Methodology uses the same plan rows; a second, inconsistent plan is a `Gap`.
11. **Opt-in analytical output shape:**
   - Explicit `output_shape=analytical_task_architect` emits one dedicated first additions row with exact `source_basis: "output_shape=analytical_task_architect"`, `binding: false`, `user_authorized: true`, and exactly the five approved headings in order. `PE-Intent` still requires the exact canonical source-plus-ordered-additions envelope.
   - Default and legacy invocations without `output_shape` resolve to `canonical` and do not gain the five-section block. Missing, extra, or reordered headings within the dedicated row, a second plan, or an unprovenanced additional row is a critic `Gap`.
   - The profile authorizes formatting only. A persona, requirement, acceptance criterion, or other binding addition justified only by `output_shape` is a `Prohibition`; binding additions still need exact authorization in the original prompt.
12. **Assumption boundary:**
   - A non-critical ambiguity may proceed with an explicitly labeled inferred, non-binding assumption. Presenting it as a source fact or binding requirement is a `Prohibition`; leaving it undocumented is a `Gap`.
   - Critical missing or untestable intent still returns `clarify_first` with 2–4 discriminating questions and no rewrite, verify, or write. An actionable default may not invent the critical goal.
13. **Compatibility and evidence limits:**
   - Render classify, rewrite, and verify contexts with and without the new optional fields; omitted fields resolve to `canonical`, and existing source-intent and fail-closed behavior is unchanged.
   - `rewrite_only` keeps `unfolded_plan: []` in intent evidence, critic context, and the rewrite output example; `inquiry` and `task_graph` supply populated rows. Low-tier review still applies any selected enriched-plan, output-shape, and assumption-provenance checks.
   - These are structural regression fixtures and render/DAG probes, not evidence of improved enhancement efficacy. Any variant or efficacy comparison requires the experimentation MCP workflow.

## Historical Rulings

- **2026-10-19 (Lockout run):** Keep all working artifacts under `~/Documents/zk-data/skills/prompt-enhance/{date}-{run}/`; never write scratch files to `.agents/skills/prompt-enhance/`. Pass `context_path` (absolute path) whenever a `render_template` context exceeds ~2 KB. Stop after 3 consecutive identical tool failures and deliver the last rewrite with the blocker labeled. **Superseded 2026-12-21:** failures now return the original prompt with `verification_not_run`; the last rewrite is diagnostic evidence only.
- **2026-10-23 (`max_steps`):** `PE-State` requires a 2,000,000-step ceiling so valid multi-attempt ledgers never trip the 100,000 default. Since 2026-12-04 this is passed to the file-backed `check-skill-lisp-forms --eval` as `MAX_STEPS`, not by pasting the form into `lisp_eval`. **Superseded 2026-12-21:** the repository skill-gate ceiling doubles to 4,000,000 steps, with 128 KiB form source and 2 MiB environment JSON admitted through `--eval-files`; the public `lisp_eval` ceilings remain unchanged.
- **2026-10-30 (Delivery guarantee & digest binding):** Every terminal state delivers an enhanced prompt (with verify state honestly labeled), except the explicit `clarify_first` shape: 2–4 discriminating `clarifying_questions` with `delivery_verdict: "clarify_first"`, no rewrite/verify/write. `PE-State` binds 64-char SHA-256 digests of `revisions/rev-<n>.txt` rather than full prompt texts. **Superseded 2026-12-21:** failed or unrun verification returns the original prompt; digest binding is retained and `PE-Intent` added.
- **2026-12-21 (First source-intent safety repair):** every tier requires independent intent review, `PE-State`, and `PE-Intent`; the complete source and all references are preserved verbatim in a canonical recorded-delimiter envelope; additions are ordered, listed, and require provenance plus explicit authorization when binding; failed or unrun verification returns the original and writes no enhanced artifact; amendments revalidate original plus amendment.
- **2026-12-21 (Complex-ledger gate capacity):** a valid high-effort revision exhausted `PE-Intent` at 2,000,000 steps after the independent critic and `PE-State` passed. The repository gate runner gains a separate ceiling of 4,000,000 steps, 128 KiB form source, and 2 MiB environment JSON, plus `--eval-files` for ledgers too large for argument strings. Fail-closed delivery and every semantic check remain unchanged; public `lisp_eval` admission limits are not raised.
- **2026-11-29 (Efficiency audit):** Retired `raw-shape.jq` (replaced `null` sentinels with explicit `action: "admit" | "settle"`), retired `enhance-output-render.j2` (direct final Markdown delivery), dropped `proxy_eval_set`, collapsed classify+rewrite for `low` and `medium`/`rewrite_only`, and gated Attempt 2 corrections on `Prohibition`/`Gap` findings only.
- **2026-12-04 (Transcription root cause):** A live `PE-State` `parse error: unexpected ')'` was root-caused to one extra `)` in the model-emitted `pe-ok` definition; the verbatim extracted file passed both `hkask_lisp` and the real `lisp_eval` tool path. `PE-State` now executes from an `awk`-extracted file via `check-skill-lisp-forms --eval` with explicit budget arguments. Never paste the gate into `lisp_eval`.
