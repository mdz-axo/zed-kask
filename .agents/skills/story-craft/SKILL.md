---
name: story-craft
description: Author-directed fiction co-composition and editorial critique anchored in GOLEM v1.1, Flower & Hayes cognitive writing processes, Genette narrative discourse, Phelan character dimensions, Reza et al. agency-preserving co-writing (S1/S2/S4), and VeriForge mixed-initiative domain discovery. The author sets scope and accepts or rejects; the agent may plan, draft, contrast voices, and critique. Deterministic instruments surface prose and continuity signals; citation grounding and the accepted-edit path protect the author's control.
audience: user
dependencies: [writing-style, grounding-verify, composition-partner]
---

# Story Craft

Author-directed fiction co-composition, verisimilitude research, and
decoupled developmental critique. The author holds judgment and Final Say;
the agent provides non-constraining planning briefs, VeriForge-style domain
Knowledge Cards, side-by-side voice proposals, drafts at the delegated scope,
deterministic script/`lisp_eval` instruments, and line-cited editorial
observations.

## Reference models and ontological anchors

Every phase of this skill is grounded in published primary sources
(resolved under research run `0e8e030e223f8ce9`) and `zed-kask`'s
embedded ontology ladder (`onto_anchor` verified 2026-11-18):

- **GOLEM Ontology for Narrative and Fiction v1.1** (Pianzola et al.,
  2024, `doi:10.5281/zenodo.14911396`): `derived:narrative` (operator
  ruling 2026-10-13), `gc:G1_Character` (citing Jannidis, 2019),
  `gc:G4_Social_Relationship`, `gc:G7_Narrative_Sequence` (fabula vs.
  syuzhet), `gc:G9_Narrative_Unit`, `gc:G12_Setting`,
  `gc:G14_Narrative-Stoff`, `gc:G18_Textual_Feature`. Used **post-draft**
  for continuity and story-bible extraction (`corpus_extract_assertions`),
  never as a live drafting slot-filler.
- **SUMO / CSO anchors:** `sumo:Literature` (literary merit of
  `FictionalText` vs. mechanical plot), `cso:ontology`.
- **Bare-term anchors:** `narratology` and `plot` resolve on the derived rung
  (verified 2026-12-14); bare `focalization`, `fabula`, and `setting` return
  `resolution: null`. This skill proceeds without ontology tags for those terms
  and does not invent definitions or substitute categories. It addresses GOLEM
  via prefixed `gc:` URIs and `derived:narrative`.
- **Flower & Hayes (1981)** (`doi:10.58680/ccc198115885`): recursive
  *Planning*, *Translating*, *Reviewing*, and *Monitoring* — never mix
  Translating with Reviewing in one pass.
- **Genette (1980)** *Narrative Discourse* (Order, Duration/Ellipsis,
  Mood/Focalization, Voice).
