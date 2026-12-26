---
name: onto-anchor
description: Anchor domain terms via the onto_anchor tool and the P8.3 ladder — pinned domain sources (including RDF Data Cube `qb:`), derived, full SUMO, full schema.org, and published DC/BIBO/CiTO state-axis senses. Blank and unmatched terms return a null resolution and are reported as limitations without an ontology tag. Returns source definitions, match-type provenance, and alternative senses, and validates existing concept claims.
audience: user
---

# Onto-Anchor

Ontological anchoring in zed-kask follows one canonical pattern, defined in
`hkask-bridge-ontology` and implemented across the fleet. This skill is that
pattern's process surface for term anchoring; the `onto_anchor` tool is its
mechanical step.

## Initial and target condition

- **Initial condition:** the term as it will appear in the output, whether the claim depends on a relation to another term, and any optional context terms supplied for disambiguation.
- **Target condition (per term):** the term carries an actual published or derived anchor cited in the output, or a null `resolution` is reported as a limitation and work proceeds without an ontology tag. When context is supplied, the caller reads the nested `resolution` and additional `disambiguation` result before choosing a sense; a relational claim cites the returned directed edge path, or states `no_supported_path` within the bound, including when an endpoint is unresolved.
- **One-shot closure:** a resolution is one deterministic tool call, so there is no in-session iteration. A passing Check is a non-null published or derived `resolution`; a null resolution's terminal action is to report the limitation and continue without a tag, while `error` reports input failure. A failed relational Check (`no_supported_path`, `budget_exhausted`) reports the bound and stops — never as absence. Any later vocabulary addition is optional build-gated work (`derived.rs` entry → crate test → rebuild), not a prerequisite for the current task.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|------|------|-------------------|
| Resolve a term; traverse a relation | D | `onto_anchor` tool output |
| Decide which words are domain terms worth anchoring | P | operator review of the output |
| Record an optional derived-vocabulary addition | D | `cargo test -p hkask-bridge-ontology` (the registry guards: `every_entry_cites_authority` plus the per-term tests; `all_terms_are_official` guards the published-source constants) |

## When to Use

- Before naming, classifying, or computing with a domain concept (a ratio,
  a process, an entity type, a risk) in an answer, a report, or code.
