---
name: co-composition
description: Author-directed co-composition for narrative fiction and expository prose, anchored in GOLEM v1.1 post-draft story/document state, Flower & Hayes recursive writing processes, Mann & Thompson RST, Genette narratology, Phelan character dimensions, Williams cohesion, and Leech & Short stylistics. The author sets scope and accepts or rejects edits; the agent may plan, draft, revise, and extract state at any delegated scope. Deterministic gates protect privacy, human-authored lines, and the accepted-edit path; continuity and craft instruments stay advisory.
audience: user
dependencies: [writing-style, composition-partner]
---

# Co-Composition

Human-in-the-loop co-composition and iterative revision across narrative
fiction and expository/rhetorical writing. Rather than autonomous one-shot
generation or rigid pre-drafting ontology slots, this skill separates
voice-first human drafting from **(1) non-constraining structural planning**,
**(2) post-draft GOLEM v1.1 Markdown/YAML state extraction** (preserving all
human-authored lines verbatim), and **(3) decoupled craft review** with
deterministic continuity checks via `lisp_eval`.

## Reference models and ontological anchors

Grounded in primary sources resolved under research run `94248e2666131fad`
and `hkask-bridge-ontology` derived rulings (2026-10-13 and 2026-11-18):

- **GOLEM Ontology for Narrative and Fiction v1.1** (Pianzola et al., 2024,
  versioned TTL `https://ontology.golemlab.eu/releases/v1-1/golem_v1-1.ttl`
  (`dcterms:hasVersion "1.1.0"`; bibliographic
  `doi:10.5281/zenodo.14911392`); *Humanities* 14(10):193, 2025,
  `doi:10.3390/h14100193`): `derived:narrative`, `gc:G1_Character`,
  `gc:G4_Social_Relationship`, `gc:G7_Narrative_Sequence` (fabula vs.
  syuzhet), `gc:G9_Narrative_Unit`, `gc:G12_Setting`,
  `gc:G13_Narrative_Location`, `gc:G16_Object`. Used **post-draft** for
  story/document state and continuity checks, never as a drafting slot-filler.
- **Derived domain anchors (`derived.rs`, operator ruling 2026-11-18):**
  `literary_composition` (disambiguated from MovieLabs `omc:Composition`),
  `narratology`, `storytelling`, `rhetoric`, `prose`, `plot`.
- **Composition & Rhetoric:** Flower & Hayes (1981,
  `doi:10.58680/ccc198115885`) recursive Planning / Translating / Reviewing;
  Mann & Thompson (1988, `doi:10.1515/text.1.1988.8.3.243`) Rhetorical
  Structure Theory; Swales (1990) Genre Analysis.
- **Prose Craft:** Leech & Short (2007/2013,
  `doi:10.4324/9781315835525-17`) *Style in Fiction* (mind style, speech/thought
  presentation); Williams (1990) *Style: Toward Clarity and Grace*
  (topic/stress cohesion).
- **Character & Narratology:** Phelan (1987, summarized in Jannidis, 2012)
  mimetic/thematic/synthetic triad and Phelan (1989,
  `doi:10.5860/choice.27-0782`) character progression; Genette (1980,
  *Narrative Discourse: An Essay in Method*, trans. Jane E. Lewin, Cornell
  University Press, ISBN 9780801410994,
  `https://cornellpress.cornell.edu/book/9780801410994/narrative-discourse/`)
  (Order, Duration, Frequency, Mood/Focalization, Voice); Greimas Actantial
  Model.
- **Empirical Co-Writing Guardrails:** Mirowski et al. (CHI 2023,
  `doi:10.1145/3544548.3581225`) on top-down formulaic drift; Agarwal, Naaman,
  & Vashistha (CHI 2025, `doi:10.1145/3706598.3713564`) on Western stylistic
  homogenization; Chakrabarty, Laban, & Wu (CHI 2025,
  `doi:10.1145/3706598.3713559`) on mitigating AI idiosyncrasies through
  iterative human-directed edits; Motif (CodeByAshton, 2026) post-chapter
  human-line-preserving Markdown sync pattern.

## Initial and target condition

