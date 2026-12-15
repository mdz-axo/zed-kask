---
name: composition-partner
description: Author-directed composition partner for planning, drafting, revision, review, and graph maintenance. The author sets scope and accepts or rejects edits; the agent may write prose, propose options, run revision passes, and maintain the graph at whatever scope the author delegates. Human-in-the-loop means the author holds judgment and veto, not that the agent is restricted to nudges.
audience: user
dependencies: []
---

# Composition Partner

A working partner for the blank page, the stalled draft, and the revision pass.
It can ask a question, suggest a next action, draft a passage, revise a scene,
review a chapter, or maintain the composition graph — at the scope the author
sets. The author directs, accepts, rejects, and may stop or veto at any time.
Agent output is a proposal until the author accepts it; acceptance can be per
edit or a standing grant for named files or a session.

## Initial and target condition

- **Initial condition:** An author request; a context scope (`moment`, `unit`,
  or `project`); an assist form from the closed set (`nudge`, `options`,
  `draft`, `revise`, `review`, `graph`); the context artifacts for that scope;
  and an edit-acceptance mode (`per-edit` by default, or `granted` for named
  files/scope). The assist forms have deterministic output contracts; the
  agent does not invent new interaction shapes.
- **Target condition:** The requested assistance delivered with visible
  sources; edits landed only through the accepted-edit path; author decisions
  logged; no `human-private` content exposed; the author declares done.

## When to Use

- The author wants help planning, drafting, revising, reviewing, or getting
  unstuck — from one sentence to a full revision pass.
- The author wants the agent to draft or revise prose directly at a delegated
  scope.
- The author wants the layered story/process graph built, refreshed, or viewed
  in the Composition panel.

## When NOT to Use

- Curated author-voice transfer ("rewrite this in Hemingway") — use
  `writing-style`.
- Full structural planning, post-draft state extraction, or decoupled craft
  critique as a method — use `co-composition` or `story-craft`; this skill is
  the shared interaction surface and delegates to them.
- Unattended generation that bypasses author review entirely. The agent may
  write at any delegated scope, but a human accepts the result.

## Reference models

- **GOLEM Ontology for Narrative and Fiction v1.1** (`golem_v1-1.ttl`,
  GOLEM-lab/golem-ontology@f666128a; `onto_anchor` → domain_supplement):
  the `gc:` class and relation IRIs used as `golem_class` / `relation`
  values in the graph. The builder's supported set is `gc:G1_Character`,
  `gc:G7_Narrative_Sequence`, `gc:G9_Narrative_Unit`, `gc:G12_Setting`,
  `gc:G13_Narrative_Location`, `gc:G16_Object`, and
  `gc:G4_Social_Relationship` (`crates/composition_panel/src/builder.rs`
  `class_prefix`). Any other class receives the generic `node` id prefix;
  do not present it as a supported GOLEM mapping.
- **The `version: 1` story/process envelope is the local `composition_panel`
  graph model** (`crates/composition_panel/src/graph.rs`), not a published
  ontology. GOLEM supplies the class/relation vocabulary; the envelope,
  stable ids, `origin` semantics, and thread states are project machinery.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|---|---|---|
| Stage 0 — Scope and consent | P | Author sets scope, assist form, and edit-acceptance mode |
| Stage 1 — Assist (`nudge.j2`, `options.j2`, `partner.j2`) | D render feeding P | `render_template` (D); `CP-1` source grounding plus `CP-4`/`CP-2` form checks in `lisp_eval` (D); author accepts, rejects, redirects, or stops (P) |
| Stage 2 — Apply accepted edits | D + P | `edit_file` unique-match path (D); author acceptance per edit or by grant (P) |
| Stage 3 — Decision log | D | `CP-3` in `lisp_eval` (D); author may edit or delete the log (P) |
| Stage 4 — Graph view (C4) | D build/serialize + P approval | `composition-graph-build` (D); `render_template` (`graph-scaffold.j2`, D); `composition_panel` parser (D); author approves graph writes (P) |

## Instructions

### Stage 0 — Scope and Consent