- **Phelan (1989)** *Reading People, Reading Plots* (Mimetic, Thematic,
  and Synthetic dimensions of character — operationalizes "melt, don't
  map").
- **Reza et al. (2025)** (`arxiv.org/html/2504.12488v1`, PRISMA review
  of 109 HCI papers) & **Carrera et al. (CHI 2026)**
  (`doi:10.1145/3772318.3791952`): form-focused literary writers protect
  sentence-level Translation; default to **S4 Critical Feedback**, **S2
  Guided Exploration**, and **S1 Structured Guidance** with Suggestions
  (never silent overwrites), Final Say, Global AI Toggle (flow state),
  and Local AI Toggle (intentional rule-breaking).
- **Sun et al. (UIST 2026)** *VeriForge*
  (`programs.sigchi.org/uist/2026/program/content/262814`): AI takes
  initiative on latent domain-knowledge discovery (source-anchored
  Knowledge Cards); the author retains full initiative on narrative
  synthesis.
- **Disconfirming baseline (H-Null guardrails):** Doshi & Hauser
  (*Science Advances*, 2024, `doi:10.1126/sciadv.adn5290`) on voice
  homogenization and Chakrabarty et al. (CHI 2024,
  `doi:10.1145/3613904.3642731`) on LLM cliché/subtext weakness.

## When to Use

- Planning an episode or scene from a living author ledger (`FRAME.md` /
  `OUTLINE.md`) while preserving open story questions and melting
  exemplar resonances.
- Running a VeriForge-style **latent knowledge-gap** check for hard
  sci-fi, historical, or domain-grounded fiction; the author decides what
  enters the prose.
- Comparing two contrasting narrative registers or character voices
  side-by-side across distinct models/prompts as proposals the author may
  apply, reject, or discard.
- Running a **decoupled developmental critique** (Ellipsis, Melt-not-Map,
  Register/Focalization, Phelan Mimetic/Thematic balance, and
  anti-slop/rhythm) backed by deterministic scripts and `lisp_eval`
  gates.
- Running post-draft GOLEM continuity extraction across finished
  episodes.

## When NOT to Use

- General narrative or expository co-composition (structural planning,
  post-draft state extraction, line preservation) — use `co-composition`.
  This skill keeps fiction-specific verisimilitude research, voice
  contrast and ellipsis critique.
- Recomposition of technical documentation or single-voice centroid
  style transfer — use `writing-style`.
- Unattended one-shot story generation that bypasses author review — this
  skill never silently overwrites and preserves authorial agency.
- General factual claim verification for research reports — use
  `grounding-verify`.

## Initial and target condition

- **Initial condition:** a manuscript repository with an author decision
  ledger (e.g., `FRAME.md` / `OUTLINE.md`), an episode goal or drafted
  episode file, and optional deterministic check scripts (e.g.,
  `scripts/check_ledger.sh`, `scripts/slop_scan.sh`).
- **Target condition:** the requested phase completes with (a) zero
  unrequested overwrites of author prose, (b) `SC-2` citation grounding
  passing for every critique item, (c) prose and continuity instruments
  (`SC-1`, ledger checks) surfaced and dispositioned by the author, and
  (d) open story questions preserved untouched. The author declares
  convergence.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|---|---|---|
| Phase 1 — Plan (`episode-brief.j2`) | D render feeding P | `render_template` (D); author reviews brief and confirms open questions remain open (P) |
| Phase 2 — Domain Discovery (`knowledge-gaps.j2`) | P + D retrieval | `corpus_query` / `web_search` / `resolve_paper` primary sources (D); author chooses what enters prose (P) |
| Phase 3 — Voice Contrast (`voice-contrast.j2`, optional) | D render feeding P | `render_template` (D); author accepts, applies, rejects, or discards proposals (P); optional `writing-style` composition |
| Phase 4a — Deterministic Prose & Ledger Instruments | D | `check_ledger.sh`, `slop_scan.sh --json`, and `lisp_eval` instrument `SC-1` (advisory) |
| Phase 4b — Decoupled Editorial Critique (`ellipsis-audit.j2`) | D render feeding P + D gate | `render_template` (D); cross-family model critique (P) verified by `lisp_eval` citation gate `SC-2` (D) and author veto |
| Phase 5 — Converge & Continuity | P + D | Author declares convergence; post-draft `corpus_extract_assertions` (GOLEM v1.1) |

## PDCA Loop

```
Plan:  Phase 1 (episode-brief.j2) + Phase 2 (knowledge-gaps.j2, on demand)
Do:    Author drafts, or the agent drafts on request (Phase 3 voice contrast or direct drafting)
Check: Phase 4a (check_ledger.sh + slop_scan.sh + SC-1 instrument) → Phase 4b (ellipsis-audit.j2 + SC-2 grounding gate)
Act:   Phase 5 (author-declared convergence; author Final Say & Local Rule-Breaking Toggle; optional GOLEM continuity + memory_insert)
```

## Instructions

### Phase 0 — Prior context & mode selection

1. Call `curator_memory_recall` (or `curator_consult`) for prior craft
   rulings on the active manuscript so resolved authorial rules are
   respected.
2. Read the project's governing ledger (`FRAME.md`, `OUTLINE.md`, or
   equivalent) and confirm which phase the author wants: **Plan** (Phase
   1), **Knowledge Gaps** (Phase 2), **Voice Contrast** (Phase 3),
   **Editorial Critique** (Phase 4), or **Post-Draft GOLEM Continuity**
   (Phase 5). Draft when the author asks, at the scope they set.
 3. When the author asks for a nudge, next step, options, or a draft at any
    phase, delegate via the `skill` tool to `composition-partner`. Within an
    invited working session the agent may offer suggestions; honor a
    flow-state request until the author re-engages.

