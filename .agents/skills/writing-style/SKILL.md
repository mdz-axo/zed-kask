---
name: writing-style
description: "Compose or rewrite prose in a curated literary style using the live style registry — Hemingway, Woolf, Agatha Eliot, Jane Wilde, Ulysses S. Twain, plus Gentle Lovelace and Dunning technical corpora. Three modes: conversational turns, fresh composition, and recomposition of existing documents. Modes 2 and 3 are centroid-validated against measured style signatures; Mode 1 is a prompt-only path unless a rewrite-validation pass is run, and unvalidated output is labeled unvalidated."
audience: user
dependencies: [composition-partner]
---

# Writing Style

Compose and rewrite prose in a curated author's voice using the live style
registry in `kask/registry/styles/`. Modes 2 and 3 use the mechanical pipeline:
prompt → embed → KNN exemplar retrieval from the author's actual corpus →
Jinja2 system prompt from the author's cognition config → inference → centroid
validation. "In the style of Hemingway" means the output is measured against
Hemingway's embedded prose — not merely prompted toward him. Mode 1 is a
separate prompt-only conversational path: it follows the config mechanics but
is not part of that measured pipeline, and its output is reported unvalidated
unless a rewrite-validation pass is run.

## Reference model

Generation in Modes 2 and 3 is retrieval-augmented few-shot style transfer:
`corpus_compose` retrieves up to `k_max` salient exemplars from the author's
embedded corpus and places them in the system prompt
(`kask/mcp-servers/hkask-mcp-corpus/src/compose.rs`) — the in-context
style-transfer family (e.g. Reif et al., "A Recipe for Arbitrary Text Style
Transfer with Large Language Models", ACL 2022). Mode 1 is outside that
generation path; it applies the config's mechanics without retrieval. The
validation is embedding-space stylometry: cosine distance between the
composed prose's embedding and the author's corpus centroid (the
`generate_with_model` call and centroid validation in
`kask/mcp-servers/hkask-mcp-corpus/src/compose.rs`; `cosine_distance` defined
in `kask/crates/hkask-types/src/similarity.rs`, re-exported through
`kask/mcp-servers/hkask-mcp-corpus/src/hkask_mcp_corpus.rs`), gated
by the config's `centroid_distance_max`. This is the tool's own instrument, not a
published authorship-attribution method — it is not Burrows's Delta (2002)
nor the feature-based stylometry surveyed by Stamatatos (2009), and no
claim of authorship discrimination is made. The published anchor is the
author's corpus itself (`kask/registry/styles/<author>/corpus.yaml` lists
the sources); the threshold is operator-set per style config.

## When to Use

- A request names a style and a text: "write this in Hemingway's style",
  "explain the deployment pipeline in Agatha Eliot's voice".
- A session asks for a conversational style mode: "talk to me in Hemingway"
  (like adhd-mode — a session-scoped output style with a pre-send gate).
- An existing document should be recomposed: "take this README and
  recompose it in agatha-eliot" — read, rewrite section by section,
  validate each.
- A style choice needs a recommendation: which voice suits a release
  note, an incident post-mortem, a tutorial.

## When NOT to Use

- No style is named and no stylistic outcome is wanted — normal
  composition needs no style infrastructure.
- Dimension-specific *documentation-quality* rewrites only
  (accessibility, precision, findability, agent-correctness) — call
  `corpus_rewrite` directly with the dimension and skip the author
  configs; the quality dimensions are not literary voices.
- Style corpus maintenance (adding authors, re-embedding) — that is
  build-corpus-pipeline territory, not composition.

## The style catalog

Five literary voices (live cognition configs — the `jinja2_template`
system prompts consumed by `corpus_compose`/`corpus_rewrite` via
`config_path`) and two technical corpora (centroids and tagging only —
no cognition configs; see "Degraded modes" below).

