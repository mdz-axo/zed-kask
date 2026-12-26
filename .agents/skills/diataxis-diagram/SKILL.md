---
name: diataxis-diagram
description: "Generate Mermaid diagrams from code using Diataxis methodology. Supports core types (ERD, flowchart, state, sequence, class) plus extended types (architecture, sankey, gantt, mindmap, timeline, and more). Renders natively in Zed."
audience: user
---


# Diataxis Diagram

Generate Mermaid diagrams from code, using Diátaxis to choose the documentation quadrant and voice. Its six-weight diagram rubric is local advisory feedback, not a formula published by Diátaxis. Classify and extract from observed sources, generate Mermaid, check what can actually be checked, and refine only measured defects. Supports five core diagram types (ERD, flowchart, state, sequence, class) and fourteen extended types (architecture, block, radar, treemap, sankey, kanban, gantt, pie, gitgraph, mindmap, timeline, quadrant, xychart, journey). All diagrams render natively in Zed.

## Reference models

Daniele Procida, *Diátaxis* documentation framework (quadrant selection and voice). The six-weight diagram rubric is a project-local advisory instrument, not a formula published by Diátaxis.

## Initial and target condition

- **Initial condition:** the target, the source files read, and the extracted entity and relationship lists (step 2).
- **Target condition:** diagram nodes/relationships trace to the extracted sources with no invented entities, syntax parses where a parser exists (otherwise `parse unverified`), and the requester can inspect its quadrant-appropriate voice. A file exists only after a successful write. A `DIAGRAM_ALIGNMENT` block is required only for an explicitly requested `kask/docs/diagrams/` update.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|------|------|-------------------|
| 1 Classify, 2 Extract, 3 Generate | P | step 5 checks; the requester |
| 4 Evaluate | P (criterion scores); D for `DD-1` (`weighted_total`) and `DD-3` (`review_receipt` shape); evaluate emits the receipt and the caller finalizes only its DD-1 score | local rubric for refinement, not a stop rule or Diátaxis formula |
| 5 Check | P for entity/relationship review; D for `DD-2` (`lisp_eval` type & syntax guard) and `mmdc` exit when available | comments/labels cannot prove an entity node exists |
| 6 Write, 7 Present | D only for actual file-write receipt and deterministic render; `review_receipt` is caller-assembled and DD-3-checked | `render_template` alone creates no file; the actual write receipt remains tool-observed |

## When to Use

- You need to generate a Mermaid diagram from source code, SQL schemas, or documentation
- You need to visualize database schemas (ERD), control flow (flowchart), state machines (state), service interactions (sequence), type hierarchies (class), system topology (architecture), module boundaries (block), capability profiles (radar), hierarchical quantities (treemap), weighted flows (sankey), task boards (kanban), timelines (gantt, timeline), distributions (pie), commit history (gitgraph), concept maps (mindmap), strategic matrices (quadrant), performance data (xychart), or user journeys (journey)
- Documentation should follow Diataxis methodology with quadrant-appropriate voice (reference, explanation, how-to, tutorial)
- Diagrams must render natively in Zed's markdown preview
- You want iterative refinement — diagrams are checked for completeness and parse errors and refined for up to 3 iterations

## When NOT to Use

- Freeform whiteboarding — the output must be valid Mermaid that renders in Zed's preview.
- Diagrams with no source to derive from — this skill generates from code, schemas, or docs; a diagram with no source is an illustration request.
- Verifying or re-aligning the existing `kask/docs` diagram set — `doc-update` owns that (its Phase 4 calls this skill when a doc needs a new diagram).

## Instructions

1. **Classify the target.** Determine which Mermaid diagram type is appropriate — ERD for SQL schemas and CREATE TABLE statements, flowchart for control flow and decision trees, state for enums with lifecycle variants and status transitions, sequence for message passing and request/response chains, class for traits, structs, and impl blocks, architecture for system topology and service boundaries, block for module boundaries and component composition, radar for multi-dimensional capability assessment, treemap for hierarchical quantity data, sankey for weighted flow between stages, kanban for task boards and work items, gantt for scheduled work and milestones, pie for proportional breakdowns, gitgraph for commit history, mindmap for hierarchical concept maps, timeline for chronological events, quadrant for 2×2 strategic matrices, xychart for quantitative x-y data, journey for user experience mapping. Classify which Diataxis quadrant the diagram will serve (reference by default, unless user intent suggests explanation, how-to, or tutorial). Identify which source files to read. Pass any user-supplied diagram-type preference as `hint` (an optional nudge for the classification render; the verdict still states its own rationale). Produce a classification verdict with a one-sentence rationale.