### Phase 1 — Plan (Flower & Hayes Planning + Genette Posture)

1. Render `story-craft/episode-brief` with `render_template` using this
   complete context shape. Write the following JSON object document to a UTF-8
   file and pass its path as `context_path`; do not pass the object itself as
   `context`. When using `context` instead, supply the complete JSON text string
   encoding the same object:

```json
{
  "episode_goal": "<string: episode number/title and core dramatic beat>",
  "frame_ledger": "<string: governing craft rules and resolved decisions from FRAME.md>",
  "discourse_posture": {
    "register": "notebook | communal | frame | braided | open",
    "pov": "old_man | young_woman | shared | open",
    "focalization": "internal | external | zero | open",
    "order": "chronological | analepsis | prolepsis | non_linear"
  },
  "exemplar_resonances": ["<string: exemplar vignette or text to melt, never map 1:1>"],
  "open_questions": ["<string: open story questions that MUST remain open>"]
}
```

2. Present the resulting brief (`scene_seed`, `sensory_anchors`,
   `melt_reminders`, `preserved_open_questions`) to the author as a
   starting sketch—never as a rigid checklist.

### Phase 2 — Domain Discovery (VeriForge Pattern, on demand)

1. When an outline or draft touches hard science, engineering, or
   historical specifics, first retrieve primary sources via
   `corpus_query`, `web_search`, or `resolve_paper`.
2. Render `story-craft/knowledge-gaps` with `render_template`. Write the following JSON object document to a UTF-8 file and pass its path as `context_path`; do not pass the object itself as `context`. When using `context` instead, supply the complete JSON text string encoding the same object:

```json
{
  "draft_excerpt": "<string: rough outline or drafted passage>",
  "genre_domain": "<string: e.g., hard science fiction / orbital engineering / 1970s-2040s>",
  "world_constraints": "<string: settled physical or historical rules from worldbuilding/>",
  "retrieved_sources": [
    {"title": "<string>", "source": "<string: URL, DOI, or local path>", "excerpt": "<string>"}
  ]
}
```

3. Deliver `knowledge_gaps`, source-anchored `knowledge_cards`, and
   `unverified_claims`. Do **not** rewrite the author's prose to insert
   the facts; the author decides what to weave in and what to leave in
   ellipsis.

### Phase 3 — Voice Contrast (S2 Guided Exploration, optional)

1. Only run when the author explicitly asks to compare two voices or
   registers (for example, `notebook` vs. `communal`, or two distinct
   local models such as `Arete-27B` vs. `Muse-Glimmer-30B` /
   `Gemma-4-26B-A4B`). If centroid-validated curated style transfer is
   requested, delegate to `skill` (`name: "writing-style"`).
2. Render `story-craft/voice-contrast` with `render_template`. Write the following JSON object document to a UTF-8 file and pass its path as `context_path`; do not pass the object itself as `context`. When using `context` instead, supply the complete JSON text string encoding the same object:

```json
{
  "beat_prompt": "<string: short scene beat or dialogue exchange to test>",
  "register_a": "<string: voice A posture, cadence, and lexical boundaries>",
  "register_b": "<string: voice B posture, cadence, and lexical boundaries>",
  "craft_constraints": ["<string: e.g., preserve ellipsis, no infodumps, no melodrama>"]
}
```

3. Present `proposal_a`, `proposal_b`, and `contrast_notes` side-by-side.
   The author may accept, apply, reject, or discard them. Apply a proposal
   to the manuscript only on the author's instruction, through the
   accepted-edit path.