| Style | Path (under `kask/registry/styles/`) | Voice | Best for |
|---|---|---|---|
| `hemingway` | `hemingway/hemingway-style-synthesizer.yaml` | Short declarative sentences, parataxis, subtext under plain facts | Terse clarity — release notes, status updates, anything that must cut noise |
| `woolf` | `woolf/woolf-style-synthesizer.yaml` | Interiority, stream of consciousness, flowing clauses | Reflective narrative — post-mortems, retrospectives, "what it felt like" writing |
| `agatha-eliot` | `agatha-eliot/agatha-eliot-mashup.yaml` | Eliot's moral interiority × Christie's structural precision; every fact lands as both clue and consequence | Narrative documentation — making dense material readable through story structure |
| `jane-wilde` | `jane-wilde/jane-wilde-mashup.yaml` | Austen observation × Wilde epigram; drawing-room irony with precision | Persuasive prose — announcements, critiques, anything that benefits from wit |
| `ulysses-s-twain` | `ulysses-s-twain/ulysses-s-twain-mashup.yaml` | Grant's factual precision × Twain's dry raised eyebrow | Explanations of events or history — "what actually happened and why it's funny" |
| `gentle-lovelace` | `gentle-lovelace/corpus.yaml` (no cognition config) | Four dimensions of technical documentation excellence (Gentle, Schriver, Hopper, Lovelace) | *Evaluation* of documentation against the quality composite; not a generation voice |
| `david-dunning` | `david-dunning/corpus.yaml` (no cognition config) | Academic-corpus centroid | Embedding-space analysis; not a generation voice |

**Recommendation heuristic:** terse → hemingway; reflective → woolf;
narrative documentation → agatha-eliot; wit → jane-wilde; factual
history with dry humor → ulysses-s-twain. When two fit, prefer the one
whose corpus shape matches the *document type* (prose vs. narrative vs.
report), not just the tone.

**Graph dimensions (optional, author-approved):** when a style is chosen for
a character, scene, or narrative thread, contribute `voice` and/or `register`
as entity `properties` in the graph extraction input (for example
`{"entity": "Mara", "golem_class": "gc:G1_Character", "properties":
{"voice": "hemingway", "register": "terse"}}`). The builder merges these into
AI-managed nodes only; human-owned nodes are preserved. Style choice never
changes a node's `origin` semantics and never overrides a human-authored
property. The properties are stored on the AI-managed node and preserved
across rebuilds; the Composition panel does not currently surface them in
the selection details (the structured view remains the accessible fallback).

## Composition Assistance (Delegation)

When the author asks what to write next rather than how to say it, delegate via
the `skill` tool to `composition-partner`. Style requests stay in this skill.
Within an invited working session the agent may offer suggestions; honor a
flow-state request until the author re-engages.

## Instructions

### Pre-router — Gates `WS-1` (5-voice guard) and `WS-1F` (inventory filter)

Before running Mode 1 or Mode 2, check with `lisp_eval` (`WS-1`) that the
requested `style_name` is one of the 5 literary generation voices and not a
non-generation technical corpus (`gentle-lovelace`, `david-dunning`):

```lisp
(and (stringp style_name) (member style_name (list "hemingway" "woolf" "agatha-eliot" "jane-wilde" "ulysses-s-twain")))
```

```lisp-receipts
{"gate":"WS-1","case":"hemingway","env":{"style_name":"hemingway"},"expected":true}
{"gate":"WS-1","case":"gentle-lovelace","env":{"style_name":"gentle-lovelace"},"expected":false}
{"gate":"WS-1","case":"null-style","env":{"style_name":null},"expected":false}
```

For `writing-style/style-recommend`, the guard is two-sided. First run
`WS-1F` over `available_styles` and use its filtered result as the template's
`available_styles`; a non-list/empty inventory returns
`invalid-style-inventory`, and a filtered empty list means no generation voice
is available — stop in either case rather than rendering a forced
recommendation. After the render, run `WS-1` with `style_name` bound to the
returned `recommended_style`; a false result stops before any Mode 1/Mode 2
use. This binds the guard both before and after the recommendation.

```lisp
(begin
  (define voices (list "hemingway" "woolf" "agatha-eliot" "jane-wilde" "ulysses-s-twain"))
  (define keep (lambda (xs)
    (if (is_null xs) (list)
        (if (member (car xs) voices)
            (cons (car xs) (keep (cdr xs)))
            (keep (cdr xs))))))
  (if (and (listp available_styles) (not (is_null available_styles)))
      (keep available_styles)
      (quote invalid-style-inventory)))
```

```lisp-receipts
{"gate":"WS-1F","case":"filters-technical-corpora","env":{"available_styles":["hemingway","gentle-lovelace","woolf","david-dunning"]},"expected":["hemingway","woolf"]}
{"gate":"WS-1F","case":"technical-only-yields-empty","env":{"available_styles":["gentle-lovelace","david-dunning"]},"expected":[]}
{"gate":"WS-1F","case":"null-inventory-invalid","env":{"available_styles":null},"expected":"invalid-style-inventory"}
```