2. **Extract entities and relationships.** Guide extraction from source files using type-specific rules. For ERDs: extract table names, columns with SQL types and modifiers, foreign keys, and cardinality (one-to-one via UNIQUE FK, one-to-many via plain FK, many-to-many via junction tables). For flowcharts: trace control flow through if/match expressions, function calls, and return paths. For state diagrams: extract enum variants as states, match arms as transitions, guard conditions as labels. For sequence diagrams: extract services and agents as participants, function calls as messages, conditionals as alt/else blocks. For class diagrams: extract structs as classes, traits as interfaces, impl blocks as relationships. For architecture: extract services, groups, junctions, and port-based edges. For block: extract modules as blocks with nested structure and column layout. For radar: extract evaluation dimensions as axes and scored entities as curves. For treemap: extract hierarchical sections and leaves with numeric values. For sankey: extract nodes and weighted edges as CSV rows. For kanban: extract status columns and task cards with optional metadata. For gantt: extract tasks with start dates, durations, and dependencies. For pie: extract categories with proportional values. For gitgraph: extract branches, commits, merges, and tags. For mindmap: extract hierarchical concepts with indentation-based levels. For timeline: extract chronological events grouped by period. For quadrant: extract two-axis positioning with quadrant labels and entity points. For xychart: extract x-y numeric series. For journey: extract stages with satisfaction scores and participants. For `radar`, `treemap`, `sankey`, `pie`, `quadrant` and `xychart`, extract one `figure_evidence` object before generation. Its `facts` cover `destination`, `source_refs`, `units`, `replicate_structure`, `estimator`, `uncertainty`, `missing_data`, `transformations`, `scale_justification` and `limitations`; each key must instead appear once in `omissions` with a nonblank reason when evidence is unavailable. Coverage must be exact—no missing key, duplicate fact/omission, blank fact or duplicate omission. `source_refs` is a nonempty string array when supplied, `limitations` is a nonblank string array, and `unsupported_encodings` discloses anything Mermaid cannot represent. The string `unknown` in any case is not a fact; record it as an omission with a reason. Other diagram types record `applicability: "not_applicable"` with a nonblank reason and empty `facts`/`omissions`; legacy nonquantitative invocations may omit the optional input. If `extracted_entities` is pre-populated, validate completeness and skip extraction.

3. **Generate Mermaid syntax.** Convert extracted entities and relationships into valid Mermaid source. Apply type-specific conventions: Crow's Foot cardinality (`||--||`, `||--o{`, `}o--o{`) for ERDs; node shapes (`[rectangle]`, `{rhombus}`, `([rounded])`) for flowcharts; `[*]` start/end markers and transition labels for state diagrams; `participant`, `->>`, `-->>`, and block constructs (`alt`, `loop`, `opt`, `par`) for sequences; `<<interface>>` and `<<enumeration>>` markers with `<|--`, `o--`, `..>` relationships for class diagrams; `service`/`junction`/`group` notation with port-based edges for architecture; `columns` and nested `block` syntax for block diagrams; `axis`/`curve` notation for radar; indentation-based hierarchy with `"label": value` for treemap; `sankey-beta` CSV edges with front-matter config for sankey; `kanban` column/task notation with `@{}` metadata for kanban; `gantt` sections with date/duration syntax for gantt; `pie` slices for pie; `gitGraph` branch/commit/merge for gitgraph; `mindmap` root and indentation for mindmap; `timeline` sections and events for timeline; `quadrantChart` axes and points for quadrant; `xychart-beta` axes and series for xychart; `journey` sections and scored tasks for journey. Respect Zed rendering constraints — no `%%{init}%%`, no `classDef`, no inline color styles; prefer `TD` over `LR`. Use the `-beta` suffix where required (`architecture-beta`, `radar-beta`, `treemap-beta`, `sankey-beta`, `xychart-beta`; `block-beta` and `block` are both accepted). Output only Mermaid source without markdown fences. Apply refinement directives from previous evaluation if present, and pass `extraction_notes` from the extract step (it carries the source-coverage caveats the generation should preserve). Quantitative generation must consume the extracted `figure_evidence` and preserve every omission, limitation and unsupported-encoding disclosure as a Mermaid `%%` comment next to the affected encoding; missing evidence returns to extraction, and no value or encoding may be fabricated.

