---
name: onto-anchor
description: Anchor domain terms via the onto_anchor tool and the P8.3 ladder — pinned domain sources (including RDF Data Cube `qb:`), derived, full SUMO, full schema.org, published DC/BIBO/CiTO state-axis senses, 5W1H core. Returns source definitions when supplied and alternative senses; nothing is ever untagged.
audience: user
---

# Onto-Anchor

Ontological anchoring in zed-kask follows one canonical pattern, defined in
`hkask-bridge-ontology` and implemented across the fleet. This skill is that
pattern's process surface for term anchoring; the `onto_anchor` tool is its
mechanical step.

## Initial and target condition

- **Initial condition:** the term as it will appear in the output, whether the claim depends on a relation to another term, and any optional context terms supplied for disambiguation.
- **Target condition (per term):** the term carries a non-core anchor (rungs 1–5) cited in the output, or its core anchor plus a filed ruling request. When context is supplied, the caller reads both the unchanged top-level exact `TermResolution` and the additional `Disambiguation` result before choosing a sense; a relational claim cites the returned directed edge path, or states `no_supported_path` within the bound.
- **One-shot closure:** a resolution is one deterministic tool call, so there is no in-session iteration. A passing Check is the returned non-core anchor; a coarse anchor's terminal action is the filed operator-ruling request. A failed Check (`no_supported_path`, `budget_exhausted`) reports the bound and stops — never as absence. The improvement loop is the operator ruling → `derived.rs` entry → crate test → rebuild, after which the term resolves at rung 2.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|------|------|-------------------|
| Resolve a term; traverse a relation | D | `onto_anchor` tool output |
| Decide which words are domain terms worth anchoring | P | operator, via the ruling request and review of the output |
| Record a ruling | D | `cargo test -p hkask-bridge-ontology` (the ruling's guards: `every_entry_cites_authority` plus the per-term tests; `all_terms_are_official` guards the published-source constants) |

## When to Use

- Before naming, classifying, or computing with a domain concept (a ratio,
  a process, an entity type, a risk) in an answer, a report, or code.
- When a claim depends on a relation between two concepts ("is ROE a
  constituent of the sustainable growth rate?") — use `relation_query`.
- When a term lands on the core rung and needs an operator ruling recorded in
  the derived registry.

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
ladder (P8.3, `axis.rs` and the bridge root docs):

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
   when no domain or derived concept fits. A metric with no published
   term is a `sumo:Quantity`.
4. **General vocabulary** — the full schema.org release, after SUMO so a
   formal category is preferred.
5. **State-axis senses** — published Dublin Core, BIBO and CiTO after
   schema.org; artifact-axis selection is separate from this term walk.
6. **Interrogative ground** — the 5W1H core: the guaranteed final rung.

`published-term-resolution-v2` marks the current canonicalization; older
records require re-tagging. A published resolution carries the source file
and its own `definition` **if supplied** (an absent definition is omitted,
not emitted as `null` or inferred). Publisher deprecation/supersession is
reported in a separate `status` field — the values are `"deprecated"`
and `"superseded_by:<concept>"`, and neither is ever to be treated
as a definition. Read `status` before relying on a published sense. When
several vocabularies publish the same word, every other sense
is listed in `alternatives` (schema.org's `Game` is a creative work; SUMO's
is a contest) — read them before relying on the chosen sense.

**The invariant: nothing is ever untagged.** The walk always terminates on a
real anchor. There is no "unanchored" verdict — a term that lands on the core
rung carries the ruling path: the anchor is real but coarse, and an operator
ruling (recorded in the derived registry) improves it.

## Where the pattern is implemented

- **Per-tool output anchors**: MCP servers that tag their results attach a
  bridge concept to the tool output's `ontology` field — e.g. the scenarios
  server's `ontology_anchor`
  (`kask/mcp-servers/hkask-mcp-scenarios/src/ontology.rs`).
  Coverage is per server, not fleet-wide; an untagged tool output is not an
  anchor — resolve its terms with `onto_anchor`.
- **Per-term anchors**: corpus chunk tagging and hMem content tagging are
  the reference implementations — a term with a real published concept anchors
  at rung 1; a term no domain source publishes anchors on `sumo:Quantity`
  (rung 3).
- **Term resolution and relation traversal for the agent**: `onto_anchor`
  resolves any term as before. An optional `relation_query` asks for outgoing
  neighbors (no `to`; `max_hops` must be 1, its default) or a bounded directed
  path (`to` term; `max_hops` 1–4, default 2). Each edge states its relation and authority. The graph
  includes resolved derived-concept constituents and, from every pinned
  published source (not only SUMO and schema.org), each directly stated
  parent (`has_parent`) and inverse property (`inverse_of`). It adds no
  inferred or transitive edges and contains no facts about particular
  instances.

## Instructions

1. **Resolve before reasoning.** Call `onto_anchor` with the term before
   naming, categorizing, or computing with it.
2. **Optional context** → read both results before choosing a sense. The
   top-level exact `TermResolution` is unchanged; context does not mutate the
   exact index. The additional `disambiguation` result is contextual
   selection, not a replacement for that exact resolution. `resolved` supplies
   `selected` when the procedure chooses one sense; `ambiguous` supplies
   candidates when it does not choose exactly one; `unresolved` means no
   candidate sense exists. Where candidates exist, they carry scores and
   reasons — inspect them rather than inferring a nearest hit.
   `disambiguation.selected.concept` is distinct from the top-level exact
   `concept`. Ambiguous or unresolved contextual selection requires operator
   review; never fill the gap with a nearest hit.
3. **Relational question** → use `relation_query` on `onto_anchor`. For
   example `{"term":"sustainable growth rate", "relation_query":{"to":"net margin", "max_hops":2}}` traces the recorded constituent chain through return on equity.
   `{"term":"schema:hasPart", "relation_query":{}}` lists supported outgoing
   edges. Only assert the relationship actually stated by the directed,
   provenance-carrying path. `no_supported_path` means this bounded, partial
   graph lacks a path, not that the relation is false; `coarse_anchor` forbids
   traversal; `budget_exhausted` means the hop bound cut the walk short —
   report it as bounded, never as absence. An inverse-property edge connects
   property *concepts*, never proves an instance has or is part of another
   instance. Do not call the graph when the task needs no relation.
4. **Domain or derived rung** → compute from the published identity (rung 1)
   or the recorded identity (rung 2). Cite the concept in your output so
   the claim is redeemable against the published anchor.
5. **Core rung** → the anchor is real but coarse. Surface the term with its
   core anchor and request a ruling from the operator. The ruling closes the
   loop through a deliberate, build-gated code change: it lands as an entry
   in the derived registry (`hkask-bridge-ontology/src/derived.rs`) with its
   identity and authority, tested with the crate's suite — vocabulary
   changes are exactly the kind that should be build-gated, not
   runtime-mutable. The term resolves there ever after. Never assign a
   private definition in the meantime — fabricated ontology terms are a
   documented failure mode (63 of 70 financial URIs were invented before the
   2026-08-29 purge), and semantic mislabeling passes every structural check
   (observed 2026-09-10: a "net margin" that was a pre-interest operating
   formula survived two operator corrections and a 112-green test suite —
   the ruling that fixed it is the derived registry's first authority
   citation).

## Regression case

All receipts executed live through `onto_anchor` (2026-10-01, batch-13 audit):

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

## Registry Templates

This skill owns no registry templates — it is the process surface over the
`onto_anchor` tool and the bridge crate's build-gated registry.

## Constraints

- Use only the anchors and edges `onto_anchor` returns; never invent a URI,
  an intermediate link, or a private definition.
- Optional context never mutates the exact index or the unchanged top-level
  exact `TermResolution`. `disambiguation.selected.concept` is not the
  top-level exact `concept` and is not independent published authority;
  matching remains exact, never fuzzy. Ambiguous or unresolved contextual
  selection requires operator review and no nearest-hit filling.
- A core result keeps the existing operator-ruling path; contextual selection
  does not replace it.
- Implementation evidence for the exact/context distinction:
  `TOR:24-85` (`kask/crates/hkask-bridge-ontology/src/term_resolution.rs`),
  `DIS:72-99,263-330` (`kask/crates/hkask-bridge-ontology/src/disambiguation.rs`),
  and `OAT:54-69,238-263` (`crates/agent/src/tools/onto_anchor_tool.rs`).
- Operator-ruling compositions land in the derived registry with tests;
  published-source changes require new pinned files and build verification.
  `all_terms_are_official` checks named constants in the crate's test suite,
  without a local SDMX fixture or DLP exception.

## Verification

Before calling `relation_query`, verify hop bounds and non-coarse source status in `lisp_eval` (`OA-1`):
- form: `(and (eq is_coarse_source false) (numberp max_hops) (eq (- max_hops max_hops) 0) (if (eq has_to_term true) (and (>= max_hops 1) (<= max_hops 4)) (and (eq has_to_term false) (= max_hops 1))))`
- env: `{"is_coarse_source": <true|false>, "has_to_term": <true|false>, "max_hops": <int>}`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"OA-1","case":"path-2-hops","env":{"is_coarse_source":false,"has_to_term":true,"max_hops":2},"expected":true}
  {"gate":"OA-1","case":"neighbors-1-hop","env":{"is_coarse_source":false,"has_to_term":false,"max_hops":1},"expected":true}
  {"gate":"OA-1","case":"coarse-null-fails-closed","env":{"is_coarse_source":null,"has_to_term":true,"max_hops":2},"expected":false}
  {"gate":"OA-1","case":"float-hops-fails","env":{"is_coarse_source":false,"has_to_term":true,"max_hops":2.0},"expected":false}
  {"gate":"OA-1","case":"string-has-to-term","env":{"is_coarse_source":false,"has_to_term":"false","max_hops":2},"expected":false}
  ```

Before sending work that names domain terms, verify that every term is anchored (or carries its core anchor with a ruling request) and no deprecated term is used without replacement via `lisp_eval` (`OA-2`):
- form: `(and (numberp unanchored_terms) (numberp deprecated_used_without_replacement) (numberp core_terms_without_ruling_request) (= unanchored_terms 0) (= deprecated_used_without_replacement 0) (= core_terms_without_ruling_request 0))`
- env: `{"unanchored_terms": <int>, "deprecated_used_without_replacement": <int>, "core_terms_without_ruling_request": <int>}`
- receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
  ```lisp-receipts
  {"gate":"OA-2","case":"clean","env":{"unanchored_terms":0,"deprecated_used_without_replacement":0,"core_terms_without_ruling_request":0},"expected":true}
  {"gate":"OA-2","case":"unanchored-nonzero","env":{"unanchored_terms":1,"deprecated_used_without_replacement":0,"core_terms_without_ruling_request":0},"expected":false}
  {"gate":"OA-2","case":"non-numeric","env":{"unanchored_terms":"0","deprecated_used_without_replacement":0,"core_terms_without_ruling_request":0},"expected":false}
  ```

For relational claims, cite the returned directed edge path and
its authority, or state that no supported path was found within the bound;
labels alone are not graph evidence.