- **Initial condition:** A human-authored brief, outline, or draft
  chapter/section, its composition `mode` (`fiction` or `expository`), and an
  optional Markdown/YAML codex or state folder.
- **Target condition:** Zero private-context leaks (`CC-4`), 100% verbatim
  preservation of human-authored codex lines (`CC-2`), well-formed accepted
  edits (`CC-5`) applied only through the unique-match path, continuity and
  craft findings surfaced with the author's disposition (`CC-1` and review
  instruments), and author-declared convergence. The agent may draft or revise
  at any scope the author delegates.

## When to Use

- Co-composing multi-chapter fiction or multi-section essays/reports where
  long-range entity, timeline, or argumentative continuity matters.
- Extracting post-draft GOLEM-aligned state (characters, locations,
  relationships, epistemic knowledge) into human-editable Markdown without
  overwriting human notes.
- Running a decoupled craft review grounded in published composition,
  stylistics, character, and narratology models.

## When NOT to Use

- Pure curated author-voice transfer ("rewrite this in Hemingway") — use
  `writing-style` directly (this skill delegates there when a curated voice is
  requested).
- Hard sci-fi/historical VeriForge latent knowledge-gap research or
  fiction-specific ellipsis audits — use `story-craft`.
- Unattended one-shot book or essay generation that bypasses author review.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|---|---|---|
| Stage 0 — Anchor & mode setup | D | `onto_anchor` (verifies `literary_composition` / `derived:narrative` / `gc:` URIs) |
| Stage 1 — Plan structure (`plan-structure.j2`) | D render feeding P | `render_template` (D); structural plan critiqued by the human author (P) |
| Stage 2 — Author-directed drafting / optional `writing-style` delegation | P (+ D centroid if delegated) | Author sets scope and accepts or rejects; `writing-style` centroid distance when invoked |
| Stage 3 — Post-draft GOLEM state + continuity extraction (`extract-state.j2`) | D render feeding P | `render_template` (D); `CC-1` continuity instrument and `CC-2`/`CC-4` control gates in `lisp_eval` (D) |
| Stage 4 — Continuity, preservation & context gates (`CC-1` advisory; `CC-2`, `CC-4`, `CC-5` blocking) | D | `lisp_eval` plus the `edit_file` ambiguous-match oracle for accepted edits |
| Open-thread report (advisory) | D | `lisp_eval` over `thread_updates`; never blocks |
| Stage 5 — Decoupled craft review (`craft-review.j2`) | D render feeding P | `render_template` (D); local edits accepted or rejected by the author (P) |
| Convergence | P | Author declares done; at most three agent-run revision/review passes per cycle before an author checkpoint |

## Instructions

Follow Flower & Hayes's recursive model: any stage may be entered directly
when the author already holds earlier artifacts, but never mix drafting
(Stage 2) with post-draft state extraction (Stage 3) or critique (Stage 5) in
a single unseparated pass.

### Stage 0 — Anchor & Prior Context

1. Confirm `mode` (`fiction` or `expository`) and check prior project context
   with `curator_memory_recall` (if an entity key exists) or read the author's
   existing Markdown codex notes via `read_file`.
2. Resolve active domain terms with `onto_anchor` (e.g., `literary_composition`,
   `narrative`, `gc:G1_Character`, `gc:G7_Narrative_Sequence`) when anchoring
   structural claims. Never conflate `omc:Composition` with written
   composition.
3. Privacy preflight (before any render): extract every
   `<!-- human-private -->` … `<!-- /human-private -->` block from the current
   codex into `private_blocks`, remove the blocks from any notes passed to a
   template (leave a `<!-- human-private blocks omitted -->` placeholder), and
   keep the original codex for the final write. Before every
   `render_template` call in any stage, concatenate all **unescaped** string
   values (including every array element) from the exact context object into
   `rendered_context` (joined by `\n` — do not JSON-escape `rendered_context`,
   because JSON escaping turns `\n` and `"` into `\\n` and `\\"` and would
   hide multiline or quoted `private_blocks` from `string-contains`), and run
   Gate `CC-4` (below); if it returns `false`, stop — do not render or write.

### Stage 1 — Non-Constraining Structural Plan (Optional / Recursive)

