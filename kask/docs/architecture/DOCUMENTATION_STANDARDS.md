---
title: "Documentation Standards"
audience: [contributors authoring or editing documentation in `kask/docs/`]
last_updated: 2026-12-29
version: "0.41.2"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# Documentation Standards

| Topic | Section |
| --- | --- |
| Mandatory 7-field frontmatter | [§2 Metadata header](#2-metadata-header-mandatory) |
| Lifecycle, `<80` file cap, 70 target | [§3 Lifecycle](#3-lifecycle) |
| Mermaid-First & `DIAGRAM_ALIGNMENT` | [§4 Mermaid diagrams](#4-mermaid-diagrams) |
| Footnoted citations & locations | [§5 Sourced-Ideas Mandate](#5-sourced-ideas-mandate) · [§6 Document location policy](#6-document-location-policy) |
| Four-exemplar Writing Excellence rubric | [§9 Writing Excellence](#9-writing-excellence) · [Appendix A](#appendix-a-writing-excellence-protocol) |
| Pre-merge verification checklist | [§10 Verification checklist](#10-verification-checklist) |

## 1. Purpose

This standard governs every markdown document under `kask/docs/` (the repo-root `docs/` is upstream Zed's book and is out of scope). It
operationalises the MDS taxonomy[^mds] and enforces the
non-negotiable biases of this project:

1. **Mermaid-First Visualization Mandate** — diagrams live inline in
   the documents they describe.
2. **Sourced-Ideas Mandate** — no claim presents itself as
   team-originated; every significant design choice carries a footnoted
   citation with a URL.
3. **Writing Excellence Mandate** — every document must pass at least
   three of the four perspective tests defined in Appendix A (Hopper,
   Lovelace, Schriver, Gentle). The original `WRITING_EXCELLENCE.md`
   was absorbed into Appendix A during the 2026-06-24 consolidation.
4. **Stewardship Mandate** — documents that introduce, describe, or
   modify a context of participant collaboration honour the
   stewardship principles grounded in [`PRINCIPLES.md`](core/PRINCIPLES.md).
    Specifically: declare the shared goal of the context (PS-01),
    document the bounded lexicon of its domain (PS-02), name the mode
    of play it supports (PS-03), and prefer invitational over
    imperative voice (PS-12). ADRs additionally include a Procedural
    Rhetoric section per PS-05.

The Writing Excellence protocol defines the voice, style, structural
discipline, and quality rubric for the corpus (see Appendix A). It grounds
itself in the work of four women whose contributions to technical communication
define excellence: Grace Hopper (clarity as access), Ada Lovelace (precision as
vision), Karen Schriver (design for the reader), and Anne Gentle
(documentation as living system). The protocol is not aspirational — it
is the operational quality standard that governs publication decisions.

The metadata, diagram, citation, and writing excellence conventions below implement these biases. Violations block publication.

**Role:** This document is the verification gate. It confirms that documentation is correct and complete. [`MDS.md`](core/MDS.md) §9 governs the documentation structure — what to create and where to put it.

---

## 2. Metadata header (mandatory)

Every document directly under `kask/docs/**` (excluding `archive/`) MUST
begin with YAML frontmatter delimited by `---` containing the following
seven fields. The header format shown below uses the 5-category MDS taxonomy
per [`core/MDS.md`](core/MDS.md) §2 (Five Categories):

```yaml
---
title: "Document Title"
audience: [role, list]
last_updated: 2026-12-09
version: "MAJOR.MINOR.PATCH"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---
```

Conventions:

| Field | Rule |
|-------|------|
| Version | Document-semantic versioning[^semver], independent of the product release. MAJOR = breaking restructure; MINOR = substantive new content; PATCH = typo/correction. The product release is recorded in the document body or release manifest, not inferred from this field. |
| Last-Updated | ISO 8601 date on every content-bearing edit[^iso8601]. |
| Status | Exactly one of five values: `Draft`, `Proposed`, `Active`, `Deprecated`, or `Superseded`. `Proposed` is reserved for an operator-retained, not-yet-authorized plan under `kask/docs/plans/`; it is not evidence of implementation. `Deprecated` and `Superseded` documents are removed from the active tree (`git rm`) at the next review; git history is the canonical archive of record. |
| Audience | Named roles; avoid "everyone." |
| MDS Categories | One or more of the 5 MDS categories defined in [`core/MDS.md`](core/MDS.md) §2: `domain`, `composition`, `trust`, `lifecycle`, `curation`. See [`MDS.md`](core/MDS.md) §9.1 for category → directory mapping. |
| Domain | Optional for cross-cutting documents; mandatory for domain-specific documents. |

## 3. Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Draft
    Draft --> Proposed: operator retains plan for decision
    Draft --> Active: first merged current-state revision
    Proposed --> Active: implementation begins and claims are re-grounded
    Proposed --> Removed: rejected, superseded, or implemented; successor recorded
    Active --> Active: content edits (PATCH/MINOR)
    Active --> Deprecated: replacement written
    Active --> Superseded: wholesale rewrite at new path
    Active --> Removed: condensation; successor recorded
    Deprecated --> Removed: git rm in follow-up commit
    Superseded --> Removed: git rm; replacement carries Replaces header
    Removed --> [*]
    note right of Removed
        Recoverable via
        git log --diff-filter=D
        + git show sha:path
    end note
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STD-001
verified_date: 2026-12-28
verified_against: kask/docs/architecture/DOCUMENTATION_STANDARDS.md:51-182; kask/docs/README.md:57-68
status: VERIFIED
-->

**Git history is the archive of record.** No archive index or migration guide is required. Superseded documents are removed from the active tree via lifecycle policy; their content is recoverable from git history. An operator-retained `Proposed` plan is not an archive: it remains under `kask/docs/plans/` while the product decision is open and explicitly states that it is a plan rather than an implementation record. No current-state document may include backward-compatibility references, migration notes, or `formerly`/`previously known as` annotations — git history serves that purpose.

**Condensation requirement (operator ruling 2026-12-01):** The active docs tree remains capped at **fewer than 80 files** on the all-files basis (`find kask/docs -type f | wc -l`), with a working **target of 70 files**. As of 2026-12-29, the tree holds **73 files**: 72 Markdown documents plus the live `principle-constraints.yaml` inventory. Three operator-retained `Proposed` plans remain under `plans/`; active-document folds may continue without deleting open work. Check the cap voluntarily with `kask/scripts/check-docs-count-gate.sh` (advisory agent tool; unwired from push/CI enforcement by operator mandate 2026-10-31).

Condensation rules apply to every leaf document without a formal role. Fold any unlinked, duplicate, or superseded document into its natural successor, or delete it. Delete stale plans and completed plans rather than archiving them; git history preserves the full content. (Historical cap trajectory: set 2026-08-28, raised to 85 on 2026-10-07, lowered to 80 with a 70-file target on 2026-12-01.)

Git history is the project's Architecture Repository[^archrepo]. Retired
documents are recoverable through `git log --all --diff-filter=D -- <path>`
followed by `git show <sha>:<path>`. The `docs/archive/` directory is
gitignored and kept on disk for personal reference, organized by date
(`docs/archive/YYYY-MM-DD-<label>/`). Archived documents must not be
linked from the active tree. No active-tree document may describe retired
or removed subsystems (see [`AGENTS.md`](../../../AGENTS.md) and `.rules`).

## 4. Mermaid diagrams

### 4.1 When a diagram is required

A Mermaid diagram[^mermaid] is required whenever the text describes any of:

| Concept | Preferred diagram type |
|---------|----------------------|
| Component relationships | `graph TD` / `flowchart` / C4 container |
| Sequence of interactions | `sequenceDiagram` |
| Lifecycle or state transitions | `stateDiagram-v2` |
| Data model | `erDiagram` |
| Class/type hierarchies | `classDiagram` |
| Project timeline | `gantt` |
| Decision branches | `flowchart LR` with diamonds |

The Mermaid specification is published at <https://mermaid.js.org/>.

### 4.2 DIAGRAM_ALIGNMENT metadata and Proposed exception

Every Mermaid block that describes current or implemented structure MUST be followed by an HTML comment of this form:

```html
<!-- DIAGRAM_ALIGNMENT
id: DIAG-<AREA>-<NNN>
verified_date: YYYY-MM-DD
verified_against: path/to/evidence[:line]
reference_sources: optional citation keys
status: VERIFIED | STALE | DEPRECATED
-->
```

The `id` is globally unique across the corpus and is registered in the diagram registry. Two contiguous Mermaid views of one subject MAY share the following metadata block only when the registry maps that ID to the complete source range and `verified_against` covers both views. The `verified_against` field MUST cite a code file, a shipping configuration, or an external canonical reference — not another prose document.

**Operator-retained Proposed exception.** A document with `status: "Proposed"` is a future-state plan, not current-state authority. It may omit implementation `DIAGRAM_ALIGNMENT` metadata only when all three conditions hold:

1. it lives under `kask/docs/plans/`;
2. before its first Mermaid block it explicitly states at document level that it is a plan, not an implementation record, and that implementation is not yet authorized; and
3. the Mermaid block depicts that conceptual future state rather than claiming current structure.

Such a block is marked conceptual by the `Proposed` frontmatter plus that explicit document-level statement and is excluded from the implementation diagram registry until implementation begins. Once implementation begins, the document must become `Active` or be replaced by a current-state successor, and every surviving Mermaid block must gain normal implementation alignment. `Draft`, `Active`, `Deprecated`, and `Superseded` documents receive no conceptual exception: their current-state Mermaid remains strictly aligned.

This convention follows the Peripheral project's Mermaid-alignment practice[^peripheral-diagrams] while preserving an explicit IS/OUGHT boundary for operator-retained plans.

**Self-illustration exemption (added 2026-09-30).** The standards document's own illustrative diagrams — which depict the standard's definitions rather than the tree's structure — are exempt from `DIAGRAM_ALIGNMENT` registration; the diagram registry names them as the exception. `architecture/DOCUMENTATION_STANDARDS.md` §3's lifecycle diagram is the one current instance.

### 4.3 Styling conventions

- Prefer `TD` (top-down) for component graphs, `LR` (left-right) for
  linear pipelines.
- Use GitHub-safe rendering — avoid experimental Mermaid features.
- Node labels: `[Type<br/>detail]` for two-line clarity.
- Subgraphs when logical grouping improves readability; otherwise avoid.
- Colours via Mermaid `style` statements, not CSS.

## 5. Sourced-Ideas Mandate

### 5.1 Rule

Every `##`-level section in any architecture, specifications, or
standards document that introduces a **design choice, convention,
pattern, or architectural claim** MUST reference at least one external
source via an APA 7th-edition footnote[^apa7]. Internal cross-references
do **not** satisfy this rule.

Sections that are **pure cross-reference tables** (traceability matrices,
phase-alignment tables, internal index-of-index sections) are scope-exempt
— they describe, not decide. A scope-exempt `##` section SHOULD include a
one-line annotation naming the authoritative sections it indexes, so the
exemption is visible to reviewers.

The rule codifies the Sourced-Ideas Mandate set out in the user prompt
that commissioned this corpus: *"No design choice, best practice, pattern,
or process is treated as originating from the team. Every significant
design choice, structure, abstraction, or convention must carry footnotes,
source citations, and web links…"* The "significant design choice" gate
is narrower than "every section"; this rule enforces the narrower gate.

### 5.2 Citation format

Footnote references use `[^key]` inline and definitions at the bottom of
the document:

```markdown
[^key]: Author, A. (Year). *Title* (edition). Publisher. https://url/path.
    Optional one-line annotation explaining why this source is cited here.
```

Acceptable source classes, in order of preference:

1. Peer-reviewed publications, standards documents (RFCs, ISO, IETF, W3C).
2. Primary-source books and academic papers with DOIs or stable URLs.
3. Reference implementations and specifications of named open-source projects.
4. Official documentation sites of named open-source projects.
5. Named authors' technical blog posts — acceptable for pattern-naming
   conventions (e.g., ADRs per Nygard).

Unacceptable:

- Marketing pages with no technical content.
- Wikipedia as the sole source for a claim.
- "Team convention" — every convention must trace to prior art.

### 5.3 Enforcement

Reviewers check by running `grep -c '\[\^' <document>.md` and confirming ≥ 1 citation per `##`-level section (scope per §5.1).

## 6. Document location policy

### 6.1 Rule

All specifications, reports, plans, decisions, and architectural documentation
MUST reside under `kask/docs/`. The only documentation permitted inside crate
directories (`crates/*/`)
is a `README.md` providing context to coding agents working in that crate.

This ensures:

- Centralised management of the specification corpus.
- No hidden or orphaned documentation scattered across workspace subtrees.
- A single search path for architectural decisions and design rationale.
- No duplication between crate-local docs and root docs.

### 6.2 What belongs where

For the authoritative MDS category → directory mapping, see [`MDS.md`](../architecture/core/MDS.md) §9.1. The table below reflects the condensed tree. `explanation/`, `status/`, and `qa/` are not standalone top-level classes; operator-retained Proposed plans are the narrow exception and live under `kask/docs/plans/`.

| Content | Location |
|---------|----------|
| Architecture, design docs, standards | `kask/docs/architecture/` |
| Foundational charters and taxonomy | `kask/docs/architecture/core/` |
| Reference documentation (MCP servers, skills, settings) | `kask/docs/reference/` |
| Per-crate Diataxis docs | `kask/docs/diataxis/` |
| Prior-art research findings (operator-authorized class, introduced 2026-09-16) | `kask/docs/research/` |
| Operator-retained, not-yet-authorized plans (`status: "Proposed"`) | `kask/docs/plans/` |
| Plain-text evidence companions (durable tool-run logs, adoption-gate records; introduced 2026-09-28) | Beside their governing document, referenced from it, never standalone |
| Consolidated Mermaid diagram files | `kask/docs/diagrams/` + `DIAGRAMS_INDEX.md` |
| Portal / navigation | `kask/docs/README.md` |
| Crate coding context (brief) | `<workspace>/crates/<crate>/README.md` |

### 6.3 Enforcement

Any `docs/` directory found inside a crate (other than containing solely a
`README.md`) is a violation. Agents discovering such directories MUST relocate
the documents to the appropriate `kask/docs/` subtree and
remove the crate-level directory.

## 7. Naming conventions

Naming conventions below align with POSIX portable filename rules[^posix-filename] and with the Rust API Guidelines naming conventions[^rust-api-guidelines-naming] where applicable.

| Artifact | Naming rule |
|----------|-------------|
| Directory | Lowercase, singular or plural as semantically natural (`architecture/`, `reference/`, `archive/`) |
| Document | UPPER_SNAKE_CASE for canonical specifications; `README.md` per directory |
| ADR | `ADR-NNN-kebab-case-title.md`, three-digit zero-padded numbering |
| Diagram id | `DIAG-<AREA>-<NNN>` — area is a 3–10 letter scope tag (`STD`, `VISION`, `APP`, `DATA`, etc.) |
| Local archive snapshot | `docs/archive/YYYY-MM-DD-<label>/` — gitignored, kept on disk for personal reference |

## 8. Cross-references

Relative-path cross-referencing is the docs-as-code norm[^gentle-code]: portable across hosts, survives repository moves, and is machine-checkable.

Links are always relative. Use the forms shown below — `text` followed by
`(relative/path)` for files and `(relative/path:line)` for precise code
references. Absolute URLs are reserved for external citations (§5.2). Broken links fail the
verification gate. The active corpus must not link to `docs/archive/`
paths because that directory is gitignored — references to retired
content should either describe the content inline (with date and reason)
or point to git history (`git log --diff-filter=D -- <path>`).

```markdown
[Docs Like Code](https://www.docslikecode.com/)
<!-- Example relative links (update for your repository structure) -->
<!-- [PRINCIPLES.md](core/PRINCIPLES.md) -->
<!-- [agent_paths](../../crates/hkask-types/src/agent_paths.rs) -->
```

(Example paths above resolve against the `kask/docs/architecture/` directory. External
URLs like the first example are not checked by the link gate — only relative
cross-references within the repository are verified.)


## 9. Writing Excellence

The voice, style, and quality discipline for this corpus is defined in
Appendix A (Writing Excellence Protocol). That protocol
operationalizes four independent dimensions of documentation
quality — each grounded in the work of a woman who shaped the field:

| Dimension | Exemplar | Test |
|-----------|----------|------|
| Accessibility | Grace Hopper | Can a zero-context reader accomplish the task? |
| Precision | Ada Lovelace | Can a reader write a correct test from the spec alone? |
| Findability | Karen Schriver | Can a reader find their answer within 30 seconds? |
| Agent-correctness | Anne Gentle | Would an AI agent consuming this doc behave correctly? |

The publication standard is **3 of 4 dimensions passing**. Different
document types naturally emphasize different dimensions. Passing only 1 is
poor quality and blocks publication. See Appendix A §A.5 for
the full rubric, scoring guidance, and strongest-fit mappings per document
type.

Planned MDS curation integration (**OUGHT — not yet implemented**):

> **Pragmatic-semantics note (2026-08-01 audit; re-verified 2026-12-26):** Both tools below are **planned (OUGHT)**, not implemented (`spec/curate/writing-excellence` and `spec/curate/evaluate` have zero hits in `kask/crates/` and `crates/`). Reviewers apply the 4-perspective rubric in Appendix A manually or via decoupled examiner review today.

1. **`spec/curate/writing-excellence` (planned)** — intended standalone assessment tool that would evaluate a specification document against the 4-perspective test and return `meets_publication_standard` and `blocks_publication` flags.
2. **`spec/curate/evaluate` (planned)** — intended curation gate that would consume `writing_excellence` scores and force a `Discard` decision when a document passes only 1 of 4 dimensions.

## 10. Verification checklist

This checklist is the publication quality gate per Hackos's Information Process Maturity Model[^hackos-ipmm] Level 3 (Organised/Repeatable).

Before a document is merged:

- [ ] Seven-field metadata header present and correct
- [ ] `MDS Categories` field present with ≥1 category
- [ ] Every `##` section has ≥ 1 footnoted citation with URL
- [ ] Every current-state Mermaid block has implementation `DIAGRAM_ALIGNMENT` metadata; a conceptual block is exempt only when its document satisfies all three `status: "Proposed"` conditions in §4.2
- [ ] All internal links resolve (broken-link sweep: every relative link in the document resolves to a file in the tree — links to deleted documents fail this gate)
- [ ] Document-count gate: the tree holds fewer than 80 files (`find kask/docs -type f | wc -l`); if this document is new, a fold-or-delete candidate is named to hold the count (working target: 70 files)
- [ ] No aspirational content is presented as current state; future-state material is confined to an operator-retained Proposed plan and explicitly marked under §4.2
- [ ] `Last-Updated` date reflects the date of the final edit
- [ ] Writing Excellence: document passes ≥ 3 of 4 perspective tests (see Appendix A §A.5)
    - [ ] Hopper (accessibility) — zero-context reader can accomplish the task
    - [ ] Lovelace (precision) — reader can write a test from spec alone
    - [ ] Schriver (findability) — answer found within 30 seconds
    - [ ] Gentle (agent-correctness) — AI agent consuming doc would behave correctly
- [ ] No stale workspace/project names remain (grep for "Slate", "Discourse", old counts)

---

## 11. MDS Alignment

All architecture documents MUST map to at least one of the 5 MDS categories defined in [`core/MDS.md`](core/MDS.md) §2:

1. **Domain** — Bounded context, ν-events, entities
2. **Composition** — Registry, cascade rules, template types, MCP/in-process surfaces, equivalence matrix
3. **Trust** — Threat model, capability separation boundaries, keystore
4. **Lifecycle** — Bootstrap, evolution, deprecation, Regulation spans, variety counters, storage schema, memory pipelines, encryption
5. **Curation** — Evaluation gradient, coherence metric, curator authority, writing quality

### 11.1 Metadata Extension

Documents spanning multiple categories list all applicable categories in the metadata header using the `mds_categories` field:

```yaml
---
title: "Documentation Standards"
audience: [all contributors authoring or editing documentation in `docs/`]
last_updated: 2026-12-09
version: "0.39.5"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---
```

### 11.2 Verification

The verification checklist (§10) is extended with MDS alignment checks:

- [ ] Document maps to ≥1 MDS category
- [ ] `mds_categories` field present in metadata
- [ ] Category-specific completeness criteria addressed (see [`MDS.md`](../architecture/core/MDS.md) §2)

### 11.3 Category-Specific Requirements

| Category | Required Content | Verification |
|----------|-----------------|--------------|
| **Domain** | Bounded context, ν-event types, entity definitions | Terms allocated |
| **Composition** | Registry schema, cascade rules, template types, surface definitions, equivalence matrix | Template types documented; MCP ≡ in-process surfaces verified for core operations |
| **Trust** | Threat model, mitigations, keystore config, capability separation boundaries | STRIDE-lite analysis complete; each mitigation names the line that enforces it (a mitigation with no enforcement point must say "not yet enforced") |
| **Lifecycle** | Bootstrap sequence, evolution rules, deprecation policy, Regulation span registry, storage schema, encryption config | All operations emit spans; bitemporal semantics documented |
| **Curation** | Decision gradient, coherence metric, writing quality assessment | Curator authority bounded; ≥3/4 writing dimensions passing |

### 11.4 Self-Application

This documentation standard itself maps to the 5 MDS categories:

- **Domain:** Documentation corpus, metadata schema, lifecycle states
- **Composition:** Cross-references, ADR template, diagram registry, markdown format, Mermaid diagrams, relative links
- **Trust:** Sourced-ideas mandate, citation density requirements, publication gates, verification commands
- **Lifecycle:** Git history, archive directory, lifecycle states (Draft → Active → Deprecated → Superseded → Removed), DIAGRAM_ALIGNMENT metadata, verification checklist
- **Curation:** Writing Excellence protocol (Hopper, Lovelace, Schriver, Gentle tests)

**Completeness:** 5/5 categories satisfied. This standard is MDS-complete.

---

## 12. Stewardship

> **Provenance:** This section incorporates content from `DOCUMENT_OWNERSHIP.md` (absorbed during 2026-06-24 consolidation).

### 12.1 Directory Ownership

| Directory | Owner | Review Cadence |
|-----------|-------|---------------|
| `kask/docs/architecture/` | Architecture steward | Per-release |
| `kask/docs/diataxis/` | Documentation steward | Per-release |
| `kask/docs/reference/` | Documentation steward | Per-release |
| `kask/docs/diagrams/` + `DIAGRAMS_INDEX.md` | Architecture steward | Per-release |
| `kask/docs/README.md` (portal) | Documentation steward | Per-release |

### 12.2 Responsibilities

- **Architecture steward:** Maintain `zed-host-architecture-plan.md`, review framework docs per release, approve ADRs.
- **Documentation steward:** Run corpus hygiene sweeps (document-count gate, broken-link sweep), maintain the portal README.
- **CI/CD steward:** Maintain verification scripts (`kask/scripts/check-*.sh`).
- **User advocate:** Maintain user guides, test against current in-process surfaces (agent panel).
- **Methodology steward:** Maintain research/practice guides.

### 12.3 Review Cadence

| Trigger | Action | Owner |
|---------|--------|-------|
| Pre-release | Full corpus hygiene sweep (count gate + link sweep) | Documentation steward |
| Post-merge (≥10 new docs) | Regenerate portal README tables | Documentation steward |
| Per-release | Review architecture docs for staleness against code | Architecture steward |
| Per-session | Fold or delete superseded handoffs | Agent / human user |

---

## References

[^mds]: hKask Project. (2026). *MDS — Minimal Domain Specification*. <../architecture/core/MDS.md>. The 5-category structural taxonomy that classifies every document by its MDS category.

[^semver]: Preston-Werner, T. (2013). *Semantic Versioning 2.0.0*. <https://semver.org/>. The MAJOR.MINOR.PATCH convention adapted here for documentation.

[^iso8601]: International Organization for Standardization. (2019). *ISO 8601-1:2019 — Date and time — Representations for information interchange*. <https://www.iso.org/standard/70907.html>.

[^archrepo]: The Open Group. (2022). *TOGAF Standard, 10th Edition — Architecture Repository*. <https://pubs.opengroup.org/togaf-standard/adm-techniques/chap33.html>. Defines the Architecture Repository concept that `docs/archive/` implements.

[^mermaid]: Mermaid Contributors. (2024). *Mermaid — JavaScript-based diagramming and charting tool*. <https://mermaid.js.org/>. The diagramming DSL used throughout this corpus.

[^peripheral-diagrams]: Peripheral Project. (2026). *Mermaid Code Alignment Process*. Documented at `docs/MERMAID_CODE_ALIGNMENT_PROCESS.md` in the Peripheral repository. The origin of the DIAGRAM_ALIGNMENT metadata block adopted here.

[^apa7]: American Psychological Association. (2020). *Publication Manual of the American Psychological Association, 7th Edition*. APA. <https://apastyle.apa.org/products/publication-manual-7th-edition>. The citation style enforced throughout the corpus.


[^posix-filename]: IEEE & The Open Group. (2018). *POSIX.1-2017 — Portable Filename Character Set*. <https://pubs.opengroup.org/onlinepubs/9699919799/basedefs/V1_chap03.html#tag_03_282>.

[^rust-api-guidelines-naming]: The Rust Project. (2024). *Rust API Guidelines — Naming*. <https://rust-lang.github.io/api-guidelines/naming.html>.

[^gentle-code]: Gentle, A. (2017). *Docs Like Code*. Just Write Click. <https://www.docslikecode.com/>.

[^hackos-ipmm]: Hackos, J. (2006). *Information Development: Managing Your Documentation Projects, Portfolio, and People*. Wiley. Introduces the Information Process Maturity Model (IPMM) used as the publication-gate reference.

---

## Appendix A: Writing Excellence Protocol

> **Provenance:** Content absorbed from `WRITING_EXCELLENCE.md` during 2026-06-24 consolidation.

This appendix is the canonical Writing Excellence Protocol. §9 above provides a summary reference; this appendix contains the complete specification.

### A.1 Voice and Style Standards

| Dimension | Standard |
|-----------|----------|
| **Register** | Formal-technical. No slang, no hedging, no filler. |
| **Person** | Third person for specifications; second person for operator guides. Never first person plural ("we"). |
| **Tense** | Present tense for current-state descriptions; past tense only for historical provenance. |
| **Confidence** | Make assertions definite: "must", "shall", "does" — never "should probably", "might". State uncertainty as an explicit open question. |

### A.2 Sentence Construction

- Maximum 35 words per sentence. Split if exceeded.
- One idea per sentence. One claim per paragraph.
- Active voice in all cases. Use passive voice only when describing what a source states.
- Define technical terms on first use unless in the project glossary or a preceding section.

### A.3 Structural Discipline

Every section follows: **1. Statement** (what is true, in one sentence); **2. Evidence** (code path, command, or external citation); **3. Diagram** (visual rendering, if applicable); **4. Implications** (what the reader should do with this knowledge). A section without evidence is a draft. A section without implications is reference material.

### A.4 Citation Density Requirements

| Document type | Minimum citations per `##` section |
|---------------|-----------------------------------|
| Architecture (A–D) | 1 external source |
| Specifications | 1 external source or 1 code-path verification |
| Standards | 1 external source |
| Operations | 0 (commands are self-verifying) |
| Plans | 0 (plans describe future work) |
| Status | 1 verification command per claim |

### A.5 Quality Enforcement — The Four Tests

Four independent dimensions of documentation quality, each grounded in the work of a woman who shaped technical communication:

| Score | Meaning | Publication Decision |
|-------|---------|---------------------|
| **1 of 4 passes** | Poor quality | Do not publish. Fundamental rework required. |
| **2 of 4 pass** | Below standard | Do not publish; remediate the two failing dimensions. |
| **3 of 4 pass** | Excellent | Publish confidently; remaining dimension is an improvement target. |
| **4 of 4 pass** | Exceptional | Rare. Use as a reference exemplar. |

**The goal is 3 of 4.**

**Hopper Test (Accessibility):** Rear Admiral Grace Hopper — author of the first computer manual (1946), inventor of FLOW-MATIC and the first compiler. Demands: *Can a reader with zero prior context accomplish the task by following only what is written?*

- Write for the reader's vocabulary.
- If the audience cannot understand it, the writer has failed.
- Build the bridge others called impossible.

**Lovelace Test (Precision):** Ada Lovelace — whose Notes on the Analytical Engine (1843) contained the first published algorithm. Demands: *Could a reader write a correct implementation or test from this specification alone?*

- Document with enough precision that the specification is independently verifiable.
- Articulate *why* a design exists, not merely *what* it does.
- Annotate with more depth than the original.

**Schriver Test (Findability):** Karen Schriver — whose *Dynamics in Document Design* (1997) proved quality is measurable by reader outcomes. Demands: *Can a reader find the answer to their specific question within 30 seconds of arriving at this document?*

- Every document must have scannable headings, a navigation table, and diagrams at the point of use.
- Integrate word and image as a single communication unit.
- Measure quality by reader outcomes.

**Gentle Test (Agent-Correctness):** Anne Gentle — whose *Docs Like Code* (2017) codified documentation sharing code's lifecycle. Demands: *If an AI agent consumed this document as its sole source of truth about the system, would it behave correctly?*

- Documentation lives in the same repo and shares the same review process as code.
- Automate quality gates — link checking, stale-name detection, diagram metadata.
- Use developer-native tooling (Markdown, git, standard CLI).
- Broken docs block the build.

### A.6 References

- Hopper, G. M. (1980), as quoted in Beyer, K. W. (2009). *Grace Hopper and the Invention of the Information Age*. MIT Press.
- Lovelace, A. A. (1843). Notes on Menabrea's "Sketch of the Analytical Engine." *Scientific Memoirs*, 3.
- Schriver, K. A. (1997). *Dynamics in Document Design: Creating Text for Readers*. Wiley.
- Gentle, A. (2017). *Docs Like Code: Collaborate and Automate to Improve Technical Documentation*. Just Write Click.
- Stevens, D. D., & Levi, A. J. (2013). *Introduction to Rubrics* (2nd ed.). Stylus Publishing.

---

## Appendix B: Handoff Lifecycle Policy

> **Provenance:** Content absorbed from `HANDOFF_LIFECYCLE.md` during 2026-06-24 consolidation.

This appendix is the canonical Handoff Lifecycle Policy, containing the complete specification including archive procedures, hygiene rules, relationships, and verification commands.

**Governing Principles:** P5 (Pared Surface), P6 (No Dead Docs)

### B.1 What Is a Handoff?

A handoff records implementation state at the end of an agent session. It enables continuation by another agent session (or the same agent after context reset). Handoffs are **descriptive, not prescriptive** — they record what was done, what remains, and key decisions. They are **supersession-oriented** — each handoff should reference its predecessor if it continues the same workstream. They are **temporary** — git tracks handoffs in history; the working tree removes them when superseded.

### B.2 Full Lifecycle States

```
Created → Active → Superseded → Archived (git history)
                    ↓
                  Stale (>30d no successor) → Archived
```

**Created:** An agent creates a handoff at session end. Includes: date (ISO 8601) in filename `{topic}-YYYY-MM-DD.md`, what was accomplished, what remains, key architectural decisions made, reference to predecessor handoff, recommended next steps.

**Active:** A handoff is **session-scoped state, not a tree document** — the capped tree holds no handoff class. A handoff lives only for the session (chat context or a working-tree scratch file outside `kask/docs/`), has a clear successor path, and contains state not yet encoded elsewhere. The `kask/docs/plans/` directory is separate: it may contain only operator-retained formal plans with `status: "Proposed"` under §3.

**Superseded:** A newer handoff in the same workstream explicitly carries forward essential state. The successor must reference the superseded handoff by filename, re-encode all essential architectural decisions, and state: "This session builds on {predecessor}, which carried state X, Y, Z". The successor removes the superseded handoff from the working tree with `git rm`.

**Stale:** No successor exists, handoff is >30 days old, OR workstream is demonstrably complete. Same procedure as superseded: `git rm`.

### B.3 Archive Procedure

1. Verify the handoff is superseded or stale.
2. Fold durable content into the successor document and delete the scratch file.
3. No on-disk archive copy is kept. Git history is the canonical archive for anything committed.

### B.4 Handoff Hygiene Rules

| Rule | Enforcement |
|------|-------------|
| No handoff scratch file survives its session without a successor | Manual review |
| Every handoff must reference its predecessor (if continuing workstream) | Manual review |
| Superseded handoffs are deleted, not parked in the docs tree | Policy; count gate catches strays |
| Handoffs never contain forward-looking plans — an operator-retained formal plan lives under `kask/docs/plans/` with `status: "Proposed"`; other durable decisions are folded into current-state architecture with deletion recorded in the README ledger | Manual review |
| No YAML frontmatter required (handoffs are transient, not formal docs) | Deliberate exclusion |

### B.5 Relationship to Other Lifecycle Policies

- **DOCUMENTATION_STANDARDS.md** governs formal documents with frontmatter. Handoffs skip frontmatter.
- **MDS.md §9** governs placement of formal documents. Handoffs are not formal documents and hold no reserved directory in the capped tree.
- **Forward-looking work** lives in the workstream's tooling by default. When the operator explicitly retains a formal review artifact, it lives under `kask/docs/plans/` with `status: "Proposed"` and the §4.2 conceptual-diagram rule.

### B.6 Verification

```bash
# The docs tree holds no handoff class — the count gate is advisory and
# unwired from CI by operator mandate (2026-10-31); manual form:
find kask/docs -type f | wc -l     # must stay < 80 (working target: 70)

# Anything durable from a handoff must be traceable to the docs tree:
grep -rn "<the durable topic>" kask/docs
```

---

## Appendix C: Dependency Policy

> **Provenance:** Content absorbed from `DEPENDENCY_POLICY.md` during 2026-06-24 consolidation.

**Purpose:** Ensure hKask runs on the most recent stable versions of Rust and dependencies while maintaining build stability.

### C.1 Rust Edition Policy

**Current:** Rust 2024 (toolchain 1.100.0 per `rust-toolchain.toml`; MSRV policy tracks stable minus two)

| Event | Action |
|-------|--------|
| New Rust edition released | Update within 3 months of stable release |
| New toolchain version | Update `rust-toolchain.toml` within 1 month |
| MSRV (Minimum Supported Rust Version) | Track latest stable minus 2 versions |

### C.2 Dependency Update Cadence

| Dependency Type | Update Frequency | Method |
|-----------------|------------------|--------|
| Patch versions (`1.0.x` → `1.0.y`) | Weekly | Automated (`cargo update`) |
| Minor versions (`1.x` → `1.y`) | Monthly | Manual review + test |
| Major versions (`1.x` → `2.x`) | Per-release | Breaking change audit |

Major version updates require: changelog review, migration guide, test suite pass, no new clippy warnings, no significant performance regressions.

### C.3 Dependency Selection Criteria

**Required:** Active maintenance (commits within 6 months), documentation (API docs + examples), test coverage (tests present + passing), security (no known unpatched advisories via `cargo deny`), license compatibility with `kask/registry/licenses/policy.toml` (MIT, Apache-2.0, BSD, and the explicitly allowed GPL-3.0-only/GPL-3.0-or-later first-party licenses).

**Preferred:** Pure Rust (over FFI), Tokio-native async, `no_std` capable (bonus), workspace member (monorepo preferred).

**Prohibited:** Abandoned (>12 months no commits), known CVEs (unpatched), AGPL/Affero licenses, excessive dependencies (>50 transitive). GPL-family licenses are not blanket-banned: the unified license policy explicitly admits GPL-3.0-only/GPL-3.0-or-later where the component's license and distribution boundary permit it, and denies AGPL/Affero.

### C.4 Version Pinning

| Specifier | Meaning | Use Case |
|-----------|---------|----------|
| `^1.2.3` | `>=1.2.3, <2.0.0` | Default for stable crates |
| `~1.2.3` | `>=1.2.3, <1.3.0` | Conservative updates |
| `=1.2.3` | Exactly this version | Critical dependencies |
| `>=1.2.3` | Any compatible version | Flexible crates |

`Cargo.lock` is committed to Git for reproducible builds. Pin with `=` for critical security crates, known-breaking patterns, and workspace-internal crates.

### C.5 Security Scanning

**Tool:** `cargo-deny` via `kask/deny.toml` | **Frequency:** Every CI run

| Severity | Response Time | Action |
|----------|---------------|--------|
| Critical | <24 hours | Immediate patch or workaround |
| High | <1 week | Schedule patch in next sprint |
| Medium | <1 month | Include in next release |
| Low | <3 months | Monitor, patch when convenient |

### C.6 Build Reproducibility

Toolchain pinned via `rust-toolchain.toml` (1.100.0). CI jobs must use that toolchain and a clean `Cargo.lock`. The former eval-harness Docker base disappeared with D147's `crates/eval_cli` deletion; no Docker image is a current build prerequisite. License and notice verification runs through `cargo run -p xtask -- licenses` (`.github/workflows/kask-invariants.yml:98-99`), with `cargo deny` and `script/generate-licenses` as configured backends rather than an unconditional command in every job (`kask/registry/licenses/policy.toml`).

### C.7 Dependency Audit Checklist

Before adding a new dependency:

- [ ] Active maintenance — commits within 6 months
- [ ] Documentation — API docs build successfully
- [ ] Tests — test suite present and passing
- [ ] Security — no unreviewed advisory affects the dependency; record the scanner, command, and observed result rather than assuming an unrun `cargo audit` gate
- [ ] License — MIT, Apache-2.0, or BSD
- [ ] Alternatives — evaluated 2+ alternatives
- [ ] Necessity — cannot be implemented with existing deps
- [ ] Size — transitive deps <50

**Review Cadence:** Quarterly (aligned with Rust release cycle)