1. Establish the working contract with the author:
   - **Scope:** `moment` (the supplied text or request), `unit` (the active
     scene/section plus voice goals), or `project` (codex, outline, and prior
     decisions, with every `human-private` block excluded).
   - **Assist form:** `nudge` (one minimal question, action, or method),
     `options` (one action, one method, one sample), `draft` (produce prose),
     `revise` (span-level edits), `review` (observations), or `graph`
     (build/refresh the graph). The forms are a closed set; the agent may
     recommend one, and the author chooses.
   - **Edit-acceptance mode:** `per-edit` (default) or `granted` for named
     files/scope. The author may change any of these at any time.
2. Assemble `context_artifacts` as an array of `{source, content}` objects
   with short stable source ids (for example `scene:ch-02`,
   `codex:characters`, `request`). Show the source list to the author.
3. If the author asks for flow-state quiet, honor it until they re-engage.
   This is an author-controlled preference, not a default muzzle on the agent.

### Stage 1 — Assist

The assist forms are a closed set with deterministic output contracts. The
agent may recommend a form; the author chooses it. The agent does not invent
new interaction shapes.

1. Route by assist form:
   - `nudge` → `render_template` with `template_ref:
     "composition-partner/nudge"` (one minimal question, action, or method);
   - `options` → `render_template` with `template_ref:
     "composition-partner/options"` (exactly one action, one method, one
     sample);
   - `draft`, `revise`, `review` → `render_template` with `template_ref:
     "composition-partner/partner"` (prose, exact span edits, or observations).
   Context shape:
   ```json
   {
     "request": "<what the author asked for>",
     "context_scope": "moment",
     "assist_form": "nudge",
     "context_artifacts": [{"source": "request", "content": "<text>"}],
     "mode": "fiction",
     "author_voice_goals": "<optional>",
     "prior_exchange": "<optional>",
     "rejected_nudge": "<optional; include only after a rejected nudge>"
   }
   ```
   An on-request `options` round omits `rejected_nudge`; a post-rejection
   round includes the actual nudge.
2. Run Gate `CP-1` over the full `response` object and the provided source
   identifiers — it reads a top-level `used_sources` on nudge/partner output
   and unions the three nested `used_sources` on options output. For `nudge`,
   also run `CP-4`; for `options`, also run `CP-2` with the full `response`,
   `post_rejection` (`true` after a rejected nudge, otherwise `false`), and
   `rejected_nudge` (empty for an on-request round). Do not retype nested
   option fields into a model-authored flat envelope; the gates consume the
   response directly. If any gate returns `false`, do not present the
   response; report the failure visibly.
3. Present the response in the chosen form. The agent may write full passages
   or chapters when the author delegates `draft` or `revise` scope.
4. Iterate as long as the author finds it useful. After 12 consecutive
   assist rounds with no accepted edit, decision-log entry, or author
   redirect, pause and ask whether to continue, narrow scope, or stop. The
   checkpoint is a stall signal, not a quality verdict; the author may
   continue, redirect, or stop at any point.

### Stage 2 — Apply Accepted Edits

1. **Per-edit mode:** apply only edits the author explicitly accepts. Use
   `edit_file` with the exact `original_span` as `old_text`; the tool's
   ambiguous-match error is the uniqueness oracle. If it reports a mismatch or
   ambiguity, refuse the write and return to the author — never retry with a
   broader or different span without fresh acceptance.
2. **Granted mode:** when the author has granted a scope (for example,
   "apply revisions to `chapters/ch_02.md`"), apply within that scope and show
   the diff. Never exceed the granted files or scope. Revocation is immediate.
3. **New prose:** write to the author-named file or location. Never overwrite
   existing prose without acceptance.
4. Show the resulting diff or file state. The author may revert any edit.

### Stage 3 — Decision Log

1. On the first decision, confirm the log path with the author. Default:
   `composition/decisions.md` in the active project; the author may choose
   another path. Create the directory only after confirmation.
2. Append one entry per author decision (`accepted`, `rejected`, `stopped`, or
   `redirected`) with the current UTC timestamp (never an invented one), kind
   (`nudge`, `options`, `draft`, `revise`, `review`, or `graph`), text, and
   sources. Capture the timestamp from the clock immediately before appending
   and use that exact value:

   ```bash
   observed_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)
   normalized=$(date -u -d "$observed_utc" +%Y-%m-%dT%H:%M:%SZ)
   [ "$normalized" = "$observed_utc" ]; echo "rfc3339_exit=$?"
   ```

   Record decisions only — not every item displayed. Never record
   `human-private` content.