1. Call `render_template` with `template_ref: "co-composition/plan-structure"`
   and this complete context as a JSON text string:
   ```json
   "{\"mode\": \"fiction\", \"author_brief\": \"<author's premise, scene goal, or thesis>\", \"existing_state_summary\": \"<compact summary of relevant prior chapters/sections, or 'none'>\", \"active_constraints\": [\"<genre, audience, POV, or length constraint>\"]}"
   ```
2. Present the `structural_plan`, `open_questions`, and
   `divergent_alternatives` to the author for selection before drafting.

### Stage 2 — Author-Directed Drafting (Voice-First)

1. The author sets the drafting scope: they may draft themselves, ask the
   agent for a passage, or delegate a scene or section. Agent drafts are
   proposals until accepted (per edit or by grant). Keep drafting context
   lean—supply only the active scene's mentioned entities and current-chapter
   state slice, not full ontology schemas or exhaustive codex dumps.
2. When the author requests a curated literary voice (`hemingway`, `woolf`,
   `agatha-eliot`, `jane-wilde`, `ulysses-s-twain`), delegate via the `skill`
   tool to `writing-style`.
3. When the author asks for a nudge, next step, options, or a draft, delegate
   via the `skill` tool to `composition-partner`. Within an invited working
   session the agent may offer suggestions; honor a flow-state request until
   the author re-engages.

### Stage 3 — Post-Draft GOLEM State + Continuity Extraction

1. After a chapter or section draft is written, refresh the Stage 0 privacy
   preflight over the current codex so `private_blocks` and the sanitized
   notes are current before extracting state.
2. Collect human-authored lines from the sanitized notes into
   `human_authored_lines`. Never collect a line from a `private_blocks` entry,
   and never pass `private_blocks` to a template.
3. Build the complete render context object for `co-composition/extract-state`
   (`chapter_or_section_id`, `draft_text`, `existing_codex_notes`, and
   `human_authored_lines`), concatenate all of its **unescaped** string values
   (and array elements) joined by `\n` as `rendered_context`, and run Gate
   `CC-4` (below) over it before serializing `context` for `render_template`.
   The same pre-render rule applies to every Stage 1 and Stage 5 render: the
   gate sees every unescaped field of the exact context, not a sanitized
   subset or JSON-escaped string. If it returns `false`, stop; do not render
   or write.
4. Call `render_template` with `template_ref: "co-composition/extract-state"`
   and this complete context as a JSON text string:
   ```json
   "{\"chapter_or_section_id\": \"ch-02\", \"draft_text\": \"<finished chapter or section text>\", \"existing_codex_notes\": \"<sanitized Markdown codex content, or ''>\", \"human_authored_lines\": [\"<exact human-typed line to preserve verbatim>\"]}"
   ```
5. Present `entity_updates`, `relationship_updates`, `timeline_entries`,
   `fact_updates`, `thread_updates`, `continuity_debts`, the advisory
   open-thread report, and the proposed codex diff to the author. The author
   accepts or rejects the AI-synced additions. `thread_updates` and
   `continuity_debts` are advisory: the author decides whether an open thread
   or debt needs action. They never block a write.
6. For larger multi-chapter corpora stored in SQLCipher, optionally run
   `corpus_extract_assertions` (which emits GOLEM predicates for narrative
   chunks) to cross-check long-range assertions.
7. **Graph handoff (optional, author-approved):** when the author asks to
   refresh the graph, delegate the accepted Stage 3 extraction to
   `composition-partner` Stage 4 (`--extraction`). Omit `continuity_debts` and
   `epistemic_references` — they are advisory, not graph state. Stage 3 step 2's
   private-block removal is a precondition. `composition-partner` owns
   assembly, the dry-run diff, explicit author approval, the approved write,
   stable ids, and panel behavior; never write the graph from the panel.

### Stage 4 — Continuity, Preservation & Context Gates (`CC-1` advisory; `CC-2`, `CC-4`, `CC-5` blocking)