- When a claim depends on a relation between two concepts ("is ROE a
  constituent of the sustainable growth rate?") — use `relation_query`.
- When a term returns a null resolution, to report the limitation and
  continue without inventing an ontology tag or substitute category.
- **To check match provenance** — every resolution carries a `match_type`
  field indicating how the match was found (exact concept ID, exact name,
  exact label, exact alias, or normalized via word-order reversal). Read it
  before trusting a match.
- **To validate an existing concept claim** — use the `validate` parameter
  to check that a concept exists, is current, is in the right namespace, and
  has a consistent label. Catches copy-paste drift and hallucinated IDs.

## When NOT to Use

- Everyday words with no domain meaning, file paths, identifiers, or tool
  names — anchoring them adds noise, not checkability.
- Facts about particular instances ("does this company have a moat?") — the
  graph relates concepts, never instances; answer from data tools.
- Adding or correcting vocabulary — that is a build-gated code change to
  `kask/crates/hkask-bridge-ontology/src/derived.rs` after an operator ruling,
  not something this skill does at run time.

## Reference model — the canonical pattern

The bridge crate is the single source of truth for ontology vocabulary
(`kask/crates/hkask-bridge-ontology/README.md`, grounded in Gruber, "A translation approach to portable ontology specifications", *Knowledge Acquisition* 5(2):199–220, 1993 `doi:10.1006/knac.1993.1008` → `cso:ontology`). Its published index is
compiled from SHA-256-pinned sources; named constants are only a consumer
selection. Current coverage includes SUMO, schema.org, DCMI/BIBO/CiTO,
PKO/P-Plan/PROV, SEPIO, GOLEM/CIDOC-CRM/LRMoo, OMC, ML-Schema, RDF/RDFS,
W3C RDF Data Cube (`qb:`), not Provisional. The Cube source is pinned as `sources/rdf-data-cube/cube.ttl`
with its PDDL 1.0 license. Former local `sdmx:` class-name aliases and five unlicensed `dlp:` constants
are removed, not silently translated into published IDs. Never invent a
publisher definition where the source supplies none. No
ontology vocabulary lives inside an MCP server.

Anchoring is a **scope-broadening walk, never a single pick** — the fallback
ladder (P8.3, `term_resolution.rs` and the bridge root docs):

1. **Domain supplement** — exact terms in pinned sources (RDF Data Cube,
   OMC, PKO/P-Plan/PROV, SEPIO, GOLEM/CIDOC-CRM/LRMoo,
   ML-Schema, RDF/RDFS). A statistical provider hint does not prove its
   outputs are RDF cubes; unmatched SDMX Information Model names do not resolve here.
   Never force a term into an ontology that has no place for it.
2. **Derived concepts** — recorded compositions over anchored constituents,
   each carrying its identity and its authority citation
   (`derived::DERIVED_CONCEPTS`). This is where operator rulings become
   durable anchors.
3. **Upper ontology** — the full SUMO distribution: formal categorization
   when no domain or derived concept fits. Legitimate SUMO matches remain
   traversable.
4. **General vocabulary** — the full schema.org release, after SUMO so a
   formal category is preferred.
5. **State-axis senses** — published Dublin Core, BIBO and CiTO after
   schema.org; artifact-axis selection is separate from this term walk.

`resolve_term(term) -> Option<TermResolution>` returns `None` for blank and
unmatched terms. Separately, `select_ontology_anchor(domain) ->
Option<OntologyAnchor>` returns `None` for unknown or empty domain hints; domain
selection is not term resolution. Only an actual published or derived match
receives a `TermResolution`; `MatchType` contains real match kinds only.
Legitimate exact SUMO matches remain valid and traversable.
`canonicalize_terms` preserves raw unmatched candidate terms but emits no
ontology tag or concept for them. A null resolution is surfaced as a limitation
and work proceeds without an ontology tag; never invent a private definition,
substitute category, or no-match concept.

`published-term-resolution-v4` marks the current canonicalization; stale or
mismatched records require re-tagging, not a compatibility upgrade. A published resolution carries the source file
and its own `definition` **if supplied** (an absent definition is omitted,
not emitted as `null` or inferred). Publisher deprecation/supersession is
reported in the nested resolution's own `status` field — the values are
`"deprecated"` and `"superseded_by:<concept>"`, and neither is ever to be
treated as a definition. Read `resolution.status` before relying on a
published sense. When
several vocabularies publish the same word, every other sense
is listed in `alternatives` (schema.org's `Game` is a creative work; SUMO's
is a contest) — read them before relying on the chosen sense.

**Match provenance (`match_type`).** Every resolution — primary and each
alternative — carries a `match_type` from a closed vocabulary:

| `match_type` | Meaning |
|---|---|
| `exact_concept_id` | Input matched the full concept URI (e.g. `sumo:Game`) |
| `exact_name` | Input matched the local name after `normalize()` |
| `exact_label` | Input matched a published label after `normalize()` |
| `exact_alias` | Input matched a derived-concept alias after `normalize()` |
| `normalized_name` | Matched name only after word-order reversal |
| `normalized_label` | Matched label only after word-order reversal |
| `normalized_alias` | Matched alias only after word-order reversal |

A `normalized_*` match type means the input required transformation (word-order
reversal: `"margin, net"` → `"net margin"`) to match. Read `match_type`
before trusting a resolution — a `normalized_*` match is weaker evidence
than an `exact_*` match.

**Normalisation ladder.** When the baseline `normalize()` match fails, one
bounded deterministic strategy is tried: word-order reversal (splits on
comma, reverses parts). Singularisation was considered and rejected — it
caused false positives on deliberately-coarse terms. Concept-ID inputs
(containing `:`) skip the ladder. The ladder never applies fuzzy or
statistical matching.

**Validation mode.** Pass `validate: {concept, expect_namespace?, expect_label?}`
to check an existing concept claim. Returns a `validation` object with a
nested `status` from a closed vocabulary:

| Status | Meaning | Severity |
|---|---|---|
| `ok` | Exists, current, consistent | pass |
| `matched_synonym` | Label is a synonym; primary differs | warn |
| `not_a_class` | Concept is a property/relation, not a class | warn |
| `obsolete_label_prefix` | Name/label carries `obsolete_` prefix (heuristic) | warn |
| `not_found` | Not in any loaded vocabulary | fail |
| `deprecated` | Publisher marked deprecated | fail |
| `superseded` | Publisher marked superseded; `replacement` given | fail |
| `label_mismatch` | Label matches neither name nor labels | fail |
| `wrong_namespace` | Right concept, wrong namespace | fail |

`not_found` means absent from our pinned sources, not proof of global
nonexistence. Warnings (`matched_synonym`, `not_a_class`,
`obsolete_label_prefix`) indicate the concept exists but something is off;
failures indicate the claim should not be trusted.

**The native output contract is explicit.** A match returns
`{"term":"...","resolution":{...actual TermResolution...}}`. No match returns
`{"term":"...","resolution":null}`; input failure returns
`{"term":"","resolution":null,"error":"..."}`. Callers read `resolution`
directly and distinguish input failure by `error`; there is no top-level status
or outcome enum. A null resolution carries no concept or `match_type`: report
it as a limitation and proceed without an ontology tag. Never invent a
definition or substitute category; existing derived and published matches
remain valid.

## Where the pattern is implemented

- **Per-tool output anchors**: MCP servers that tag their results attach a
  bridge concept to the tool output's `ontology` field — e.g. the scenarios
  server's `ontology_anchor`
  (`kask/mcp-servers/hkask-mcp-scenarios/src/ontology.rs`).
  Coverage is per server, not fleet-wide; an untagged tool output is not an
  anchor — resolve its terms with `onto_anchor`.
- **Per-term anchors**: corpus chunk tagging and hMem content tagging are
  the reference implementations — a term with a real published concept anchors
  at its matching rung; an unmatched candidate remains in `candidate_terms`
  with no corresponding entry in `ontology_tags` or `concepts`.
- **Agent output shape**: `onto_anchor` returns top-level `term` and nullable
  `resolution`. A match nests the actual `TermResolution` under `resolution`;
  no match and input failure use the exact shapes above. Existing optional
  `traversal` (the relation-query result), `disambiguation`, and `validation`
  results remain alongside those fields, and `error` appears on input failure.
  No-match example:
  ```json
  {"term":"zephyr coefficient","resolution":null}
  ```
  Input-failure example:
  ```json
  {"term":"","resolution":null,"error":"blank term"}
  ```
- **Term resolution and relation traversal for the agent**: `onto_anchor`
  accepts an optional `relation_query` asking for outgoing
  neighbors (no `to`; `max_hops` must be 1, its default) or a bounded directed
  path (`to` term; `max_hops` 1–4, default 2). Each edge states its relation and authority. The graph
  includes resolved derived-concept constituents and, from every pinned
  published source (not only SUMO and schema.org), each directly stated
  parent (`has_parent`) and inverse property (`inverse_of`). It adds no
  inferred or transitive edges and contains no facts about particular
  instances.
- **Match provenance**: every actual resolution carries a `match_type` field
  (`exact_concept_id`, `exact_name`, `exact_label`, `exact_alias`,
  `normalized_name`, `normalized_label`, or `normalized_alias`) so the caller
  can judge how the match was found. Unmatched terms have no `match_type`.
- **Validation mode**: an optional `validate` parameter checks an existing
  concept claim against the pinned registries — existence, publisher status,
  namespace, label consistency, and kind. Returns nested `validation.status`
  from a closed vocabulary of 9 values (5 failures, 3 warnings, 1 pass).

## Instructions

1. **Resolve before reasoning.** Call `onto_anchor` with the term before
   naming, categorizing, or computing with it. Read nested `resolution`
   directly. For a non-null resolution, read `resolution.match_type` — an
   `exact_*` match is stronger evidence than a `normalized_*` match. For
   `resolution: null`, surface the term as a limitation and do not assign it a
   concept, private definition, or substitute category; proceed without an
   ontology tag. An `error` reports input failure rather than a no-match verdict.
2. **Optional context** → read both results before choosing a sense. The
   nested exact `resolution` is unchanged; context does not mutate the exact
   index. The additional `disambiguation` result is contextual selection, not
   a replacement for that exact resolution. Its nested `resolved` value supplies
   `selected` when the procedure chooses one sense; `ambiguous` supplies
   candidates when it does not choose exactly one; `unresolved` means no
   candidate sense exists. These are contextual-selection values, not top-level
   output statuses. Where candidates exist, they carry scores and reasons —
   inspect them rather than inferring a nearest hit.
   `disambiguation.selected.concept` is distinct from `resolution.concept`.
   Ambiguous or unresolved contextual selection requires operator review;
   never fill the gap with a nearest hit.
3. **Relational question** → use `relation_query` on `onto_anchor`. For
   example `{"term":"sustainable growth rate", "relation_query":{"to":"net margin", "max_hops":2}}` traces the recorded constituent chain through return on equity.
   `{"term":"schema:hasPart", "relation_query":{}}` lists supported outgoing
   edges. Only assert the relationship actually stated by the directed,
   provenance-carrying path. `no_supported_path` means this bounded, partial
   graph lacks a path, not that the relation is false; an unresolved graph
   endpoint also produces `no_supported_path` because it has no graph identity;
   `budget_exhausted` means the hop bound cut the walk short — report it as
   bounded, never as absence. An inverse-property edge connects
   property *concepts*, never proves an instance has or is part of another
   instance. Do not call the graph when the task needs no relation.
4. **Validate an existing claim** → pass `validate: {concept, expect_namespace?, expect_label?}`
   to check that a concept URI exists, is current, is in the expected
   namespace, and has a consistent label. Read nested `validation.status` —
   warnings (`matched_synonym`, `not_a_class`, `obsolete_label_prefix`)
   mean the concept exists but something is off; failures (`not_found`,
   `deprecated`, `superseded`, `label_mismatch`, `wrong_namespace`) mean
   the claim should not be trusted.
5. **Domain or derived rung** → compute from the published identity (rung 1)
   or the recorded identity (rung 2). Cite the concept in your output so
   the claim is redeemable against the published anchor.
6. **Null resolution** → surface the original `term` and `resolution: null` as
   a limitation; emit no concept, `match_type`, or ontology tag, and proceed
   with the work. Never assign a private definition or substitute category.
   An optional later vocabulary addition lands through a deliberate, build-gated
   change to `hkask-bridge-ontology/src/derived.rs` with its identity, authority,
   and crate tests, but it is not required to close the current task.

## Regression case

All receipts executed live through `onto_anchor` (2026-10-01, batch-13 audit;
2026-12-20, Phases 1-4):

- Derived rung: `net margin` → tier `derived`, identity "net income / revenue",
  authority "operator ruling 2026-09-10 (stated three times)" — the ruling
  that fixed the pre-interest operating formula is the derived registry's
  first authority citation, and the term resolves there ever after.
- Domain rung with alternatives: `corporation` → tier `upper`,
  `sumo:Corporation` with the schema.org sense listed in `alternatives` —
  several vocabularies publishing the same
  word is the normal case; read them before relying on the chosen sense.
- Relation traversal (the skill's own documented example):
  `{"term":"sustainable growth rate","relation_query":{"to":"net margin","max_hops":2}}`
  → `path_found` through the recorded constituent chain
  (sustainable_growth_rate —has_constituent→ return_on_equity
  —has_constituent→ net_margin), each edge carrying its authority — only the
  relationship actually stated by the directed path is asserted.
- Match provenance (2026-12-20): `"sumo:Game"` → `match_type: "exact_concept_id"`;
  `"Game"` → `match_type: "exact_name"`; `"npm"` → `match_type: "exact_alias"`;
  `"margin, net"` → `match_type: "normalized_name"` (word-order reversal fired).
- No-match source pins (source inspection, not a live-server receipt):
  `term_resolution::tests::blank_and_unmatched_terms_return_none` covers blank
  and unmatched inputs, and
  `canonicalization_preserves_raw_terms_but_never_model_namespaces` pins raw
  unmatched candidates with no corresponding ontology tags or concepts.
- Validation mode (2026-12-20): `validate: {concept: "sumo:Game", expect_namespace: "SUMO", expect_label: "Game"}`
  → `validation.status: "ok"`; `expect_label: "Contest"` → `validation.status: "label_mismatch"`;
  `expect_namespace: "schema.org"` → `validation.status: "wrong_namespace"`;
  `concept: "sumo:ProbabilityFn"` → `validation.status: "not_a_class"` (warning);
  `concept: "sumo:Nonexistent"` → `validation.status: "not_found"`.

## Registry Templates

This skill owns no registry templates — it is the process surface over the
`onto_anchor` tool and the bridge crate's build-gated registry.

## Constraints

- Use only the anchors and edges `onto_anchor` returns; never invent a URI,
  an intermediate link, or a private definition.
- Read `match_type` before trusting a resolution. A `normalized_*` match
  required word-order reversal and is weaker evidence than an `exact_*` match.
- Optional context never mutates the exact index or the unchanged nested
  `resolution`. `disambiguation.selected.concept` is not `resolution.concept`
  and is not independent published authority. Ambiguous or unresolved
  contextual selection requires operator review and no nearest-hit filling.
- A null resolution is reported as a limitation and work proceeds without an
  ontology tag or substitute category. Contextual selection does not supply a
  concept.
- Validation `not_found` means absent from our pinned sources, not proof of
  global nonexistence. Validation warnings are advisories, not blocks.
- Implementation evidence for the exact/context distinction:
  `TOR:44-86,180-280` (`kask/crates/hkask-bridge-ontology/src/term_resolution.rs`),
  `DIS:72-99,263-330` (`kask/crates/hkask-bridge-ontology/src/disambiguation.rs`),
  and `OAT:59-78,234-263` (`crates/agent/src/tools/onto_anchor_tool.rs`).
- Optional derived-vocabulary compositions land in the derived registry with
  tests; published-source changes require new pinned files and build verification.
  `all_terms_are_official` checks named constants in the crate's test suite,
  without a local SDMX fixture or DLP exception.

## Verification

Before calling `relation_query`, verify hop bounds and that the source term resolved in `lisp_eval` (`OA-1`):
- form: `(and (eq source_resolved true) (numberp max_hops) (eq (- max_hops max_hops) 0) (if (eq has_to_term true) (and (>= max_hops 1) (<= max_hops 4)) (and (eq has_to_term false) (= max_hops 1))))`
- env: `{"source_resolved": <true|false>, "has_to_term": <true|false>, "max_hops": <int>}`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"OA-1","case":"path-2-hops","env":{"source_resolved":true,"has_to_term":true,"max_hops":2},"expected":true}
  {"gate":"OA-1","case":"neighbors-1-hop","env":{"source_resolved":true,"has_to_term":false,"max_hops":1},"expected":true}
  {"gate":"OA-1","case":"unresolved-source-fails-closed","env":{"source_resolved":false,"has_to_term":true,"max_hops":2},"expected":false}
  {"gate":"OA-1","case":"null-source-fails-closed","env":{"source_resolved":null,"has_to_term":true,"max_hops":2},"expected":false}
  {"gate":"OA-1","case":"float-hops-fails","env":{"source_resolved":true,"has_to_term":true,"max_hops":2.0},"expected":false}
  {"gate":"OA-1","case":"string-has-to-term","env":{"source_resolved":true,"has_to_term":"false","max_hops":2},"expected":false}
  ```

Before sending work that names domain terms, verify that null resolutions carry
no concept, input failures are not treated as no-match results, and no deprecated
term is used without replacement via `lisp_eval` (`OA-2`). A null resolution
may remain a reported limitation and never acquires a substitute concept:
- form: `(begin (define is-array (lambda (v) (or (eq v (list)) (and (listp v) (not (is_null v)))))) (define count-null-concept-violations (lambda (rs) (if (is_null rs) 0 (+ (if (and (is_null (assoc "resolution" (car rs))) (not (is_null (assoc "concept" (car rs))))) 1 0) (count-null-concept-violations (cdr rs)))))) (define count-input-errors (lambda (rs) (if (is_null rs) 0 (+ (if (is_null (assoc "error" (car rs))) 0 1) (count-input-errors (cdr rs)))))) (define dep-unreplaced (lambda (row) (let ((res (assoc "resolution" row))) (and (listp res) (stringp (assoc "status" res)) (string= (assoc "status" res) "deprecated") (is_null (assoc "replacement" res)) (is_null (assoc "superseded_by" res)))))) (define count-dep-unreplaced (lambda (rs) (if (is_null rs) 0 (+ (if (dep-unreplaced (car rs)) 1 0) (count-dep-unreplaced (cdr rs)))))) (and (is-array results) (= (count-null-concept-violations results) 0) (= (count-input-errors results) 0) (= (count-dep-unreplaced results) 0)))`
- env: `{"results": [{"term": "...", "resolution": {...}|null, "error": "..."|null}]}` — each row is the native `onto_anchor` result; the gate inspects `resolution.status == "deprecated"` without `replacement`/`superseded_by` directly and rejects any legacy top-level `concept` beside a null `resolution`.
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"OA-2","case":"clean-derived","env":{"results":[{"term":"net margin","resolution":{"concept":"net_margin","match_type":"exact_name"}}]},"expected":true}
  {"gate":"OA-2","case":"null-resolution-limitation","env":{"results":[{"term":"zephyr coefficient","resolution":null}]},"expected":true}
  {"gate":"OA-2","case":"null-concept-is-no-concept","env":{"results":[{"term":"zephyr coefficient","resolution":null,"concept":null}]},"expected":true}
  {"gate":"OA-2","case":"null-resolution-with-legacy-concept-fails","env":{"results":[{"term":"zephyr coefficient","resolution":null,"concept":"legacy:concept"}]},"expected":false}
  {"gate":"OA-2","case":"input-error-is-not-no-match","env":{"results":[{"term":"","resolution":null,"error":"blank term"}]},"expected":false}
  {"gate":"OA-2","case":"deprecated-without-replacement-fails","env":{"results":[{"term":"old_metric","resolution":{"concept":"old_metric","status":"deprecated"}}]},"expected":false}
  {"gate":"OA-2","case":"deprecated-with-replacement-passes","env":{"results":[{"term":"old_metric","resolution":{"concept":"old_metric","status":"deprecated","superseded_by":"new_metric"}}]},"expected":true}
  {"gate":"OA-2","case":"non-list-results-fail","env":{"results":"oops"},"expected":false}
  {"gate":"OA-2","case":"null-results-fail-closed","env":{"results":null},"expected":false}
  ```

For relational claims, cite the returned directed edge path and
its authority, or state that no supported path was found within the bound;
labels alone are not graph evidence.