### Phase 4 — Check (Deterministic Oracles First, Then S4 Critical Feedback)

#### Step 4a — Deterministic Prose & Ledger Oracles (D)

1. Run the repository's deterministic scripts via `terminal` when
   present:
   - `bash scripts/check_ledger.sh --json`
   - `bash scripts/slop_scan.sh <episode_path> --json`
2. Run **`lisp_eval` instrument `SC-1` (Prose Budget Report)** over the
   `slop_scan.sh` JSON metrics (adjusting `min_words`/`max_words` to the
   project's target band):
   - form: `(if (not (and (numberp words) (>= words 0) (numberp min_words) (> min_words 0) (numberp max_words) (>= max_words min_words) (numberp over_explanation_hits) (>= over_explanation_hits 0) (numberp filter_per_1k) (>= filter_per_1k 0) (numberp max_filter_per_1k) (>= max_filter_per_1k 0) (numberp monotony_runs) (>= monotony_runs 0) (numberp max_monotony_runs) (>= max_monotony_runs 0))) (list (list "pass" false) (list "error" "invalid_sc1_inputs")) (let ((len-ok (and (>= words min_words) (<= words max_words))) (over-ok (= over_explanation_hits 0)) (filter-ok (<= filter_per_1k max_filter_per_1k)) (mono-ok (<= monotony_runs max_monotony_runs))) (list (list "pass" (and len-ok over-ok filter-ok mono-ok)) (list "len_ok" len-ok) (list "over_explanation_ok" over-ok) (list "filter_ok" filter-ok) (list "monotony_ok" mono-ok))))`
   - env: `{ "words": <int>, "min_words": 900, "max_words": 1500, "over_explanation_hits": <int>, "filter_per_1k": <float>, "max_filter_per_1k": 12.0, "monotony_runs": <int>, "max_monotony_runs": 1 }`
   - receipts:
     ```lisp-receipts
     {"gate":"SC-1","case":"clean-draft-passes","env":{"words":1150,"min_words":900,"max_words":1500,"over_explanation_hits":0,"filter_per_1k":6.2,"max_filter_per_1k":12.0,"monotony_runs":0,"max_monotony_runs":1},"expected":{"pass":true,"len_ok":true,"over_explanation_ok":true,"filter_ok":true,"monotony_ok":true}}
     {"gate":"SC-1","case":"dirty-draft-fails","env":{"words":24,"min_words":900,"max_words":1500,"over_explanation_hits":1,"filter_per_1k":0.0,"max_filter_per_1k":12.0,"monotony_runs":0,"max_monotony_runs":1},"expected":{"pass":false,"len_ok":false,"over_explanation_ok":false,"filter_ok":true,"monotony_ok":true}}
     {"gate":"SC-1","case":"negative-words-refused","env":{"words":-5,"min_words":900,"max_words":1500,"over_explanation_hits":0,"filter_per_1k":6.2,"max_filter_per_1k":12.0,"monotony_runs":0,"max_monotony_runs":1},"expected":{"pass":false,"error":"invalid_sc1_inputs"}}
     {"gate":"SC-1","case":"non-numeric-words-refused","env":{"words":"abc","min_words":900,"max_words":1500,"over_explanation_hits":0,"filter_per_1k":6.2,"max_filter_per_1k":12.0,"monotony_runs":0,"max_monotony_runs":1},"expected":{"pass":false,"error":"invalid_sc1_inputs"}}
     ```
   - `{"pass": false, "error": "invalid_sc1_inputs"}` is a malformed-input refusal — fix the scanner inputs and re-run. All threshold results are **advisory signals** for the author; the instrument never blocks, and deliberate stylistic choices override the linter.

#### Step 4b — Decoupled Editorial Critique (P + D Citation Gate)

1. Render `story-craft/ellipsis-audit` with `render_template` (prefer a
   **different model family** than any model used in Phase 3 to avoid
   shared blind spots). Write the following JSON object document to a UTF-8
   file and pass its path as `context_path`; do not pass the object itself as
   `context`. When using `context` instead, supply the complete JSON text string
   encoding the same object:

```json
{
  "episode_text": "<string: full drafted episode text>",
  "episode_lines": ["<line 1 text>", "<line 2 text>"],
  "frontmatter_meta": {
    "episode": 1,
    "register": "notebook",
    "pov": "old_man",
    "year": 1976,
    "narrator_age": 4
  },
  "frame_rules": "<string: governing craft rules from FRAME.md>",
  "slop_scan_json": {
    "words": 0,
    "slop_hits": [],
    "filter_words": {"per_1k": 0.0},
    "sentences": {"monotony_runs": []}
  }
}
```

2. Produce the JSON critique (`one_line_pulse`, `ellipsis_cuts`,
   `melt_not_map_flags`, `register_and_character_notes`,
   `slop_and_rhythm_notes`). Every item in the four arrays MUST carry
   `line` (e.g., `"L14"`), `quote` (exact verbatim substring from the
   draft), and `observation` (cut-question or note — never an
   unrequested rewrite).
3. Run **`lisp_eval` gate `SC-2` (Citation Grounding Gate)** to verify
   every finding names an existing numeric `L<n>` line, quotes a span from
   that exact line, and carries a non-blank `observation`. `episode_lines`
   must be the exact line partition of `episode_text` (joining it with `\n`
   must reproduce `episode_text`); the gate generates canonical `L1..Ln`
   markers, so `Lx`, `L0`, out-of-range markers, and wrong-line quotes fail:
   - form:
     ```lisp
     (begin
       (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
       (define digit (lambda (n) (cond ((= n 0) "0") ((= n 1) "1") ((= n 2) "2") ((= n 3) "3") ((= n 4) "4") ((= n 5) "5") ((= n 6) "6") ((= n 7) "7") ((= n 8) "8") ((= n 9) "9") (t ""))))
       (define div10 (lambda (n) (if (< n 10) 0 (+ 1 (div10 (- n 10))))))
       (define mod10 (lambda (n) (if (< n 10) n (mod10 (- n 10)))))
       (define int->str (lambda (n) (if (< n 10) (digit n) (concat (int->str (div10 n)) (digit (mod10 n))))))
       (define marker-for (lambda (n) (concat "L" (int->str n))))
       (define line-at (lambda (marker n lines) (if (is_null lines) nil (if (string= marker (marker-for n)) (car lines) (line-at marker (+ n 1) (cdr lines))))))
       (define join-lines (lambda (xs) (if (is_null xs) "" (if (is_null (cdr xs)) (car xs) (concat (car xs) "\n" (join-lines (cdr xs)))))))
       (define all-strings (lambda (xs) (if (is_null xs) t (and (stringp (car xs)) (all-strings (cdr xs))))))
       (define safe-contains (lambda (needle haystack) (if (<= (length needle) (length haystack)) (string-contains needle haystack) false)))
       (define valid-item (lambda (item lines) (if (not (listp item)) false (let ((ln (assoc "line" item)) (qt (assoc "quote" item)) (obs (assoc "observation" item))) (if (not (stringp ln)) false (let ((line-text (line-at ln 1 lines))) (and (stringp line-text) (stringp qt) (not (string= "" qt)) (safe-contains qt line-text) (stringp obs) (not (string= "" obs)))))))))
       (define all-valid (lambda (xs lines) (if (is_null xs) true (and (valid-item (car xs) lines) (all-valid (cdr xs) lines)))))
       (and (is-array findings)
            (is-array episode_lines)
            (stringp episode_text)
            (all-strings episode_lines)
            (string= episode_text (join-lines episode_lines))
            (all-valid findings episode_lines)))
     ```
   - env: `{ "findings": <concatenated list of all critique items>, "episode_text": <raw episode body string>, "episode_lines": <exact line partition of episode_text, without newline terminators> }`
   - receipts:
     ```lisp-receipts
     {"gate":"SC-2","case":"grounded-finding-passes","env":{"findings":[{"line":"L1","quote":"which meant that","observation":"cut the explanation"}],"episode_text":"He paused, which meant that the room fell quiet.","episode_lines":["He paused, which meant that the room fell quiet."]},"expected":true}
     {"gate":"SC-2","case":"grounded-multiline-finding-passes","env":{"findings":[{"line":"L2","quote":"room fell quiet","observation":"keep the image"}],"episode_text":"He paused.\nHe paused, which meant that the room fell quiet.","episode_lines":["He paused.","He paused, which meant that the room fell quiet."]},"expected":true}
     {"gate":"SC-2","case":"fabricated-quote-fails","env":{"findings":[{"line":"L1","quote":"shadows danced","observation":"cut"}],"episode_text":"He paused, which meant that the room fell quiet.","episode_lines":["He paused, which meant that the room fell quiet."]},"expected":false}
     {"gate":"SC-2","case":"wrong-line-quote-fails","env":{"findings":[{"line":"L1","quote":"shadows danced","observation":"cut"}],"episode_text":"He paused, which meant that the room fell quiet.\nShadows danced.","episode_lines":["He paused, which meant that the room fell quiet.","Shadows danced."]},"expected":false}
     {"gate":"SC-2","case":"nonnumeric-marker-fails","env":{"findings":[{"line":"Lx","quote":"which meant that","observation":"cut"}],"episode_text":"He paused, which meant that the room fell quiet.","episode_lines":["He paused, which meant that the room fell quiet."]},"expected":false}
     {"gate":"SC-2","case":"out-of-range-line-fails","env":{"findings":[{"line":"L9","quote":"which meant that","observation":"cut"}],"episode_text":"He paused, which meant that the room fell quiet.","episode_lines":["He paused, which meant that the room fell quiet."]},"expected":false}
     {"gate":"SC-2","case":"bare-L-marker-fails","env":{"findings":[{"line":"L","quote":"which meant that","observation":"cut"}],"episode_text":"He paused, which meant that the room fell quiet.","episode_lines":["He paused, which meant that the room fell quiet."]},"expected":false}
     {"gate":"SC-2","case":"blank-observation-fails","env":{"findings":[{"line":"L1","quote":"which meant that","observation":""}],"episode_text":"He paused, which meant that the room fell quiet.","episode_lines":["He paused, which meant that the room fell quiet."]},"expected":false}
     {"gate":"SC-2","case":"missing-observation-fails","env":{"findings":[{"line":"L1","quote":"which meant that"}],"episode_text":"He paused, which meant that the room fell quiet.","episode_lines":["He paused, which meant that the room fell quiet."]},"expected":false}
     {"gate":"SC-2","case":"line-array-text-mismatch-fails","env":{"findings":[{"line":"L1","quote":"He paused","observation":"cut"}],"episode_text":"He paused.\nShadows danced.","episode_lines":["He paused.","Something else."]},"expected":false}
     {"gate":"SC-2","case":"non-list-findings-fails","env":{"findings":"bad","episode_text":"real text","episode_lines":["real text"]},"expected":false}
     ```
   - If `SC-2` returns `false`, drop or repair the ungrounded finding
     before showing the critique to the author.

### Phase 5 — Converge, Continuity & Learning (Act)

1. **Convergence is author-declared, with an autonomous bound.** There is no
   fixed review-pass cap, but the agent runs at most three review passes per
   cycle before stopping to ask the author whether to continue; the author may
   raise or lower that bound explicitly. Prose and continuity instruments
   inform the author; they never declare convergence or failure on their own.
   The author's Final Say is unchanged.
2. **Post-draft GOLEM continuity (optional, on finished episodes):**
   When the author approves a finished episode, run `corpus_chunk` →
   `corpus_tag_chunks` → `corpus_extract_assertions` to index
   `gc:G1_Character`, `gc:G4_Social_Relationship`, `gc:G7_Narrative_Sequence`,
   and `gc:G12_Setting` triples across episodes so accidental timeline
   contradictions are caught while intentional register gaps stay
   visible.
3. **Graph handoff (optional, author-approved):** when the author asks to
   refresh the graph from a finished episode, delegate the GOLEM triples to
   `composition-partner` Stage 4 (`--assertions`), carrying `generated_at`,
   `sources`, and each assertion's `source_path` when known. The partner owns
   assembly, the dry-run diff, skipped-predicate warnings, explicit author
   approval, and the approved write. Unsupported predicates are skipped;
   never invent graph semantics. Finished-episode provenance stays in those
   fields; never write the graph from the panel.
4. **Failure surfacing:** If any MCP tool call fails, call
   `curator_report_skill_use_issue` with `skill_name: "story-craft"`,
   the failing tool name, error, and `failure_origin`, then continue
   with available local scripts.

## Regression case

Receipts executed live via `lisp_eval`:
- `SC-1` dirty draft (`words: 24, min_words: 900, max_words: 1500, over_explanation_hits: 1, filter_per_1k: 0.0, max_filter_per_1k: 12.0, monotony_runs: 0, max_monotony_runs: 1`) → `pass: false` (`len_ok: false`, `over_explanation_ok: false`).
- `SC-1` clean draft (`words: 1150, min_words: 900, max_words: 1500, over_explanation_hits: 0, filter_per_1k: 6.2, max_filter_per_1k: 12.0, monotony_runs: 0, max_monotony_runs: 1`) → `pass: true`.
- `SC-2` grounded finding (`quote: "which meant that"` on `L1`, non-blank `observation`) → `true`; fabricated quote (`quote: "shadows danced"`) → `false`; a quote present only on another line → `false`.


## Registry Templates

| Template | Purpose |
|----------|---------|
| `episode-brief.j2` | Prepare a non-constraining episode brief from the project ledger, Genette discourse posture, and exemplar resonances to melt (never a 1:1 grid), keeping open story questions open. |
| `knowledge-gaps.j2` | Identify latent domain-knowledge gaps in a draft or outline (VeriForge pattern) and propose source-anchored Knowledge Cards for domain discovery without rewriting the author's prose. |
| `voice-contrast.j2` | Generate side-by-side beat proposals across two contrasting narrative registers or character voices (S2 Guided Exploration) for the author to accept, apply, reject, or discard. |
| `ellipsis-audit.j2` | Run a decoupled S4 critical-feedback pass over a drafted episode across Ellipsis, Melt-not-Map, Register/Focalization, Phelan Mimetic/Thematic balance, and Rhythm, returning line-cited observations and cut-questions only (never unrequested rewrites). |

To render a template, call `render_template` with the ref (e.g., `story-craft/ellipsis-audit`):
- `episode-brief.j2`: `episode_goal`, `frame_ledger`, `discourse_posture`, `exemplar_resonances`, `open_questions`
- `knowledge-gaps.j2`: `draft_excerpt`, `genre_domain`, `world_constraints`, `retrieved_sources`
- `voice-contrast.j2`: `beat_prompt`, `register_a`, `register_b`, `craft_constraints`
- `ellipsis-audit.j2`: `episode_text`, `episode_lines` (the exact line partition of `episode_text`; joining with `\n` must reproduce it), `frontmatter_meta`, `frame_rules`, `slop_scan_json`

## Constraints

- **Author agency & Final Say (Reza et al., 2025):** The agent may draft
  and revise at the author's delegated scope. Never silently overwrite an
  author's episode file; generated text is a proposal until accepted (per
  edit or by grant), and editorial findings are observations or
  cut-questions.
- **Author toggles:** Respect flow-state requests and intentional
  rule-breaking (author overrides of `slop_scan.sh` or `SC-1` are recorded
  as waived, never re-flagged as failures).
- **Melt, don't map:** Exemplars and GOLEM classes inform post-draft
  structure and loose resonance—never enforce 1:1 symbolic grids or
  inject formal ontology schemas into prose drafting prompts.
- **No ungrounded critique:** Every editorial finding must pass `SC-2`
  (existing numeric `L<n>` line + quote matched within that exact line +
  non-blank `observation`).
- **Author-declared convergence:** Autonomous review is bounded at three
  passes per cycle; the author decides whether to continue beyond that
  checkpoint and when the episode is done.