1. **Instrument `CC-1` (D — Epistemic-leak report):** Compute via `lisp_eval`
   whether every `(character, fact, chapter_index)` in `epistemic_references`
   was already present in that character's `knows` timeline at some
   `acquired_chapter <= chapter_index`. Surface the leaks; the author
   dispositions each as error or intent. This instrument never blocks a write.
   - form:
     ```lisp
     (begin
       (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
       (if (or (not (is-array epistemic_references)) (not (is-array knowledge_timeline)))
         (list (list "open_findings" 1) (list "leaks" (list "invalid_inputs")))
         (begin
           (define known-by (lambda (ch f ch_idx ks)
             (cond ((is_null ks) false)
                   ((and (listp (car ks))
                         (stringp (assoc "character" (car ks)))
                         (stringp (assoc "fact" (car ks)))
                         (numberp (assoc "acquired_chapter" (car ks)))
                         (string= ch (assoc "character" (car ks)))
                         (string= f (assoc "fact" (car ks)))
                         (<= (assoc "acquired_chapter" (car ks)) ch_idx)) true)
                   (t (known-by ch f ch_idx (cdr ks))))))
           (define find-leaks (lambda (refs ks)
             (cond ((is_null refs) (list))
                   ((and (listp (car refs))
                         (stringp (assoc "character" (car refs)))
                         (stringp (assoc "fact" (car refs)))
                         (numberp (assoc "chapter_index" (car refs)))
                         (known-by (assoc "character" (car refs))
                                   (assoc "fact" (car refs))
                                   (assoc "chapter_index" (car refs)) ks))
                    (find-leaks (cdr refs) ks))
                   (t (cons (car refs) (find-leaks (cdr refs) ks))))))
           (let ((leaks (find-leaks epistemic_references knowledge_timeline)))
             (list (list "open_findings" (length leaks))
                   (list "leaks" leaks))))))
     ```
   - receipts:
     ```lisp-receipts
{"gate":"CC-1","case":"no-leak","env":{"epistemic_references":[{"character":"Mara","fact":"ledger_pawned","chapter_index":3}],"knowledge_timeline":[{"character":"Mara","fact":"ledger_pawned","acquired_chapter":2}]},"expected":{"open_findings":0,"leaks":[]}}
{"gate":"CC-1","case":"epistemic-leak-detected","env":{"epistemic_references":[{"character":"Elias","fact":"ledger_pawned","chapter_index":2}],"knowledge_timeline":[{"character":"Mara","fact":"ledger_pawned","acquired_chapter":1}]},"expected":{"open_findings":1,"leaks":[{"character":"Elias","fact":"ledger_pawned","chapter_index":2}]}}
{"gate":"CC-1","case":"malformed-ref-entry","env":{"epistemic_references":["bad",{"character":"Mara","fact":"ledger_pawned","chapter_index":3}],"knowledge_timeline":[{"character":"Mara","fact":"ledger_pawned","acquired_chapter":2}]},"expected":{"open_findings":1,"leaks":["bad"]}}
{"gate":"CC-1","case":"null-inputs","env":{"epistemic_references":null,"knowledge_timeline":[]},"expected":{"open_findings":1,"leaks":["invalid_inputs"]}}
     ```