3. Run Gate `CP-3` over the entry, passing `observed_utc` and
   `rfc3339_exit` from the clock command. Show the appended entry or diff. The
   file is human-readable and human-editable; the author may correct or delete
   it.

Entry format:

```markdown
## <timestamp> — <decision> <kind>
- text: "<request, proposal, or decision text>"
- sources: [<source ids>]
```

### Stage 4 — Graph View (C4)

1. When the author asks to build or refresh the graph, assemble the input in
   one of three forms (the builder strips `<!-- human-private -->` blocks from
   AI-bound fields as defense in depth; never pass private text):
   - `--extraction <extract.json>` — accepted `co-composition` Stage 3
     output: `{generated_at, sources, chapter_or_section_id, source_path,
     entity_updates, relationship_updates, timeline_entries, fact_updates,
     thread_updates, optional decisions}`. Omit `continuity_debts` and `epistemic_references` —
     they are advisory, not graph state. Private blocks must already be
     removed by Stage 3; never pass private text.
   - `--assertions <assertions.json>` — finished-episode
     `corpus_extract_assertions` triples from `story-craft`: `{generated_at,
     sources, assertions: [{subject, predicate, object, source_path?}]}`.
     Preserve finished-episode provenance in `generated_at`, `sources` and
     each available `source_path`. `gc:G4_Social_Relationship` becomes an
     edge; node-class predicates become entities; unsupported predicates are
     reported as warnings and skipped — never invent graph semantics.
   - `--input <build.json>` — the explicit builder input shape:
     ```json
     {
       "generated_at": "<RFC3339 timestamp>",
       "sources": ["<source ids>"],
       "entities": [{"entity": "Mara", "golem_class": "gc:G1_Character", "aliases": [], "summary": ""}],
       "relationships": [{"source_character": "Mara", "target_character": "Elias", "relation": "gc:G4_Social_Relationship", "chapter_range": "ch-01..ch-03"}],
       "timeline": [{"character": "Mara", "chapter_index": 2, "location": "Harbor", "status": "", "with": [], "knows": [], "note": "", "source_path": "chapters/ch_02.md"}],
       "facts": [{"fact": "", "source_span": "", "chapter_or_section_id": "ch-02", "source_path": "chapters/ch_02.md"}],
       "threads": [{"thread_id": "bell-question", "description": "", "state": "planted", "chapter_or_section_id": "ch-01", "evidence": "", "source_path": "chapters/ch_01.md"}],
       "decisions": [{"timestamp": "", "decision": "accepted", "kind": "nudge", "form": "action", "text": "", "sources": [], "links": ["char:mara"]}]
     }
     ```
2. Run `composition-graph-build --extraction <extract.json>` (or
   `--assertions` / `--input`) with `--existing <graph.yaml> --dry-run` (omit
   `--existing` when no graph exists). Show the diff to the author. The builder
   assigns stable ids (`char:`, `loc:`, `obj:`, etc.), dedupes aliases, and
   fails closed on unknown relationship/timeline references.
3. After author approval (per build or by standing grant), run the same
   command without `--dry-run` and with `--output <graph.yaml>` (or `--json`).
   The builder preserves every node, edge, and thread whose `origin` is absent
   or `human`; only `origin: ai` elements are updated. New elements are marked
   `origin: ai`.
4. The graph schema is:
   ```yaml
   version: 1
   generated_at: <RFC3339 timestamp>
   sources: [<source ids>]
   story:
     nodes: [{id, golem_class, label, properties, origin?}]
     edges: [{source, target, relation, label?, chapter_range?, origin?}]
     timeline: [{character, chapter_index, location?, status?, with?, knows?, note?, source_path?}]
     facts: [{fact, source_span?, chapter_or_section_id?, source_path?}]
     threads: [{thread_id, description, state, chapter_or_section_id?, evidence?, source_path?, origin?}]
   process:
     decisions: [{timestamp, decision, kind, form, text, sources?, links?}]
   ```
   `state` is `planted`, `advanced`, or `paid_off`. Node ids are stable and
   edges reference existing nodes. Set `source_path` (project-relative) on
   nodes, timeline entries, facts, and threads to enable the panel's Open
   buttons; decisions may use `path:`-prefixed sources and `links` to story
   node/thread ids. Entities may carry `voice`/`register` properties from
   `writing-style`. JSON is valid YAML, so `--json` output can be written
   directly to the `.yaml` file.
   `composition-partner/graph-scaffold` remains available for manual
   scaffolding.