If `WS-1` returns `false`, stop before calling `corpus_compose` or rendering `writing-style/conversational-turn` and explain that `gentle-lovelace` and `david-dunning` are evaluation/centroid corpora without generation configs (for dimension-specific documentation rewrites, use `corpus_rewrite` directly with `dimension`).

### Mode 1 — Conversational style turn

1. The operator names a style for the session ("talk to me in
   Hemingway"). Run `WS-1` on `style_name`, then load the style's catalog row: its voice rules live in the
   cognition config's `jinja2_template`, its measurable signature in the
   corpus's declared methods (`read_file` both YAMLs — e.g.
   `kask/registry/styles/hemingway/corpus.yaml:169-179`).
2. Read the mechanics — the syntactic rules and dialogue ratios from the
   config's template, the signal thresholds from the corpus's declared
   methods (hemingway: `adjective_density_max 5.0`, `parataxis_ratio_min 0.6`).
   These are the measurable signature.
3. Adopt the voice for the turn: render `writing-style/conversational-turn` with `style_name`, `style_mechanics`, `draft_reply`, and `technical_content` (an array of exact technical strings — code snippets, identifiers, file paths, commands, numbers, URLs — extracted from `draft_reply` that must survive verbatim), or compose directly following the mechanics. Mode 1 is prompt-only: it does not call `corpus_compose` and its output is unvalidated. When the operator requests measured authenticity and the turn may be rewritten, run the Mode 3 rewrite-validation pass (`corpus_rewrite`) and report its centroid result; a draft that must stand verbatim is reported unvalidated, never pretended measured.
4. **Gate `WS-2` (D — `lisp_eval` verbatim technical-content check):** Verify that every item in the `technical_content` array appears verbatim in `styled_reply` using `string-contains` (needle first, haystack second — replaces self-reported `technical_verbatim`):
   - form: `(begin (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x)))))) (define all-present (lambda (items reply) (if (is_null items) true (and (stringp (car items)) (<= (length (car items)) (length reply)) (string-contains (car items) reply) (all-present (cdr items) reply))))) (and (is-array technical_content) (stringp styled_reply) (all-present technical_content styled_reply)))`
   - env: `{ "technical_content": <array of technical strings>, "styled_reply": <restyled reply string> }`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"WS-2","case":"all-present","env":{"technical_content":["cargo test","src/lib.rs"],"styled_reply":"Run cargo test on src/lib.rs."},"expected":true}
     {"gate":"WS-2","case":"empty-technical-content","env":{"technical_content":[],"styled_reply":"Run cargo test."},"expected":true}
     {"gate":"WS-2","case":"null-technical-content-refused","env":{"technical_content":null,"styled_reply":"Run cargo test."},"expected":false}
     {"gate":"WS-2","case":"missing-token","env":{"technical_content":["cargo test","src/lib.rs"],"styled_reply":"Run cargo test."},"expected":false}
     {"gate":"WS-2","case":"short-ascii-reply","env":{"technical_content":["cargo test","src/lib.rs"],"styled_reply":"short"},"expected":false}
     {"gate":"WS-2","case":"non-string-reply","env":{"technical_content":["cargo test"],"styled_reply":null},"expected":false}
     ```
   Known `hkask-lisp` boundary: `length` counts Unicode characters while `string-contains` compares UTF-8 byte lengths, so the length pre-check prevents short-reply crashes for ASCII tokens while a multi-byte UTF-8 token longer in bytes than `styled_reply` still surfaces a runtime error (blocking delivery visibly, never failing open). If `WS-2` returns `false`, restore the corrupted technical token from `draft_reply` and re-run `WS-2` once. If the second result is also `false`, withhold the styled delivery and report the unresolved token; never send a reply that failed the technical-token check.
5. Style off: the operator says so, or the session ends. Like adhd-mode,
   the style applies to output shape, never to technical content —
   facts, code, file paths stay verbatim under any voice.

### Mode 2 — Compose a document in a style

1. Resolve the style to its cognition config path from the catalog
   table above.
2. Call `corpus_compose` with `config_path` set to the config, `author`
   set to the style name, and the `prompt` carrying the document brief.
   `db_path` connects to the corpus DB for exemplar retrieval — the
   passphrase resolves server-side from the session's credential
   context (never a model-supplied field).
3. The tool runs the full pipeline: KNN exemplar retrieval → the
   config's system prompt → inference → centroid validation. Read the
   result: it carries the composed prose and the validation distance.
4. If the centroid distance exceeds the config's
   `centroid_distance_max`, the tool reports it — a style miss, not a
   silent pass. Surface that honestly; either accept (the operator
   decides) or re-compose.

### Mode 3 — Recompose an existing document

1. Read the source document in full (`read_file`).
2. Choose the recomposition granularity: whole-document if short
   (under ~2000 words); section-by-section otherwise — each section
   becomes one rewrite so validation is per-section and no voice drift
   accumulates across a long document.
3. For each unit call `corpus_rewrite` with `config_path` (the style's
   cognition config), `author`, the unit text as `content`, and the intended
   quality `dimension` (default `composite`). The `content` is the unit's
   prose only — headings, tables, and code fences re-attach verbatim at
   reassembly (step 4) — preceded by an explicit structure-preserving restyle
   contract: only voice, cadence, and narrative texture change; every fact,
   figure, citation marker, and quotation stays in place. Rewrite always
   validates against `style:{author}:{dimension}:centroid`: a literary config
   supplies prompts and thresholds but does not override that target. Rewrite
   has no `no_validate` parameter. Confirm the target exists;
   `centroid_missing=true` with null distance/pass is unvalidated, not a
   successful check
   (`kask/mcp-servers/hkask-mcp-corpus/src/tools/compose_tools.rs:335–341`).
4. Reassemble the recomposed units, preserving the document's structure
   (headings, code blocks, tables stay verbatim — a style voice never
   rewrites code or identifiers).
5. Verify that every heading, code fence, and table from the source
   survived. Count with `terminal` on both files — `grep -c '^#'`,
   ``grep -c '^```'``, `grep -c '^|'` — then call `lisp_eval` with the six
   counts:
   - form: `(and (numberp h_src) (numberp h_rec) (numberp f_src) (numberp f_rec) (numberp t_src) (numberp t_rec) (>= h_src 0) (>= h_rec 0) (>= f_src 0) (>= f_rec 0) (>= t_src 0) (>= t_rec 0) (= h_src h_rec) (= f_src f_rec) (= t_src t_rec))`
   - env: `{"h_src": <int>, "h_rec": <int>, "f_src": <int>, "f_rec": <int>, "t_src": <int>, "t_rec": <int>}`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"mode-3-parity","case":"green-parity","env":{"h_src":12,"h_rec":12,"f_src":8,"f_rec":8,"t_src":3,"t_rec":3},"expected":true}
     {"gate":"mode-3-parity","case":"heading-lost","env":{"h_src":12,"h_rec":11,"f_src":8,"f_rec":8,"t_src":3,"t_rec":3},"expected":false}
     {"gate":"mode-3-parity","case":"negative-counts","env":{"h_src":12,"h_rec":12,"f_src":8,"f_rec":8,"t_src":-1,"t_rec":-1},"expected":false}
     {"gate":"mode-3-parity","case":"non-numeric","env":{"h_src":"12","h_rec":12,"f_src":8,"f_rec":8,"t_src":3,"t_rec":3},"expected":false}
     ```
   The counts come from grep, not from the model. `^#` also counts `#` lines
   inside code fences; parity still holds because both files carry the
   same fences. Parity is a necessary floor, not a sufficiency proof —
   equal counts do not show the headings are the *same* headings; the
   per-section centroid validation (step 3) carries the semantic check.