2. **Gate `CC-2` (D — Human-line preservation guard):** Verify via `lisp_eval`
   that every line in `human_authored_lines` appears as an exact line in
   `updated_codex_markdown` before writing any codex update. A substring inside
   a longer line is not preservation:
   - form:
     ```lisp
     (begin
       (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
       (define safe-contains (lambda (needle haystack)
         (if (<= (length needle) (length haystack))
             (string-contains needle haystack)
             false)))
       (define line-in (lambda (line doc)
         (and (not (safe-contains "\n" line))
              (safe-contains (concat "\n" line "\n")
                             (concat "\n" doc "\n")))))
       (define all-preserved (lambda (lines doc)
         (if (is_null lines) true
             (and (stringp (car lines))
                  (line-in (car lines) doc)
                  (all-preserved (cdr lines) doc)))))
       (and (is-array human_authored_lines)
            (stringp updated_codex_markdown)
            (all-preserved human_authored_lines updated_codex_markdown)))
     ```
   - receipts:
     ```lisp-receipts
{"gate":"CC-2","case":"human-line-preserved","env":{"human_authored_lines":["- Mara never trusts harbor officials."],"updated_codex_markdown":"# Mara\n- Mara never trusts harbor officials.\n- ch 2 | location: Harbor"},"expected":true}
{"gate":"CC-2","case":"human-line-dropped","env":{"human_authored_lines":["- Mara never trusts harbor officials."],"updated_codex_markdown":"# Mara\n- ch 1 | status: harbor-bound\n- ch 2 | location: Harbor"},"expected":false}
{"gate":"CC-2","case":"null-human-lines","env":{"human_authored_lines":null,"updated_codex_markdown":"# Mara"},"expected":false}
{"gate":"CC-2","case":"empty-human-lines","env":{"human_authored_lines":[],"updated_codex_markdown":"# Mara"},"expected":true}
{"gate":"CC-2","case":"short-ascii-codex","env":{"human_authored_lines":["- Mara never trusts harbor officials."],"updated_codex_markdown":"short"},"expected":false}
{"gate":"CC-2","case":"non-string-codex","env":{"human_authored_lines":["- Mara never trusts harbor officials."],"updated_codex_markdown":null},"expected":false}
{"gate":"CC-2","case":"substring-of-longer-line-not-preserved","env":{"human_authored_lines":["- Mara never trusts harbor officials."],"updated_codex_markdown":"# Mara\n- Mara never trusts harbor officials. Extra words."},"expected":false}
{"gate":"CC-2","case":"substring-not-a-whole-line","env":{"human_authored_lines":["officials."],"updated_codex_markdown":"# Mara\n- Mara never trusts harbor officials."},"expected":false}
{"gate":"CC-2","case":"unicode-line-preserved","env":{"human_authored_lines":["- Café — naïve façade"],"updated_codex_markdown":"# Mara\n- Café — naïve façade\n- ch 2"},"expected":true}
{"gate":"CC-2","case":"unicode-line-modified","env":{"human_authored_lines":["- Café — naïve façade"],"updated_codex_markdown":"# Mara\n- Café — naïve facade\n- ch 2"},"expected":false}
{"gate":"CC-2","case":"line-at-document-start","env":{"human_authored_lines":["- Mara never trusts harbor officials."],"updated_codex_markdown":"- Mara never trusts harbor officials.\n# Mara"},"expected":true}
{"gate":"CC-2","case":"line-at-document-end","env":{"human_authored_lines":["- Mara never trusts harbor officials."],"updated_codex_markdown":"# Mara\n- Mara never trusts harbor officials."},"expected":true}
{"gate":"CC-2","case":"suffix-of-longer-line-with-trailing-newline","env":{"human_authored_lines":["officials."],"updated_codex_markdown":"# Mara\n- Mara never trusts harbor officials.\n"},"expected":false}
{"gate":"CC-2","case":"prefixed-line-with-trailing-newline","env":{"human_authored_lines":["- Mara never trusts harbor officials."],"updated_codex_markdown":"prefix - Mara never trusts harbor officials.\n"},"expected":false}
{"gate":"CC-2","case":"trailing-newline-preserved","env":{"human_authored_lines":["- Mara never trusts harbor officials."],"updated_codex_markdown":"# Mara\n- Mara never trusts harbor officials.\n"},"expected":true}
{"gate":"CC-2","case":"unicode-line-at-end-with-trailing-newline","env":{"human_authored_lines":["- Café — naïve façade"],"updated_codex_markdown":"# Mara\n- Café — naïve façade\n"},"expected":true}
{"gate":"CC-2","case":"embedded-newline-is-not-a-line","env":{"human_authored_lines":["- Mara never trusts\nharbor officials."],"updated_codex_markdown":"# Mara\n- Mara never trusts\nharbor officials.\n"},"expected":false}
     ```
   Known `hkask-lisp` boundary: `length` counts Unicode characters while
   `string-contains` compares UTF-8 byte lengths, so `safe-contains` guards
   each candidate needle with a length pre-check. `line-in` wraps the line
   and the document in newline sentinels, so an occurrence counts only when
   it is bounded by line breaks on both sides; a one-sided prefix or suffix
   match is not preservation. A multi-byte line whose byte length exceeds the
   document can still surface a runtime error (blocking the write visibly,
   never failing open). If `CC-2` returns `false`, **refuse the codex write**,
   restore the missing human lines, and re-run `CC-2`.