5. Open the Composition panel from the status bar (or the
   `composition_panel::Toggle` action). The panel reads `graph.yaml` and
   `decisions.md` from the `composition` directory; the process layer comes
   from the L1 log automatically. It watches both files and refreshes on
   change. Use the Open buttons to jump to a node/decision source, or the
   Graph file / Decisions log buttons to reveal the canonical files. If the
   panel reports a parse error, surface it and fix the file with the author.
   The header's Structured/Graph toggle switches between the accessible
   structured list and the read-only layered node-link graph. The graph view
   adds GOLEM-class and Story/Process layer filters, a chapter timeline
   scrubber, pan/zoom, and node selection; its Open source button routes back
   through the panel's source navigation. "Resume from here" copies a
   deterministic resume payload (node/thread/decision context) to the
   clipboard without invoking a model or writing a file. Neither view writes
   the canonical files.
6. The panel is read-only. Refresh it after an author-approved graph edit;
   never write graph or decision files from the panel. Source navigation is
   lexical and project-rooted: absolute paths outside the project and `..`
   escapes are refused.

## Deterministic Gates

### Gate `CP-1` (D — Source grounding)

Verify via `lisp_eval` that every source cited by a response was in the
provided `context_artifacts`. This is a membership check: `used_sources` is
model-reported, so CP-1 proves the cited ids were available, not that the model
actually relied on them.

- form:
  ```lisp
  (begin
    (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
    (define all-known (lambda (used provided)
      (if (is_null used) true
          (and (stringp (car used))
               (member (car used) provided)
               (all-known (cdr used) provided)))))
    (define option-sources
      (lambda (r)
        (let ((a (assoc "action_option" r))
              (m (assoc "method_option" r))
              (s (assoc "sample_option" r)))
          (if (and (listp a) (listp m) (listp s)
                   (is-array (assoc "used_sources" a))
                   (is-array (assoc "used_sources" m))
                   (is-array (assoc "used_sources" s)))
              (append (assoc "used_sources" a)
                      (append (assoc "used_sources" m)
                              (assoc "used_sources" s)))
              nil))))
    (define direct (assoc "used_sources" response))
    (define used (if (is-array direct) direct (option-sources response)))
    (and (is-array provided_sources)
         (is-array used)
         (all-known used provided_sources)))
  ```
- env: `{ "response": <the full nudge, options, or partner output object>, "provided_sources": <the provided source identifiers> }`
- receipts:
  ```lisp-receipts
{"gate":"CP-1","case":"no-sources-used","env":{"response":{"used_sources":[]},"provided_sources":["request"]},"expected":true}
{"gate":"CP-1","case":"known-sources","env":{"response":{"used_sources":["scene:ch-02","codex:characters"]},"provided_sources":["scene:ch-02","codex:characters","request"]},"expected":true}
{"gate":"CP-1","case":"invented-source","env":{"response":{"used_sources":["scene:ch-03"]},"provided_sources":["scene:ch-02"]},"expected":false}
{"gate":"CP-1","case":"null-used","env":{"response":{"used_sources":null},"provided_sources":["request"]},"expected":false}
{"gate":"CP-1","case":"null-provided","env":{"response":{"used_sources":[]},"provided_sources":null},"expected":false}
{"gate":"CP-1","case":"options-nested-sources","env":{"response":{"action_option":{"text":"a","used_sources":["request"]},"method_option":{"text":"m","used_sources":["scene:ch-02"]},"sample_option":{"text":"s","used_sources":[]}},"provided_sources":["request","scene:ch-02"]},"expected":true}
{"gate":"CP-1","case":"options-invented-source","env":{"response":{"action_option":{"text":"a","used_sources":["request"]},"method_option":{"text":"m","used_sources":[]},"sample_option":{"text":"s","used_sources":["scene:ch-03"]}},"provided_sources":["request","scene:ch-02"]},"expected":false}
  ```