4. **Evaluate against a local diagram rubric (P, not Diátaxis's quality formula).** Diátaxis distinguishes measurable functional quality from judged deep quality and prescribes no numeric weights. Use the following project-specific six dimensions only to prioritize revisions: entity completeness (0.30), relationship accuracy (0.25), label readability (0.15), type appropriateness (0.15), Diataxis voice (0.10), cross-linking (0.05). Score each criterion from 0 (perfect) to 1 (severely deficient). Compute `weighted_total` solely via `lisp_eval` gate **`DD-1`**, never by hand or inside the template output:
   - form: `(+ (* c1 0.30) (* c2 0.25) (* c3 0.15) (* c4 0.15) (* c5 0.10) (* c6 0.05))`
   - env: `{ "c1": <entity completeness>, "c2": <relationship accuracy>, "c3": <label readability>, "c4": <type appropriateness>, "c5": <diataxis voice>, "c6": <cross-linking> }`
   - receipts:
     ```lisp-receipts
     {"gate":"DD-1","case":"documented-deficient-case","env":{"c1":0.2,"c2":0.1,"c3":0,"c4":0,"c5":0,"c6":0},"expected":0.08499999999999999}
     {"gate":"DD-1","case":"all-zero-perfect","env":{"c1":0,"c2":0,"c3":0,"c4":0,"c5":0,"c6":0},"expected":0.0}
     ```
   The total is the model's estimate of its own diagram, used only to choose what to refine; it is not a stop condition. Produce specific, actionable refinement directives for any criterion scored above 0.00 — each directive must name the criterion, state what is wrong, and describe the expected fix. Do not emit directives for criteria scored at 0.00. Pass `related_docs` as the checked paths actually found; an empty list is not a request to invent a link.

   The evaluate template returns `scores`, `refinement_directives`, `evaluation_notes`, and `review_receipt`. The receipt has `{status, score, review_error, termination_reason, checks, figure_evidence}`; the template always emits `score: null`, and the caller may replace it only with the DD-1 `weighted_total` before validating the final object with DD-3 and entering it in the run manifest. A `checked` receipt may retain `score: null` when DD-1 was unavailable, provided every required check has nonblank evidence; numeric scores are never invented. `checks` lists each required check as `{name, status, evidence_ref}`. `checked` requires nonblank `evidence_ref` for every required check and no review error; otherwise use `unverified`, or `blocked` when review could not complete. A nonblank `review_error` forces `score: null` and a non-`checked` status:
   - form: `(begin (define required-keys (list "destination" "source_refs" "units" "replicate_structure" "estimator" "uncertainty" "missing_data" "transformations" "scale_justification" "limitations")) (define prepend-all (lambda (prefix xs) (if (is_null xs) (list) (cons (concat prefix (car xs)) (prepend-all prefix (cdr xs)))))) (define unknown-variants (lambda (pairs) (if (is_null pairs) (list "") (let ((rest (unknown-variants (cdr pairs)))) (append (prepend-all (car (car pairs)) rest) (prepend-all (car (cdr (car pairs))) rest)))))) (define unknown-strings (unknown-variants (list (list "u" "U") (list "n" "N") (list "k" "K") (list "n" "N") (list "o" "O") (list "w" "W") (list "n" "N")))) (define unknown-string (lambda (v) (and (stringp v) (member v unknown-strings)))) (define known-string (lambda (v) (and (stringp v) (boundary-ok "" v) (not (unknown-string v))))) (define quantitative (member diagram_type (list "radar" "treemap" "sankey" "pie" "quadrant" "xychart"))) (define has-key (lambda (rows key) (if (is_null rows) false (if (and (listp (car rows)) (stringp (car (car rows))) (string= (car (car rows)) key)) true (has-key (cdr rows) key))))) (define has-all (lambda (rows keys) (if (is_null keys) true (if (has-key rows (car keys)) (has-all rows (cdr keys)) false)))) (define text-of (lambda (row key) (if (and (listp row) (stringp (assoc key row))) (assoc key row) ""))) (define nonblank (lambda (row key) (boundary-ok "" (text-of row key)))) (define strings-ok (lambda (xs) (if (is_null xs) true (and (known-string (car xs)) (strings-ok (cdr xs)))))) (define nonempty-strings (lambda (xs) (and (listp xs) (not (is_null xs)) (strings-ok xs)))) (define checks-ok (lambda (rows require-evidence) (if (is_null rows) true (if (listp (car rows)) (let ((row (car rows)) (evidence (assoc "evidence_ref" (car rows)))) (if (and (stringp (assoc "name" row)) (member (assoc "status" row) (list "checked" "unverified" "blocked")) (stringp evidence) (or (not require-evidence) (and (string= (assoc "status" row) "checked") (boundary-ok "" evidence)))) (checks-ok (cdr rows) require-evidence) false)) false)))) (define fact-valid (lambda (key facts) (let ((value (assoc key facts))) (if (or (string= key "source_refs") (string= key "limitations")) (nonempty-strings value) (known-string value))))) (define omission-for (lambda (key rows) (if (is_null rows) nil (if (string= key (text-of (car rows) "key")) (car rows) (omission-for key (cdr rows)))))) (define unique-omissions (lambda (rows seen) (if (is_null rows) true (if (listp (car rows)) (let ((key (text-of (car rows) "key"))) (and (member key required-keys) (nonblank (car rows) "reason") (not (member key seen)) (unique-omissions (cdr rows) (cons key seen)))) false)))) (define coverage-ok (lambda (keys facts omissions) (if (is_null keys) true (let ((key (car keys)) (fact-present (has-key facts key)) (omission (omission-for key omissions))) (and (or (and fact-present (is_null omission) (fact-valid key facts)) (and (not fact-present) (not (is_null omission)))) (coverage-ok (cdr keys) facts omissions)))))) (define figure-valid (lambda (fe checked) (if (or (not (listp fe)) (is_null fe)) false (let ((facts (assoc "facts" fe)) (omissions (assoc "omissions" fe)) (unsupported (assoc "unsupported_encodings" fe))) (and (has-all fe (list "applicability" "reason" "facts" "omissions" "unsupported_encodings")) (nonblank fe "reason") (listp facts) (listp omissions) (listp unsupported) (strings-ok unsupported) (if quantitative (and (string= (text-of fe "applicability") "required") (unique-omissions omissions (list)) (coverage-ok required-keys facts omissions) (or (not checked) (and (has-key facts "source_refs") (fact-valid "source_refs" facts)))) (and (string= (text-of fe "applicability") "not_applicable") (is_null facts) (is_null omissions)))))))) (define figure-presence-ok (lambda (checked) (if quantitative (and (has-key review_receipt "figure_evidence") (figure-valid (assoc "figure_evidence" review_receipt) checked)) (if (has-key review_receipt "figure_evidence") (figure-valid (assoc "figure_evidence" review_receipt) checked) true)))) (if (not (listp review_receipt)) false (let ((status (assoc "status" review_receipt)) (score (assoc "score" review_receipt)) (review_error (assoc "review_error" review_receipt)) (termination_reason (assoc "termination_reason" review_receipt)) (checks (assoc "checks" review_receipt))) (let ((is-checked (and (stringp status) (string= status "checked")))) (let ((required-ok (has-all review_receipt (list "status" "score" "review_error" "termination_reason" "checks"))) (status-ok (and (stringp status) (member status (list "checked" "unverified" "blocked")))) (score-ok (or (is_null score) (numberp score))) (error-type-ok (or (is_null review_error) (stringp review_error))) (termination-ok (stringp termination_reason)) (no-error (or (is_null review_error) (and (stringp review_error) (string= review_error "")))) (checks-shape-ok (and (listp checks) (checks-ok checks is-checked))) (error-forces-ok (if (and (stringp review_error) (boundary-ok "" review_error)) (and (is_null score) (not is-checked)) true)) (checked-ok (if is-checked (and no-error (listp checks) (not (is_null checks)) (checks-ok checks true)) true)) (figure-presence (figure-presence-ok is-checked))) (and required-ok status-ok score-ok error-type-ok termination-ok checks-shape-ok error-forces-ok checked-ok figure-presence))))))`
   - env: `{ "diagram_type": <classify render's diagram_type>, "review_receipt": <the caller-finalized receipt> }` — returns true only for the complete shape and invariants above. Null or empty-string `review_error` means no error; every check's `name`, `status`, and `evidence_ref` must be strings, and `checked` evidence must pass the boundary-ok nonblank predicate. For `radar`, `treemap`, `sankey`, `pie`, `quadrant` and `xychart`, `figure_evidence` is required with `applicability: "required"`; every required evidence key must be covered exactly once by a nonblank fact or a reasoned omission, the string `unknown` in any case is not a fact, and `checked` additionally requires nonempty fact `source_refs`. Other diagram types may use a legacy receipt without `figure_evidence`, or supply `applicability: "not_applicable"` with a nonblank reason and empty `facts`/`omissions`. This is a shape-only gate; it does not establish review quality, scientific validity, accessibility, or a file write.
   - receipts:
     ```lisp-receipts
     {"gate":"DD-3","case":"checked-valid","env":{"diagram_type":"flowchart","review_receipt":{"status":"checked","score":0.085,"review_error":null,"termination_reason":"all required checks evidenced","checks":[{"name":"entities","status":"checked","evidence_ref":"src/lib.rs:10"}]}},"expected":true}
     {"gate":"DD-3","case":"checked-empty-error-string","env":{"diagram_type":"flowchart","review_receipt":{"status":"checked","score":null,"review_error":"","termination_reason":"all required checks evidenced","checks":[{"name":"entities","status":"checked","evidence_ref":"src/lib.rs:10"}]}},"expected":true}
     {"gate":"DD-3","case":"unverified-error-valid","env":{"diagram_type":"flowchart","review_receipt":{"status":"unverified","score":null,"review_error":"review failed","termination_reason":"review failed","checks":[]}},"expected":true}
     {"gate":"DD-3","case":"blocked-error-valid","env":{"diagram_type":"flowchart","review_receipt":{"status":"blocked","score":null,"review_error":"parser unavailable","termination_reason":"blocked before review","checks":[]}},"expected":true}
     {"gate":"DD-3","case":"unverified-missing-evidence-valid","env":{"diagram_type":"flowchart","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"evidence missing","checks":[{"name":"entities","status":"unverified","evidence_ref":""}]}},"expected":true}
     {"gate":"DD-3","case":"invalid-status","env":{"diagram_type":"flowchart","review_receipt":{"status":"passed","score":null,"review_error":null,"termination_reason":"done","checks":[]}},"expected":false}
     {"gate":"DD-3","case":"error-with-numeric-score","env":{"diagram_type":"flowchart","review_receipt":{"status":"unverified","score":0.5,"review_error":"failed","termination_reason":"failed","checks":[]}},"expected":false}
     {"gate":"DD-3","case":"error-with-checked-status","env":{"diagram_type":"flowchart","review_receipt":{"status":"checked","score":null,"review_error":"failed","termination_reason":"failed","checks":[{"name":"entities","status":"checked","evidence_ref":"src/lib.rs:10"}]}},"expected":false}
     {"gate":"DD-3","case":"checked-empty-checks","env":{"diagram_type":"flowchart","review_receipt":{"status":"checked","score":null,"review_error":null,"termination_reason":"no checks","checks":[]}},"expected":false}
     {"gate":"DD-3","case":"checked-blank-evidence","env":{"diagram_type":"flowchart","review_receipt":{"status":"checked","score":null,"review_error":null,"termination_reason":"missing evidence","checks":[{"name":"entities","status":"unverified","evidence_ref":""}]}},"expected":false}
     {"gate":"DD-3","case":"checked-whitespace-evidence","env":{"diagram_type":"flowchart","review_receipt":{"status":"checked","score":null,"review_error":null,"termination_reason":"missing evidence","checks":[{"name":"entities","status":"unverified","evidence_ref":"   "}]}},"expected":false}
     {"gate":"DD-3","case":"missing-score","env":{"diagram_type":"flowchart","review_receipt":{"status":"checked","review_error":null,"termination_reason":"missing score field","checks":[{"name":"entities","status":"checked","evidence_ref":"src/lib.rs:10"}]}},"expected":false}
     {"gate":"DD-3","case":"string-score","env":{"diagram_type":"flowchart","review_receipt":{"status":"unverified","score":"0.5","review_error":null,"termination_reason":"bad score","checks":[]}},"expected":false}
     {"gate":"DD-3","case":"quantitative-complete-checked","env":{"diagram_type":"sankey","review_receipt":{"status":"checked","score":0.085,"review_error":null,"termination_reason":"all required checks evidenced","checks":[{"name":"entities","status":"checked","evidence_ref":"src/lib.rs:10"}],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["flows.csv"],"units":"requests","replicate_structure":"one aggregate per edge","estimator":"sum","uncertainty":"two-period reporting lag","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[],"unsupported_encodings":[]}}},"expected":true}
     {"gate":"DD-3","case":"quantitative-omission-unverified","env":{"diagram_type":"sankey","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"estimator omitted","checks":[],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["flows.csv"],"units":"requests","replicate_structure":"one aggregate per edge","uncertainty":"two-period reporting lag","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[{"key":"estimator","reason":"no estimator recorded"}],"unsupported_encodings":[]}}},"expected":true}
     {"gate":"DD-3","case":"quantitative-missing-figure-evidence","env":{"diagram_type":"sankey","review_receipt":{"status":"checked","score":null,"review_error":null,"termination_reason":"missing evidence object","checks":[{"name":"entities","status":"checked","evidence_ref":"src/lib.rs:10"}]}},"expected":false}
     {"gate":"DD-3","case":"quantitative-duplicate-coverage","env":{"diagram_type":"sankey","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"duplicate coverage","checks":[],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["flows.csv"],"units":"requests","replicate_structure":"one aggregate per edge","estimator":"sum","uncertainty":"two-period reporting lag","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[{"key":"destination","reason":"duplicate"}],"unsupported_encodings":[]}}},"expected":false}
     {"gate":"DD-3","case":"quantitative-missing-coverage","env":{"diagram_type":"sankey","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"missing units","checks":[],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["flows.csv"],"replicate_structure":"one aggregate per edge","estimator":"sum","uncertainty":"two-period reporting lag","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[],"unsupported_encodings":[]}}},"expected":false}
     {"gate":"DD-3","case":"quantitative-blank-fact","env":{"diagram_type":"sankey","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"blank units","checks":[],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["flows.csv"],"units":" ","replicate_structure":"one aggregate per edge","estimator":"sum","uncertainty":"two-period reporting lag","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[],"unsupported_encodings":[]}}},"expected":false}
     {"gate":"DD-3","case":"quantitative-unknown-fact","env":{"diagram_type":"sankey","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"unknown uncertainty","checks":[],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["flows.csv"],"units":"requests","replicate_structure":"one aggregate per edge","estimator":"sum","uncertainty":"unknown","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[],"unsupported_encodings":[]}}},"expected":false}
     {"gate":"DD-3","case":"quantitative-duplicate-omission","env":{"diagram_type":"sankey","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"duplicate omission","checks":[],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["flows.csv"],"units":"requests","replicate_structure":"one aggregate per edge","uncertainty":"two-period reporting lag","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[{"key":"estimator","reason":"first"},{"key":"estimator","reason":"second"}],"unsupported_encodings":[]}}},"expected":false}
     {"gate":"DD-3","case":"quantitative-checked-source-omission","env":{"diagram_type":"sankey","review_receipt":{"status":"checked","score":null,"review_error":null,"termination_reason":"sources omitted","checks":[{"name":"entities","status":"checked","evidence_ref":"src/lib.rs:10"}],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","units":"requests","replicate_structure":"one aggregate per edge","estimator":"sum","uncertainty":"two-period reporting lag","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[{"key":"source_refs","reason":"sources unavailable"}],"unsupported_encodings":[]}}},"expected":false}
     {"gate":"DD-3","case":"quantitative-blank-unsupported-encoding","env":{"diagram_type":"sankey","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"blank disclosure","checks":[],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["flows.csv"],"units":"requests","replicate_structure":"one aggregate per edge","estimator":"sum","uncertainty":"two-period reporting lag","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[],"unsupported_encodings":[" "]}}},"expected":false}
     {"gate":"DD-3","case":"quantitative-mixed-case-unknown","env":{"diagram_type":"sankey","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"mixed-case unknown","checks":[],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["flows.csv"],"units":"requests","replicate_structure":"one aggregate per edge","estimator":"sum","uncertainty":"uNkNoWn","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["aggregate only"]},"omissions":[],"unsupported_encodings":[]}}},"expected":false}
     {"gate":"DD-3","case":"quantitative-array-unknown","env":{"diagram_type":"sankey","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"array unknown","checks":[],"figure_evidence":{"applicability":"required","reason":"weighted flows","facts":{"destination":"reader","source_refs":["unknown"],"units":"requests","replicate_structure":"one aggregate per edge","estimator":"sum","uncertainty":"two-period reporting lag","missing_data":"none observed","transformations":"none","scale_justification":"linear","limitations":["unknown"]},"omissions":[],"unsupported_encodings":[]}}},"expected":false}
     {"gate":"DD-3","case":"checked-blocked-check","env":{"diagram_type":"flowchart","review_receipt":{"status":"checked","score":null,"review_error":null,"termination_reason":"blocked check","checks":[{"name":"parser","status":"blocked","evidence_ref":"parser.log"}]}},"expected":false}
     {"gate":"DD-3","case":"unverified-blocked-check-valid","env":{"diagram_type":"flowchart","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"blocked check","checks":[{"name":"parser","status":"blocked","evidence_ref":"parser.log"}]}},"expected":true}
     {"gate":"DD-3","case":"quantitative-missing-evaluate-blocked-valid","env":{"diagram_type":"sankey","review_receipt":{"status":"blocked","score":null,"review_error":"missing figure_evidence","termination_reason":"quantitative evidence missing","checks":[],"figure_evidence":{"applicability":"required","reason":"missing evidence","facts":{},"omissions":[{"key":"destination","reason":"missing figure_evidence"},{"key":"source_refs","reason":"missing figure_evidence"},{"key":"units","reason":"missing figure_evidence"},{"key":"replicate_structure","reason":"missing figure_evidence"},{"key":"estimator","reason":"missing figure_evidence"},{"key":"uncertainty","reason":"missing figure_evidence"},{"key":"missing_data","reason":"missing figure_evidence"},{"key":"transformations","reason":"missing figure_evidence"},{"key":"scale_justification","reason":"missing figure_evidence"},{"key":"limitations","reason":"missing figure_evidence"}],"unsupported_encodings":[]}}},"expected":true}
     {"gate":"DD-3","case":"nonquantitative-not-applicable","env":{"diagram_type":"flowchart","review_receipt":{"status":"checked","score":null,"review_error":null,"termination_reason":"all required checks evidenced","checks":[{"name":"entities","status":"checked","evidence_ref":"src/lib.rs:10"}],"figure_evidence":{"applicability":"not_applicable","reason":"no quantitative encoding","facts":{},"omissions":[],"unsupported_encodings":[]}}},"expected":true}
     {"gate":"DD-3","case":"nonquantitative-required-applicability-fails","env":{"diagram_type":"flowchart","review_receipt":{"status":"unverified","score":null,"review_error":null,"termination_reason":"wrong applicability","checks":[],"figure_evidence":{"applicability":"required","reason":"wrong applicability","facts":{},"omissions":[],"unsupported_encodings":[]}}},"expected":false}
     ```

5. **Check against sources, not substrings.** First run deterministic gate `DD-2` via `lisp_eval` to verify that `diagram_type` is one of the 19 supported types and that `mermaid_source` is non-empty and contains no forbidden `%%{init` directive, `classDef`, or markdown fence (three backticks — the form carries the literal needle, which is why it sits in a fenced block rather than an inline span):

~~~lisp
(begin (define src (if (stringp mermaid_source) mermaid_source "")) (define has (lambda (n) (and (>= (length src) (length n)) (string-contains n src)))) (define type-ok (member diagram_type (list "erd" "flowchart" "state" "sequence" "class" "architecture" "block" "radar" "treemap" "sankey" "kanban" "gantt" "pie" "gitgraph" "mindmap" "timeline" "quadrant" "xychart" "journey"))) (define forbidden (append (if (has "%%{init") (list "init-directive") (list)) (if (has "classDef") (list "classDef") (list)) (if (has "```") (list "markdown-fence") (list)))) (list (list "pass" (and type-ok (> (length src) 0) (is_null forbidden))) (list "type_ok" type-ok) (list "nonempty" (> (length src) 0)) (list "forbidden" forbidden)))
~~~

   - env: `{ "diagram_type": <classify render's diagram_type>, "mermaid_source": <generate render's mermaid_source> }` — returns `{pass, type_ok, nonempty, forbidden}`; `forbidden` names each hit (`init-directive`, `classDef`, `markdown-fence`). A null or empty source fails `nonempty`.
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
{"gate":"DD-2","case":"pass","env":{"diagram_type":"erd","mermaid_source":"erDiagram\n A ||--o{ B : has"},"expected":{"pass":true,"type_ok":true,"nonempty":true,"forbidden":[]}}
{"gate":"DD-2","case":"pass-2","env":{"diagram_type":"erd","mermaid_source":"```mermaid\nerDiagram\n```"},"expected":{"pass":false,"type_ok":true,"nonempty":true,"forbidden":["markdown-fence"]}}
{"gate":"DD-2","case":"forbidden","env":{"diagram_type":"erd","mermaid_source":"```mermaid\nerDiagram\n```"},"expected":{"pass":false,"type_ok":true,"nonempty":true,"forbidden":["markdown-fence"]}}
{"gate":"DD-2","case":"pass-3","env":{"diagram_type":"flowchart","mermaid_source":"%%{init: {\"theme\":\"dark\"}}%%\nflowchart TD"},"expected":{"pass":false,"type_ok":true,"nonempty":true,"forbidden":["init-directive"]}}
{"gate":"DD-2","case":"forbidden-2","env":{"diagram_type":"flowchart","mermaid_source":"%%{init: {\"theme\":\"dark\"}}%%\nflowchart TD"},"expected":{"pass":false,"type_ok":true,"nonempty":true,"forbidden":["init-directive"]}}
{"gate":"DD-2","case":"pass-4","env":{"diagram_type":"flowchart","mermaid_source":"flowchart TD\n classDef x fill:#f00"},"expected":{"pass":false,"type_ok":true,"nonempty":true,"forbidden":["classDef"]}}
{"gate":"DD-2","case":"forbidden-3","env":{"diagram_type":"flowchart","mermaid_source":"flowchart TD\n classDef x fill:#f00"},"expected":{"pass":false,"type_ok":true,"nonempty":true,"forbidden":["classDef"]}}
{"gate":"DD-2","case":"pass-5","env":{"diagram_type":"quadrantChart","mermaid_source":"quadrantChart"},"expected":{"pass":false,"type_ok":false,"nonempty":true,"forbidden":[]}}
{"gate":"DD-2","case":"type_ok","env":{"diagram_type":"quadrantChart","mermaid_source":"quadrantChart"},"expected":{"pass":false,"type_ok":false,"nonempty":true,"forbidden":[]}}
{"gate":"DD-2","case":"pass-6","env":{"diagram_type":"erd","mermaid_source":""},"expected":{"pass":false,"type_ok":true,"nonempty":false,"forbidden":[]}}
{"gate":"DD-2","case":"pass-7","env":{"diagram_type":"erd","mermaid_source":null},"expected":{"pass":false,"type_ok":true,"nonempty":false,"forbidden":[]}}
{"gate":"DD-2","case":"pass-8","env":{"diagram_type":"flowchart","mermaid_source":"flowchart TD\n A[\"`**bold**`\"] --> B"},"expected":{"pass":true,"type_ok":true,"nonempty":true,"forbidden":[]}}
{"gate":"DD-2","case":"pass-9","env":{"diagram_type":"flowchart","mermaid_source":"x"},"expected":{"pass":true,"type_ok":true,"nonempty":true,"forbidden":[]}}
     ```
   Then compare the extracted entity/relationship list to *actual Mermaid declarations or edges* for this diagram type, citing the source file:line and generated line for each disputed item. An ID found only in a comment or label is not a node. This mapping is a reviewed judgment unless a suitable type-specific parser ran; report `completeness unverified` rather than treating a `string-contains` hit as proof. For quantitative diagrams, also compare the generated caveats with `figure_evidence`: excluded observations, missing data, transformations, scale choices and unsupported encodings must remain disclosed; a chart with excluded observations or a truncated axis cannot be `checked` without that disclosure. If `command -v mmdc` succeeds, parse the generated source with a bounded CLI call; otherwise set `parse unverified` and request a rendered preview. A model-produced invented-node list is a lead, not an oracle. Re-enter generation on one named, observed defect; at most 3 iterations, then present remaining failed/unverified checks without claiming target attainment.

6. **Prepare, then actually write.** Render `diataxis-diagram-write` with a caller-supplied `output_path`, deterministic `entity_count` (`entities | length`) and `relationship_count` (`relationships | length`), and the evaluated `related_docs`; when no output path was supplied, choose a unique run path under `{artifacts_dir}/skills/diataxis-diagram/{date}-{run}/diagram.md`. The template proposes markdown; it does not write a file. After review, write the output with `create_directory` + `write_file` (or `terminal`), and check the write receipt before reporting `file_path`. When `doc-update` explicitly supplies a `kask/docs/diagrams/` destination, update the relevant consolidated doc under its ownership and include a source-backed `DIAGRAM_ALIGNMENT` block; don't insert that metadata into ordinary skill previews. Cross-link only documents whose actual paths were checked. A missing related document is a noted gap, not a license to invent a link. Include the exact DD-3-checked `review_receipt` from step 4, including its `figure_evidence`, in the run manifest; that receipt records review evidence and is not the file-write receipt.

7. **Surface the diagram.** Pass `file_content`, proposed `file_path`, `written` from the *actual write receipt*, and the caller-assembled `review_receipt` to `present-diagram.j2`, which deterministically surfaces the fenced ```mermaid block and displays the receipt after the existing content. If no file was written, show an inline preview and explicitly say no path was published; rendering a path is not a write receipt, and the review receipt never substitutes for one.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `diataxis-diagram-classify.j2` | Classify the target for diagram generation. Determine which Mermaid diagram type is appropriate (ERD, flowchart, state, sequence, class, architecture, block, radar, treemap, sankey, kanban, gantt, pie, gitgraph, mindmap, timeline, quadrant, xychart, or journey), which Diataxis quadrant the diagram will serve, and which source files to read. Produces a classification verdict with rationale. |
| `diataxis-diagram-extract.j2` | EXTRACT phase — agent-coordinated source reading. Provides extraction guidance for the target diagram type: what to look for in SQL schemas (tables, columns, PK/FK), Rust code (enums, traits, control flow), or documentation. The actual file I/O is agent-coordinated between template calls. If extracted_entities is pre-populated, skip extraction and proceed. Owns the quantitative `figure_evidence` contract: required facts or reasoned omissions, source provenance, scale/missing-data disclosures and unsupported encodings; nonquantitative types record `not_applicable`. |
| `diataxis-diagram-generate.j2` | Render extracted entities into valid Mermaid syntax. Apply type-specific conventions: Crow's Foot cardinality for ERD, node shapes for flowcharts, transition labels for state diagrams, block constructs for sequences, interface markers for class diagrams, service/junction notation for architecture, column/row layout for block diagrams, axis/curve notation for radar, hierarchical nesting for treemap, weighted CSV edges for sankey, column/task notation for kanban, and standard syntax for gantt, pie, gitgraph, mindmap, timeline, quadrant, xychart, and journey. Accepts refinement directives from the evaluate step for iterative improvement. Consumes `figure_evidence` and preserves its omissions, limitations and unsupported encodings as Mermaid comments rather than fabricating evidence. |
| `diataxis-diagram-evaluate.j2` | Apply a local advisory diagram rubric, not a Diátaxis-published formula. Consumes `figure_evidence` and produces `scores`, `refinement_directives`, `evaluation_notes`, and `review_receipt` with `score: null`; the caller finalizes only the DD-1 score, then DD-3 checks the complete receipt and `present-diagram.j2` displays it. |
| `diataxis-diagram-write.j2` | Propose markdown with quadrant-appropriate description and sourced optional cross-links at a caller-supplied path; the invoking agent writes it separately and retains the receipt. |
| `present-diagram.j2` | Rendering template — surfaces the finalized diagram markdown (containing the fenced ```mermaid block) as the process's final output string, then displays the caller-assembled `review_receipt` after that existing content when supplied. Without this step, the write step's JSON object {file_path, file_content, description_paragraph} is the final step output and the model must discover and extract the file_content field. This render step flattens it to a raw markdown string so the model sees the mermaid block directly. Deterministic (no LLM call); `written` still comes only from the actual write receipt. |

Copyable context documents (field names and types verified against each template's `[inference]` contract). Write each block below to a UTF-8 JSON file and pass its path as `context_path`, not as a wire-format `context` object; when using `context`, pass the complete JSON text string encoding the same object.

`diataxis-diagram/diataxis-diagram-classify`:
```json
{
  "target": "<target path or topic>",
  "hint": ""
}
```

`diataxis-diagram/diataxis-diagram-extract`:
```json
{
  "diagram_type": "sankey",
  "target": "<target>",
  "source_files": [],
  "extracted_entities": "",
  "figure_evidence": {
    "applicability": "required",
    "reason": "weighted flows",
    "facts": {
      "destination": "<reader-or-use>",
      "source_refs": ["<source-file-or-dataset>"],
      "units": "<units>",
      "replicate_structure": "<replicate-and-subsample-structure>",
      "estimator": "<estimator-or-aggregation>",
      "uncertainty": "<uncertainty-or-unknown>",
      "missing_data": "<missing-or-excluded-observations>",
      "transformations": "<transformations>",
      "scale_justification": "<scale-rationale>",
      "limitations": ["<limitation>"]
    },
    "omissions": [],
    "unsupported_encodings": []
  }
}
```

`diataxis-diagram/diataxis-diagram-generate`:
```json
{
  "diagram_type": "sankey",
  "entities": [],
  "relationships": [],
  "refinement_directives": [],
  "extraction_notes": "",
  "figure_evidence": {
    "applicability": "required",
    "reason": "weighted flows",
    "facts": {
      "destination": "<reader-or-use>",
      "source_refs": ["<source-file-or-dataset>"],
      "units": "<units>",
      "replicate_structure": "<replicate-and-subsample-structure>",
      "estimator": "<estimator-or-aggregation>",
      "uncertainty": "<uncertainty-or-unknown>",
      "missing_data": "<missing-or-excluded-observations>",
      "transformations": "<transformations>",
      "scale_justification": "<scale-rationale>",
      "limitations": ["<limitation>"]
    },
    "omissions": [],
    "unsupported_encodings": []
  }
}
```

`diataxis-diagram/diataxis-diagram-evaluate`:
```json
{
  "diagram_type": "sankey",
  "diataxis_quadrant": "reference",
  "mermaid_source": "sankey-beta",
  "entities": [],
  "relationships": [],
  "extraction_notes": "",
  "related_docs": [],
  "figure_evidence": {
    "applicability": "required",
    "reason": "weighted flows",
    "facts": {
      "destination": "<reader-or-use>",
      "source_refs": ["<source-file-or-dataset>"],
      "units": "<units>",
      "replicate_structure": "<replicate-and-subsample-structure>",
      "estimator": "<estimator-or-aggregation>",
      "uncertainty": "<uncertainty-or-unknown>",
      "missing_data": "<missing-or-excluded-observations>",
      "transformations": "<transformations>",
      "scale_justification": "<scale-rationale>",
      "limitations": ["<limitation>"]
    },
    "omissions": [],
    "unsupported_encodings": []
  }
}
```

`diataxis-diagram/diataxis-diagram-write`:
```json
{
  "diagram_type": "flowchart",
  "diataxis_quadrant": "reference",
  "mermaid_source": "flowchart TD\n  A --> B",
  "target": "<target>",
  "entity_count": 2,
  "relationship_count": 1,
  "related_docs": [],
  "output_path": "<output path>"
}
```

`diataxis-diagram/present-diagram`:
```json
{
  "file_content": "```mermaid\nflowchart TD\n  A --> B\n```",
  "file_path": "<output path>",
  "written": false,
  "review_receipt": {
    "status": "unverified",
    "score": null,
    "review_error": "review failed",
    "termination_reason": "review failed",
    "checks": [],
    "figure_evidence": {
      "applicability": "not_applicable",
      "reason": "flowchart has no quantitative encoding",
      "facts": {},
      "omissions": [],
      "unsupported_encodings": []
    }
  }
}
```

## Regression case

All receipts executed live through `lisp_eval` (2026-10-01, backfill pass),
over the six-criterion weighted rubric:

- c1=0.2, c2=0.1, rest 0 → `0.085` (the documented deficient case).
- All criteria 0 → `0.0` — the inverted scale: 0 is perfect.

`DD-2` receipts (env → `.pass`, executed 2026-11-13 through the `hkask_lisp` evaluator; re-evaluated by `{artifacts_dir}/skills/diataxis-diagram/2026-11-13-dd2-repair/receipts.sh` — now the `lisp-receipts` block beside the form, evaluated by `check-skill-lisp-forms.sh`):

| diagram_type | mermaid_source | pass | why |
|---|---|---|---|
| erd | `erDiagram\n A \|\|--o{ B : has` | true | clean source |
| erd | a source wrapped in a markdown fence | false | `forbidden` = `["markdown-fence"]` |
| flowchart | `%%{init: …}%%\nflowchart TD` | false | `forbidden` = `["init-directive"]` |
| flowchart | `flowchart TD\n classDef x fill:#f00` | false | `forbidden` = `["classDef"]` |
| quadrantChart | `quadrantChart` | false | `type_ok` false — the type vocabulary is the 19 short names |
| erd | `""` or null | false | `nonempty` false |
| flowchart | a label containing a single backtick (`` A["`**bold**`"] ``) | true | one backtick is Mermaid markdown-string syntax, not a fence |

`DD-3` receipts beside step 4 cover valid checked, unverified, and blocked receipts; complete quantitative facts and justified omissions; missing or duplicate coverage; blank facts and disclosures; checked source-ref omission; and nonquantitative `not_applicable`. They also reject invalid status, error-with-score, checked-with-error, empty checks, blank or whitespace-only evidence, and malformed fields.

Before this repair the fence needle was written `"\x60\x60\x60"`; the interpreter's string unescape has no `\x` form (`kask/crates/hkask-lisp/src/hkask_lisp.rs:505-540`), so the needle was the literal twelve-character text and a fenced source passed the gate.

The skill's forms are executed at use time, never anchored in code.

## Constraints

- Zed rendering constraints: no `%%{init}%%`, no `classDef`, no inline color styles; prefer `TD` over `LR` for narrow sidebar rendering
- Labels must be ≤ 40 characters; state names ≤ 30 characters
- Entity IDs must be alphanumeric with underscores — no spaces, dashes, or special characters
- Output must have a parser receipt or be labeled `parse unverified`; do not claim native rendering without observation
- Generate step outputs only Mermaid source — no markdown fences (write step handles wrapping)
- Maximum 3 iterations; after the third, deliver with the failed checks listed
- The six-criterion weighted total is a labelled estimate, computed in `lisp_eval`; it chooses refinements and never gates
- Only verified existing related documents are cross-linked; no link is fabricated to satisfy a score
- Quantitative `radar`, `treemap`, `sankey`, `pie`, `quadrant` and `xychart` diagrams require `figure_evidence` before generation; omissions need reasons, unknown is not pass, and unsupported encodings must be disclosed. DD-3 checks shape only, not scientific validity.
- **Visual artifact surfacing** — the `present-diagram.j2` render step (rendering template) must be the process's final output step. It surfaces the fenced ```mermaid block as a raw markdown string so acp_thread's mermaid renderer picks it up. Removing it causes the diagram to stay buried in the write step's JSON `{file_path, file_content}` object.