3. **Gate `CC-4` (D — Private-context exclusion):** Verify via `lisp_eval`
   that no `human-private` block appears in the complete serialized render
   context (`existing_codex_notes` plus `human_authored_lines`) before every
   template render. Empty blocks are ignored; a block longer than the context
   cannot be contained and is skipped; a multi-byte block that trips the
   `string-contains` length boundary surfaces a runtime error and blocks the
   render visibly (fail closed).
   - form:
     ```lisp
     (begin
       (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
       (define leaked (lambda (blocks doc)
         (if (is_null blocks) false
             (if (and (stringp (car blocks))
                      (> (length (car blocks)) 0)
                      (<= (length (car blocks)) (length doc))
                      (string-contains (car blocks) doc))
                 true
                 (leaked (cdr blocks) doc)))))
       (and (is-array private_blocks)
            (stringp rendered_context)
            (not (leaked private_blocks rendered_context))))
     ```
   - receipts:
     ```lisp-receipts
{"gate":"CC-4","case":"no-private-blocks","env":{"private_blocks":[],"rendered_context":"# Mara\n- ch 2 | location: Harbor"},"expected":true}
{"gate":"CC-4","case":"private-block-absent","env":{"private_blocks":["- The harbor master is her father."],"rendered_context":"# Mara\n- ch 2 | location: Harbor"},"expected":true}
{"gate":"CC-4","case":"private-block-leaked","env":{"private_blocks":["- The harbor master is her father."],"rendered_context":"# Mara\n- The harbor master is her father.\n- ch 2 | location: Harbor"},"expected":false}
{"gate":"CC-4","case":"multiline-and-quoted-private-block-leaked","env":{"private_blocks":["Line one: \"secret\"\nLine two: hidden"],"rendered_context":"# Mara\nLine one: \"secret\"\nLine two: hidden\n# End"},"expected":false}
{"gate":"CC-4","case":"one-of-many-leaked","env":{"private_blocks":["- Secret one.","- Secret two."],"rendered_context":"# Mara\n- Secret two."},"expected":false}
{"gate":"CC-4","case":"private-block-in-human-authored-lines","env":{"private_blocks":["- The harbor master is her father."],"rendered_context":"# Mara\nhuman_authored_lines:\n- The harbor master is her father."},"expected":false}
{"gate":"CC-4","case":"private-block-in-draft-text","env":{"private_blocks":["- The harbor master is her father."],"rendered_context":"chapter_or_section_id: ch-02\ndraft_text:\n- The harbor master is her father.\nexisting_codex_notes: <!-- human-private blocks omitted -->"},"expected":false}
{"gate":"CC-4","case":"complete-context-clean","env":{"private_blocks":["- The harbor master is her father."],"rendered_context":"chapter_or_section_id: ch-02\ndraft_text: A quiet harbor.\nexisting_codex_notes: <!-- human-private blocks omitted -->\nhuman_authored_lines: []"},"expected":true}
{"gate":"CC-4","case":"empty-block-ignored","env":{"private_blocks":[""],"rendered_context":"# Mara"},"expected":true}
{"gate":"CC-4","case":"block-longer-than-context","env":{"private_blocks":["- A private line longer than the context."],"rendered_context":"short"},"expected":true}
{"gate":"CC-4","case":"null-blocks","env":{"private_blocks":null,"rendered_context":"# Mara"},"expected":false}
{"gate":"CC-4","case":"null-context","env":{"private_blocks":[],"rendered_context":null},"expected":false}
     ```