### Gate `CP-4` (D — Nudge shape)

Verify via `lisp_eval` that the nudge has one valid form and non-empty text.

- form:
  ```lisp
  (and (stringp nudge_form)
       (member nudge_form (list "question" "action" "method"))
       (stringp nudge_text)
       (> (length nudge_text) 0))
  ```
- receipts:
  ```lisp-receipts
{"gate":"CP-4","case":"valid-question","env":{"nudge_form":"question","nudge_text":"What does Mara want in this beat?"},"expected":true}
{"gate":"CP-4","case":"valid-action","env":{"nudge_form":"action","nudge_text":"Write the harbor confrontation."},"expected":true}
{"gate":"CP-4","case":"invalid-form","env":{"nudge_form":"sample","nudge_text":"The ledger lay open."},"expected":false}
{"gate":"CP-4","case":"empty-text","env":{"nudge_form":"method","nudge_text":""},"expected":false}
{"gate":"CP-4","case":"null-form","env":{"nudge_form":null,"nudge_text":"Write."},"expected":false}
  ```

### Gate `CP-2` (D — Options shape)

Verify via `lisp_eval` that the options round contains a non-empty action, a
non-empty method, a non-empty sample, and a mode-consistent rejected nudge.
`post_rejection` is caller-supplied: `true` requires a non-empty
`rejected_nudge`; `false` (an on-request options round) requires it empty.
Sample length (one to three sentences) is author-judged; CP-2 checks presence
only.

- form:
  ```lisp
  (begin
    (define text-of (lambda (o) (if (listp o) (assoc "text" o) nil)))
    (define a (text-of (assoc "action_option" response)))
    (define m (text-of (assoc "method_option" response)))
    (define s (text-of (assoc "sample_option" response)))
    (and (stringp a) (> (length a) 0)
         (stringp m) (> (length m) 0)
         (stringp s) (> (length s) 0)
         (stringp rejected_nudge)
         (or (eq post_rejection t) (eq post_rejection false))
         (if (eq post_rejection t)
             (> (length rejected_nudge) 0)
             (= (length rejected_nudge) 0))))
  ```
- env: `{ "response": <the full options output object>, "post_rejection": <true after a rejected nudge, false for an on-request round>, "rejected_nudge": <the rejected nudge, or "" for an on-request round> }`
- receipts:
  ```lisp-receipts
{"gate":"CP-2","case":"complete-post-rejection","env":{"response":{"action_option":{"text":"Write the harbor confrontation.","used_sources":[]},"method_option":{"text":"Draft dialogue only for ten minutes.","used_sources":[]},"sample_option":{"text":"The ledger lay open between them.","used_sources":[]}},"post_rejection":true,"rejected_nudge":"What does Mara want?"},"expected":true}
{"gate":"CP-2","case":"on-request-empty-nudge","env":{"response":{"action_option":{"text":"Write.","used_sources":[]},"method_option":{"text":"Draft.","used_sources":[]},"sample_option":{"text":"The ledger lay open.","used_sources":[]}},"post_rejection":false,"rejected_nudge":""},"expected":true}
{"gate":"CP-2","case":"missing-sample","env":{"response":{"action_option":{"text":"Write the harbor confrontation.","used_sources":[]},"method_option":{"text":"Draft dialogue only.","used_sources":[]},"sample_option":{"text":"","used_sources":[]}},"post_rejection":true,"rejected_nudge":"What does Mara want?"},"expected":false}
{"gate":"CP-2","case":"empty-action","env":{"response":{"action_option":{"text":"","used_sources":[]},"method_option":{"text":"Draft.","used_sources":[]},"sample_option":{"text":"The ledger lay open.","used_sources":[]}},"post_rejection":true,"rejected_nudge":"What does Mara want?"},"expected":false}
{"gate":"CP-2","case":"null-rejected","env":{"response":{"action_option":{"text":"Write.","used_sources":[]},"method_option":{"text":"Draft.","used_sources":[]},"sample_option":{"text":"The ledger lay open.","used_sources":[]}},"post_rejection":true,"rejected_nudge":null},"expected":false}
{"gate":"CP-2","case":"post-rejection-missing-nudge","env":{"response":{"action_option":{"text":"Write.","used_sources":[]},"method_option":{"text":"Draft.","used_sources":[]},"sample_option":{"text":"The ledger lay open.","used_sources":[]}},"post_rejection":true,"rejected_nudge":""},"expected":false}
{"gate":"CP-2","case":"on-request-with-nudge-rejected","env":{"response":{"action_option":{"text":"Write.","used_sources":[]},"method_option":{"text":"Draft.","used_sources":[]},"sample_option":{"text":"The ledger lay open.","used_sources":[]}},"post_rejection":false,"rejected_nudge":"What does Mara want?"},"expected":false}
  ```

