# hkask-bridge-ontology

Ontology bridge — the single source of truth for ontology vocabulary and the
dual-axis domain-selection logic in hKask.

## Architectural invariant

Ontologies are domain maps; MCP servers are functional-area maps; these are
orthogonal. No ontology vocabulary lives inside an MCP server. Every server
that does tagging depends on this crate.

## Two universal axes (P5.4) + domain supplements (P8.1)

- **State axis** — Dublin Core + BIBO + CiTO (`dc_bibo`): the "what is this"
  noun dimension. Always available.
- **Process axis** — PKO (`pko`): the "how did this come to be" verb dimension.
  Always available.
- **Domain supplements** — RDF Data Cube, SEPIO, GOLEM, ML-Schema
  and OMC: layered on top where the universal axes aren't specific enough.
  Only explicitly cube-shaped output selects the `data_cube` artifact anchor;
  a statistical provider hint alone does not establish an RDF cube.

Explicit artifact mappings use Dublin Core, PKO, or a named domain supplement.
Unknown and empty hints return `None` rather than inventing an anchor.

## Modules

| Module | Ontology | Axis |
|--------|----------|------|
| `dc_bibo` | Dublin Core + BIBO + CiTO | State (universal) |
| `pko` | Procedural Knowledge Ontology | Process (universal) |
| `sepio` | Scientific Evidence and Provenance Information Ontology | Domain supplement (scientific evidence) |
| `golem` | GOLEM narrative ontology | Domain supplement (narrative) |
| `ml_schema` | ML-Schema | Domain supplement (ML training) |
| `data_cube` | W3C RDF Data Cube (`qb:`), three named constants over the pinned full vocabulary | Domain supplement (RDF statistical cubes) |
| `omc` | MovieLabs Ontology for Media Creation | Domain supplement (media) |
| `axis` | Domain-selection logic | `OntologyAxis`, `OntologyNamespace`, `OntologyAnchor`, `select_ontology_anchor` |
| `sumo` | Named SUMO concepts emitted by hKask code | Upper ontology |
| `schema_org` | Curated schema.org predicate menu for assertion extraction | General vocabulary |
| `published` | Pinned published-source index (see coverage and exceptions below) | `terms`, `get`, `lookup`, `contains` |
| `term_resolution` | Published/derived Option resolution | `resolve_term`, `canonicalize_terms`, `TERM_RESOLUTION_PROTOCOL` |
| `ontology_graph` | Bounded, source-backed concept relations | `graph().traverse(from, to, max_hops)` |

## Usage

```rust
use hkask_bridge_ontology::{dc_bibo, pko, sumo, axis};

// Universal vocabulary.
let title = dc_bibo::TITLE;            // "dcterms:title"
let step = pko::STEP_EXECUTION;        // "pko:StepExecution"

// Named upper-ontology constants (the full distribution resolves through published).
let corp = sumo::CORPORATION;          // "sumo:Corporation"
let quantity = sumo::QUANTITY;         // "sumo:Quantity"

// Domain selection.
let anchor = axis::select_ontology_anchor("research");

// Model output supplies descriptive candidates only; the bridge owns authority.
let terms = hkask_bridge_ontology::term_resolution::canonicalize_terms([
    "corporation",
    "quantity",
    "zephyr coefficient",
]);
assert_eq!(terms.ontology_tags["sumo"], [sumo::CORPORATION, sumo::QUANTITY]);
assert_eq!(terms.concepts, [sumo::CORPORATION, sumo::QUANTITY]);
assert!(terms.candidate_terms.iter().any(|term| term == "zephyr coefficient"));
```

## Full published vocabularies (`sources/`)

`sources/SOURCES.lock` pins each vendored file by upstream URL, version,
SHA-256 and license. `build.rs` verifies the pins and compiles an embedded
`published` index with concept IDs, kinds, names/labels, directly stated
parents and inverse properties, source files, and the source's definition
**when one is supplied**. Publisher-stated deprecation or supersession is
reported separately as `status`, never inserted into `definition`. `published::lookup` can return multiple exact senses;
named constants in the bridge modules are consumer menus, not the extent of the
published index. No OWL/KIF axioms are evaluated.

Current indexed coverage: the complete pinned SUMO distribution (excluding
`tiny*` test subsets); all layers of schema.org 30.1; DCMI terms/types,
BIBO, CiTO, PKO with P-Plan and PROV, SEPIO, GOLEM with CIDOC-CRM and LRMoo,
OMC, ML-Schema, RDF/RDFS and W3C RDF Data Cube from their pinned published
sources. The RDF Data Cube `cube.ttl` is pinned in `sources/SOURCES.lock`
(2014 Recommendation, publisher-asserted PDDL 1.0 license).
For source versions and individual license terms, consult `sources/SOURCES.lock`
(SUMO's `Merge.kif` carries the IEEE notice).

Coverage limits: `data_cube` selects `qb:DataSet`, `qb:DataStructureDefinition`
and `qb:Observation`; former local `sdmx:` Information Model aliases without
matching published RDF classes are removed, not rebranded as `qb:` terms.
DOLCE-Lite-Plus is not pinned or indexed: the five unlicensed `dlp:` constants
were removed from `golem`, and the corpus rejects retired `dlp:` predicates.
A pinned source may omit a definition; do not supply one on its behalf.

`resolve_term(term) -> Option<TermResolution>` walks: pinned domain sources
(RDF Data Cube and the other domain vocabularies) → derived concepts → full
SUMO (`upper`) → full schema.org (`general_vocabulary`) → published Dublin
Core/BIBO/CiTO (`state_axis`). The first actual sense is the resolution; other
found senses appear in `alternatives`, with each published sense's source and
its definition when present. Blank and unmatched terms return `None`; only
actual published/derived matches receive a `TermResolution`, and `MatchType`
contains real match kinds only. Canonicalization preserves trimmed raw
unmatched candidate terms without adding ontology tags or concepts. For an
unmatched term the agent returns `resolution: null`; this is a coverage
limitation, so work proceeds without an ontology tag and without a private
definition or substitute category. Artifact-axis selection via
`axis` is separate: unknown and empty hints return `None`, while an explicit
domain mapping selects its published artifact anchor; an explicit `sumo` hint
selects `sumo:Entity` legitimately. `TERM_RESOLUTION_PROTOCOL` is
`published-term-resolution-v4`; stale or mismatched tagged records require
re-tagging, not an implicit upgrade. To update a vocabulary, re-vendor from
the new pinned version and update the lock, never hand-edit a source.

## Thin dependency surface

Pure Rust vocabulary + selection logic with serialization/schema derives; the
only build dependency is `sha2` for source pinning. No reasoners, OWL
reasoning or graph databases. The read-only concept graph contains only
sourced edges: derived-concept constituents that resolve to distinct
published/derived identities, and the parents and inverse properties each
published source row states directly. No inferred or transitive edge is added.
A path connects concepts, not instances; an absent path is not a negative fact.
Unresolved endpoints have no graph identity and yield `no_supported_path` with
no edges; legitimate published SUMO concept resolutions remain traversable.
Directed BFS discovers at most 256 nodes and 4 hops; neighbor queries return at
most 256 outgoing edges. Both return an explicit budget status instead of
silently reporting an incomplete result as absence. The agent tool returns
top-level `term` and nested `resolution` (`null` for no match), an optional
`error` string for input failures, and existing optional `traversal` (the
relation-query result), `disambiguation`, and `validation` fields.