4. **Gate `CC-5` (D — Accepted-edit well-formedness):** Before applying an
   author-accepted local edit, verify via `lisp_eval` that `original_span` is a
   non-empty string present in `draft_text`, `proposed_span` is a string, and
   the edit is not a no-op. Then apply it with `edit_file` using the exact
   `original_span` as `old_text`: the tool's ambiguous-match error is the
   uniqueness oracle. If `edit_file` reports a mismatch or ambiguity, **refuse
   the write** and return to the author; never retry with a broader or
   different span without fresh acceptance.
   - form:
     ```lisp
     (and (stringp original_span)
          (> (length original_span) 0)
          (stringp proposed_span)
          (stringp draft_text)
          (not (string= original_span proposed_span))
          (<= (length original_span) (length draft_text))
          (string-contains original_span draft_text))
     ```
   - receipts:
     ```lisp-receipts
{"gate":"CC-5","case":"valid-replacement","env":{"original_span":"the harbor was quiet","proposed_span":"the harbor held its breath","draft_text":"At dawn the harbor was quiet."},"expected":true}
{"gate":"CC-5","case":"valid-deletion","env":{"original_span":"very ","proposed_span":"","draft_text":"The very old harbor."},"expected":true}
{"gate":"CC-5","case":"empty-original","env":{"original_span":"","proposed_span":"x","draft_text":"The harbor."},"expected":false}
{"gate":"CC-5","case":"missing-original","env":{"original_span":"the harbor was quiet","proposed_span":"x","draft_text":"The harbor."},"expected":false}
{"gate":"CC-5","case":"no-op-edit","env":{"original_span":"harbor","proposed_span":"harbor","draft_text":"The harbor."},"expected":false}
{"gate":"CC-5","case":"null-draft","env":{"original_span":"harbor","proposed_span":"port","draft_text":null},"expected":false}
{"gate":"CC-5","case":"original-longer-than-draft","env":{"original_span":"a much longer span than the draft","proposed_span":"x","draft_text":"short"},"expected":false}
{"gate":"CC-5","case":"non-string-proposed","env":{"original_span":"harbor","proposed_span":null,"draft_text":"The harbor."},"expected":false}
     ```

5. **Open-thread report (advisory, D):** Compute the open-thread list from
   `thread_updates` via `lisp_eval`. This report never blocks; an open thread
   is an authorial choice, not a defect.
   - form:
     ```lisp
     (begin
       (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
       (define open-rows
         (lambda (rows)
           (if (is_null rows) (list)
               (let ((row (car rows)))
                 (if (and (listp row)
                          (stringp (assoc "thread_id" row))
                          (stringp (assoc "state" row))
                          (or (string= (assoc "state" row) "planted")
                              (string= (assoc "state" row) "advanced")))
                     (cons row (open-rows (cdr rows)))
                     (open-rows (cdr rows)))))))
       (if (is-array thread_updates)
           (let ((open (open-rows thread_updates)))
             (list (list "open_threads" open)
                   (list "open_count" (length open))))
           (list (list "open_threads" (list))
                 (list "open_count" 0)
                 (list "invalid_inputs" true))))
     ```
   - receipts:
     ```lisp-receipts
{"gate":"open-thread-report","case":"empty","env":{"thread_updates":[]},"expected":{"open_threads":[],"open_count":0}}
{"gate":"open-thread-report","case":"mixed-states","env":{"thread_updates":[{"thread_id":"bell-question","state":"planted","chapter_or_section_id":"ch-01"},{"thread_id":"contract","state":"advanced","chapter_or_section_id":"ch-02"},{"thread_id":"father-lie","state":"paid_off","chapter_or_section_id":"ch-03"}]},"expected":{"open_threads":[{"thread_id":"bell-question","state":"planted","chapter_or_section_id":"ch-01"},{"thread_id":"contract","state":"advanced","chapter_or_section_id":"ch-02"}],"open_count":2}}
{"gate":"open-thread-report","case":"malformed-row-skipped","env":{"thread_updates":["bad",{"thread_id":"bell-question","state":"planted"}]},"expected":{"open_threads":[{"thread_id":"bell-question","state":"planted"}],"open_count":1}}
{"gate":"open-thread-report","case":"null-inputs","env":{"thread_updates":null},"expected":{"open_threads":[],"open_count":0,"invalid_inputs":true}}
     ```

### Stage 5 — Decoupled Craft Review

1. Call `render_template` with `template_ref: "co-composition/craft-review"`
   and this complete context as a JSON text string:
   ```json
   "{\"mode\": \"fiction\", \"draft_text\": \"<finished chapter or section text>\", \"continuity_findings\": [], \"author_voice_goals\": \"<author's stated register, rhythm, or voice goals>\", \"review_mode\": \"standard\", \"author_review_axes\": [\"<author-owned review axis>\"]}"
   ```
   `review_mode` (`standard`, `adversarial`, `brief`, or `adversarial+brief`)
   and `author_review_axes` are optional; when omitted, the template uses the
   standard axes. Never modify `author_review_axes` or `author_voice_goals`.