### Gate `CP-3` (D — Decision entry)

Verify via `lisp_eval` that a log entry has a timestamp equal to the caller's
observed UTC clock reading, that the reading round-trips through strict
RFC3339 (`rfc3339_exit` 0), a valid decision and kind, non-empty text, and a
source array. CP-3 therefore rejects a stale or invented timestamp; the
clock reading itself is a measured shell value, not a model-typed date.

- form:
  ```lisp
  (begin
    (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
    (and (stringp timestamp)
         (stringp observed_utc)
         (= (length observed_utc) 20)
         (string= timestamp observed_utc)
         (numberp rfc3339_exit)
         (= rfc3339_exit 0)
         (stringp decision)
         (member decision (list "accepted" "rejected" "stopped" "redirected"))
         (stringp kind)
         (member kind (list "nudge" "options" "draft" "revise" "review" "graph"))
         (stringp text) (> (length text) 0)
         (is-array sources)))
  ```
- env: `{ "timestamp": <the entry timestamp>, "observed_utc": <the clock reading>, "rfc3339_exit": <the round-trip exit>, "decision": ..., "kind": ..., "text": ..., "sources": [...] }`
- receipts:
  ```lisp-receipts
{"gate":"CP-3","case":"valid-accepted","env":{"timestamp":"2026-12-07T19:00:00Z","observed_utc":"2026-12-07T19:00:00Z","rfc3339_exit":0,"decision":"accepted","kind":"draft","text":"Draft the harbor confrontation.","sources":["scene:ch-02"]},"expected":true}
{"gate":"CP-3","case":"valid-nudge","env":{"timestamp":"2026-12-07T19:00:00Z","observed_utc":"2026-12-07T19:00:00Z","rfc3339_exit":0,"decision":"accepted","kind":"nudge","text":"What does Mara want?","sources":["scene:ch-02"]},"expected":true}
{"gate":"CP-3","case":"valid-redirected","env":{"timestamp":"2026-12-07T19:00:00Z","observed_utc":"2026-12-07T19:00:00Z","rfc3339_exit":0,"decision":"redirected","kind":"revise","text":"Make it tenser.","sources":[]},"expected":true}
{"gate":"CP-3","case":"stale-clock","env":{"timestamp":"2026-12-07T19:00:00Z","observed_utc":"2026-12-15T10:00:00Z","rfc3339_exit":0,"decision":"accepted","kind":"draft","text":"Write.","sources":[]},"expected":false}
{"gate":"CP-3","case":"yesterday-not-a-timestamp","env":{"timestamp":"yesterday","observed_utc":"2026-12-15T10:00:00Z","rfc3339_exit":1,"decision":"accepted","kind":"draft","text":"Write.","sources":[]},"expected":false}
{"gate":"CP-3","case":"unparseable-observed-clock","env":{"timestamp":"yesterday","observed_utc":"yesterday","rfc3339_exit":1,"decision":"accepted","kind":"draft","text":"Write.","sources":[]},"expected":false}
{"gate":"CP-3","case":"null-clock-observation","env":{"timestamp":"2026-12-07T19:00:00Z","observed_utc":null,"rfc3339_exit":0,"decision":"accepted","kind":"draft","text":"Write.","sources":[]},"expected":false}
{"gate":"CP-3","case":"invalid-decision","env":{"timestamp":"2026-12-07T19:00:00Z","observed_utc":"2026-12-07T19:00:00Z","rfc3339_exit":0,"decision":"auto-accepted","kind":"draft","text":"Write.","sources":[]},"expected":false}
{"gate":"CP-3","case":"invalid-kind","env":{"timestamp":"2026-12-07T19:00:00Z","observed_utc":"2026-12-07T19:00:00Z","rfc3339_exit":0,"decision":"accepted","kind":"sample","text":"Write.","sources":[]},"expected":false}
{"gate":"CP-3","case":"empty-text","env":{"timestamp":"2026-12-07T19:00:00Z","observed_utc":"2026-12-07T19:00:00Z","rfc3339_exit":0,"decision":"rejected","kind":"revise","text":"","sources":[]},"expected":false}
{"gate":"CP-3","case":"null-sources","env":{"timestamp":"2026-12-07T19:00:00Z","observed_utc":"2026-12-07T19:00:00Z","rfc3339_exit":0,"decision":"stopped","kind":"ask","text":"Stop.","sources":null},"expected":false}
  ```