### Degraded modes — surface, never fake

- **Requested centroid missing**: compose/rewrite reports
  `centroid_missing=true`, `centroid_distance=null`, `style_passed=null`.
  Report *unvalidated* prose, not an author-verified result. DB-open/read
  failures are errors, not missing-centroid fallbacks. In cognition YAML,
  `centroid_entity_ref` belongs inside `embedding`; rewrite selects its
  dimension target regardless of that configured value.
- **Technical corpora without cognition configs** (gentle-lovelace,
  david-dunning): they cannot be composed in — `corpus_compose` with
  their paths would find no `jinja2_template`. They are for evaluation
  and analysis against their centroids. Do not improvise a "style
  config" for them.

## Initial and target condition with step types (D/P labelling)

- **Initial condition:** the named style, its catalog `config_path`, and (Mode 3) the source document.
- **Target condition:** Mode 1 preserves every technical token through `WS-2`; Mode 2/3 meets the configured centroid threshold or records the operator's explicit acceptance of a surfaced miss; Mode 3 also preserves heading/fence/table parity. A miss may re-compose once; a second miss or a missing centroid is delivered as unvalidated rather than silently passed.

| Step | Type | Oracle / critique |
|------|------|-------------------|
| Pre-router `WS-1` (5-voice generation guard) | D | `lisp_eval` membership check against the 5 literary voices |
| Mode 2 compose, Mode 3 rewrite | P | the tool-reported centroid distance against the config's `centroid_distance_max`; the operator on a miss |
| Mode 3 structure parity | D | `grep -c` counts and the `lisp_eval` equality |
| Mode 1 conversational turn + `WS-2` verbatim check | P + D gate | `WS-2` `lisp_eval` `string-contains` loop over `technical_content`; style is unvalidated unless a rewrite-validation pass is run |
| style-recommend render | D render feeding P | `WS-1F` filters the inventory; `render_template` (D); the recommendation is P; `WS-1` runs on `recommended_style` before use; operator and corpus-shape heuristic critique the choice |