2. Present `craft_observations`, `cohesion_diagnostics`,
   `ai_idiosyncrasy_flags`, bounded `proposed_local_edits`, any
   `span_findings`, `tightest_passage`, `loosest_passage`, and `revision_brief`
   to the author, including severity and qualification. Apply edits the author
   accepts (per edit or by grant) through Gate `CC-5` and the `edit_file`
   unique-match path. `revision_brief` is author-owned; the author may direct
   a revision pass from it, and it is never rewritten automatically without
   that direction.

## Convergence

The author declares convergence. Control gates (`CC-2`, `CC-4`, `CC-5`) must
pass before any write; a failed control gate stops that write immediately and
the agent reports the failing gate. Advisory findings (`CC-1`, open-thread
reports, `continuity_debts`, craft observations) are dispositioned by the
author and never block. The agent runs at most three revision/review passes
per cycle, then pauses and reports the remaining items; the author decides
whether to continue, narrow scope, or stop, and may raise or lower the
checkpoint explicitly. The checkpoint is a stall signal, not a quality verdict.

## Regression case

Renders (declared contexts): `co-composition/plan-structure` with
`mode: "fiction"`, `author_brief`, `existing_state_summary`, and
`active_constraints`; `co-composition/extract-state` with
`chapter_or_section_id`, `draft_text`, `existing_codex_notes`, and
`human_authored_lines`; `co-composition/craft-review` with `mode`,
`draft_text`, `continuity_findings`, and `author_voice_goals`, plus optional
`review_mode` and `author_review_axes`.
Gates: `CC-1`, `CC-2`, `CC-4`, `CC-5`, and the advisory open-thread report
receipts above executed live via `lisp_eval`.

## Registry Templates

| Template | Purpose |
|---|---|
| `plan-structure.j2` | Build a non-constraining structural or rhetorical plan: for fiction use Genette Order/Duration/Focalization and Greimas actantial tension; for expository/persuasive writing use Mann & Thompson RST nucleus-satellite relations and Swales genre moves. |
| `extract-state.j2` | Extract post-draft GOLEM v1.1 story/document state updates (characters, locations, objects, relationships, timeline status, and epistemic knows facts) plus source-tagged facts, plant/payoff threads, and advisory continuity debts as append/replace diffs that leave all human-authored lines verbatim. |
| `craft-review.j2` | Run a decoupled craft critique checking Phelan mimetic/thematic/synthetic balance, Williams topic/stress cohesion, Leech & Short speech/thought presentation, anti-homogenization alternatives, and AI-prose idiosyncrasies, with optional adversarial span findings, severity/qualification, and an author-owned revision brief, without rewriting the draft. |

## Constraints

- The author holds Final Say over prose and codex edits; the agent may draft
  or revise at any delegated scope. Edits land only through the accepted-edit
  path (`CC-5` + `edit_file` unique-match), per edit or by grant; never
  silently overwrite whole chapters or human-authored codex lines (`CC-2`).
- Never send `human-private` codex blocks to any template or review context
  (`CC-4`); the author marks and unmarks them.
- `CC-1`, open-thread reports, `continuity_debts`, and anti-pattern
  diagnostics are advisory instruments; the author dispositions them and they
  never block a write.
- Never modify `author_review_axes` or `author_voice_goals`.
- Never inject raw RDF/OWL ontology schemas into live drafting prompts; use
  GOLEM v1.1 post-draft only.
- Never conflate MovieLabs `omc:Composition` with literary/rhetorical
  composition (`derived:literary_composition`).
- Keep commercial/folk plotting frameworks outside the peer-reviewed craft
  model tier unless explicitly requested by the author.
- If any MCP tool or `render_template`/`lisp_eval` call fails, report it via
  `curator_report_skill_use_issue` with `skill_name: "co-composition"` and
  surface the failure visibly rather than silently skipping a gate.