## Control Rules (blocking)

These protect the author's authority and privacy. They block writes.

- **Accepted-edit path:** manuscript, codex, and graph writes land only with
  author acceptance (per edit or by grant), through the `edit_file`
  unique-match path. No silent overwrite. The graph builder preserves every
  element whose `origin` is absent or `human`.
- **Private-context exclusion:** `human-private` blocks never enter templates,
  decision logs, or graph fields. The builder strips them at the write
  boundary as defense in depth.
- **Grounding:** cited sources must be real (`CP-1`). Review findings should cite real locations as an agent discipline; this is advisory, not a gate-enforced control.

## Instruments (advisory, never blocking)

Continuity and epistemic-leak reports, open-thread reports, prose metrics, and
style-centroid distances are instruments for the author. They surface signals;
the author dispositions them. They never block a write, cap iteration, or
declare failure on their own.

## Convergence and Bounds

- The author declares done. There is no nudge budget, options budget, or
  iteration cap; the only bound is a stall checkpoint after 12 consecutive
  assist rounds with no accepted edit, decision-log entry, or author
  redirect. The agent pauses and asks whether to continue, narrow scope, or
  stop; the author's answer governs, and the checkpoint never blocks a write
  by itself.
- Stop on request. Revoking a grant is immediate.
- If any MCP tool or `render_template`/`lisp_eval` call fails, report it via
  `curator_report_skill_use_issue` with `skill_name: "composition-partner"`
  and surface the failure visibly rather than skipping a gate.

## Regression case

Renders (declared contexts): `composition-partner/nudge` with `request`,
`context_scope`, `context_artifacts`, `mode`, and optional
`author_voice_goals` / `rejected_nudge`; `composition-partner/options` with the
same context plus `rejected_nudge`; `composition-partner/partner` with
`request`, `context_scope`, `assist_form`, `context_artifacts`, `mode`, and
optional `author_voice_goals` / `prior_exchange`;
`composition-partner/graph-scaffold` with `generated_at`, `sources`, `story`,
and `process`.
Gates: `CP-1`, `CP-2`, `CP-3`, and `CP-4` receipts above executed live via
`lisp_eval`.

## Registry Templates

| Template | Purpose |
|---|---|
| `nudge.j2` | Produce exactly one minimal nudge (`question`, `action`, or `method`) grounded in author-selected context with visible source ids. |
| `options.j2` | Produce exactly one action, one method, and one sample, each grounded and source-bearing; the sample is a proposal the author may apply. |
| `partner.j2` | Deliver author-directed drafts, span-level revisions, or review observations grounded in author-selected context with visible source ids. |
| `graph-scaffold.j2` | Deterministically serialize an author-approved graph object as human-readable JSON (valid YAML 1.2) for the Composition panel. |

## Constraints

- The author holds judgment and veto; the agent may write at any delegated
  scope. Human-in-the-loop is about control, not about restricting the agent.
- Assist forms are a closed set with deterministic output contracts; the
  agent may recommend a form but does not invent interaction shapes.
- Edits land only through the accepted-edit path (per edit or by grant); no
  silent overwrite of manuscript, codex, or human-origin graph elements.
- Never send or record `human-private` content.
- Cited sources must be real (`CP-1`); review findings should cite real locations (agent discipline, not gate-enforced).
- The Composition panel is read-only; graph writes are author-approved edits.
- Instruments are advisory; no anti-pattern score or automatic quality
  judgment is presented as the author's verdict.
- Report tool failures visibly; never skip a control gate silently.