## Convergence

The skill converges per composition: centroid distance ≤ the config's
`centroid_distance_max` (or the operator explicitly accepts a miss), and
for recomposition, structural parity between source and recomposition.
There is no iteration loop — a miss either re-composes once or surfaces.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `style-recommend.j2` | Recommend a style for a document brief: weigh the catalog's voices against the brief's document type, audience, and tone constraints, with the corpus-shape heuristic. |
| `conversational-turn.j2` | Compose a single conversational turn in an adopted style: apply the style's measured mechanics (from the cognition config) to the draft reply, keeping technical content verbatim. |

To render a template, call the `render_template` tool with the template ref (e.g., `writing-style/style-recommend`) and `context` as a JSON text string encoding an object with the required variables. Pass complete JSON text such as `"{\"task\":\"simplify\",\"items\":[1,2]}"`, not a wire-format object.

Template context variables (from each template's `[inference]` contract):
- `style-recommend.j2`: `document_brief`, `available_styles`
- `conversational-turn.j2`: `style_name`, `style_mechanics`, `draft_reply`, `technical_content`

Copyable `render_template` contexts:

- `writing-style/style-recommend`: `"{\"document_brief\": \"Release notes for v0.4\", \"available_styles\": [\"hemingway\", \"woolf\", \"agatha-eliot\", \"jane-wilde\", \"ulysses-s-twain\"]}"`
- `writing-style/conversational-turn`: `"{\"style_name\": \"hemingway\", \"style_mechanics\": \"Short declarative sentences, parataxis_ratio_min 0.6\", \"draft_reply\": \"Run cargo test in src/lib.rs.\", \"technical_content\": [\"cargo test\", \"src/lib.rs\"]}"`

## Regression case

All receipts executed live through `lisp_eval` (2026-10-01, batch-12 audit):

- Structure parity, green: headings 12=12, fences 8=8, tables 3=3 → `true`
  (the counts come from `grep -c` on both files, never from the model).
- Structure parity, heading lost: `h_rec: 11` vs `h_src: 12` → `false` — a
  recomposition that drops a heading fails parity regardless of prose
  quality; `^#` also counts `#` lines inside code fences, and parity still
  holds because both files carry the same fences. Equal counts are the
  floor, not the proof — the same count with different headings passes
  parity and fails semantics; the per-section centroid validation carries
  that check.

The skill's form is executed at use time, never anchored in code.

## Constraints

- Modes 2 and 3 carry the pipeline guarantee: a style claim is validated
  against the author's embedded corpus (centroid distance), never asserted
  from the prompt alone. Mode 1 is explicitly a prompt-only path: its output
  is never presented as measured; it is reported unvalidated unless the
  operator-requested rewrite-validation pass produces a centroid result.
- Code blocks, identifiers, file paths, and commands are never
  restyled — they are technical content, verbatim under any voice.
- The catalog's recommendation heuristic is advisory; the operator's
  named style always wins.
- `config_path` values are exact registry paths from the catalog table —
  no improvised configs, no path guessing.
- Every `corpus_compose`/`corpus_rewrite` failure surfaces its error
  class (DB unavailable, validation failed, inference failure) — never
  collapse to a silent fallback.
- Conversational style mode shapes prose only — it never changes the
  agent's technical behavior, tool selection, or fact content.
