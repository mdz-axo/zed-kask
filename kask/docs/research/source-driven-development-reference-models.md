---
title: "Source-Driven Development — Reference Models and Published Lineages"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-29
version: "0.1.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, trust, curation]
---

# Source-Driven Development — Reference Models and Published Lineages

> **Provenance and licensing note (`zk-ref-open` commentary form).** This document
> is an own-words definitional commentary written to anchor zed-kask's pragmatic
> source-driven development contract
> ([`source-driven-practice.md`](../architecture/core/source-driven-practice.md)).
> It records verified bibliographic locators (research run `cda29d86a4e7d66a`,
> 2026-12-25) and separates practitioner coinage from established published
> software-engineering lineages.
>
> **Ontology and corpus status (checked 2026-12-29):** `source-driven
> development` still returns `resolution: null` from `onto_anchor`; ontology
> non-resolution is not a corpus-indexing claim. The accepted 2026-12-25
> revision is in sealed `zk-ref-open` run `c7372037…`, while this edited
> working-tree revision is a post-seal delta. Related anchors that do resolve:
> `reference model` (`derived:reference_model`), `provenance`
> (`omc:Provenance`, `SEPIO:0000058`, `dcterms:provenance`), and
> `specification` (`schema:specification`, `bibo:Specification`).

## 1. Epistemic Status of the Term

There is **no single canonical peer-reviewed paper** establishing "source-driven
development" as a formal software-engineering methodology. In current practice
the phrase appears in two distinct, non-equivalent senses that must be kept
separate:

1. **Documentation-grounded AI coding (practitioner coinage — relevant here).**
   - **Reference model origin:** Addy Osmani, *Source-Driven Development*
     (`skills/source-driven-development/SKILL.md`), `addyosmani/agent-skills`,
     `https://github.com/addyosmani/agent-skills/blob/main/skills/source-driven-development/SKILL.md`.
   - **Stands in for / core mechanics:** Defines a four-step loop
     (`DETECT → FETCH → IMPLEMENT → CITE`) that grounds framework- and
     library-specific code decisions in version-pinned official documentation
     rather than model training memory. Specifies a four-tier authority hierarchy
     (official docs > official blog/changelog > web standards > compatibility
     tables), bans Stack Overflow/tutorials/training memory as primary sources,
     requires surfacing doc-vs-codebase conflicts to the user, mandates explicit
     `UNVERIFIED` flags when no source exists, and includes LLM01 retrieval-safety
     hygiene treating fetched pages as untrusted data.

2. **Salesforce DX version-control workflow (homonym — out of scope).**
   - **Origin example:** Badmus, O., Jooda, D., Ozowara, D. E., & Anunagba, C. O.
     (2022). *A Framework for Git-Based Version Control and Code Review Governance
     in Salesforce Development Teams*. Zenodo.
     `https://doi.org/10.5281/zenodo.23872088`.
   - **Distinction:** In Salesforce DX, "source-driven development" means treating
     Git source files rather than a live cloud org as the deployment source of
     truth. zed-kask does not conflate this VCS workflow with external-authority
     grounding.

## 2. Four Published Lineages Underlying Pragmatic Source-Driven Development

Although the practitioner label is recent, its mechanisms synthesize four
established, verifiable software-engineering and AI-engineering traditions:

### 2.1 Retrieval-Grounded Code Generation (Stratum 2 Empirical Lineage)

- **Reference model origin:** Zhou, S., Alon, U., Xu, F. F., Wang, Z., Jiang, Z.,
  & Neubig, G. (2023). *DocPrompting: Generating Code by Retrieving the Docs*.
  ICLR 2023. `https://arxiv.org/abs/2207.05987`.
- **Stands in for / design relevance:** Provides the closest empirical ML backing
  for Osmani's `DETECT → FETCH → IMPLEMENT` loop. Demonstrates that retrieving
  relevant library documentation at generation time materially improves code
  generation accuracy on unseen, evolving, or version-specific APIs where
  parametric model weights are stale or incomplete.

### 2.2 Standards-Based Reference Models (Stratum 1 Design-Authority Lineage)

- **Reference model origins:**
  - ISO/IEC 7498-1:1994, *Information technology — Open Systems Interconnection —
    Basic Reference Model: The Basic Model*.
  - ISO/IEC 10746-2 / ITU-T X.902, *Open Distributed Processing — Reference model:
    Foundations* (RM-ODP).
  - Angelov, S., Grefen, P., & Greefhorst, D. (2012). *A framework for analysis
    and design of software reference architectures*. Information and Software
    Technology. `https://doi.org/10.1016/j.infsof.2011.11.009`.
- **Stands in for / design relevance:** Establishes the standards tradition
  already anchored in `onto_anchor` as `derived:reference_model`: a reference model
  is a named, published, implementation-independent structure that coordinates
  design and places local practice into perspective. zed-kask's `zk-ref-open`
  corpus operationalizes this stratum, with the explicit negative pole that citing
  a model without following it is **false provenance**.

### 2.3 Requirements Traceability and Artifact Provenance

- **Reference model origins:**
  - Gotel, O. C. Z., & Finkelstein, C. (1994). *An Analysis of the Requirements
    Traceability Problem*. Proceedings of IEEE International Conference on
    Requirements Engineering (ICRE). `https://doi.org/10.1109/icre.1994.292398`.
  - W3C *PROV-DM: The Provenance Data Model* (Working Draft 2012 / Recommendation
    2013), `https://dvcs.w3.org/hg/prov/raw-file/default/model/releases/WD-prov-dm-20120309/prov-dm.html`
    (aligned with `omc:Provenance`, `SEPIO:0000058`, and `dcterms:provenance`).
- **Stands in for / design relevance:** Gotel & Finkelstein identify why trace
  links between specifications and code decay when maintenance is purely manual—the
  exact failure mode that motivates zed-kask's preference for offline-checkable
  anchors (`check-code-docs-citations.sh`, pinned crate+item paths) over unverified
  external URLs in source comments. W3C PROV-DM grounds provenance as a structured
  record of entities, activities, and agents needed to judge trustworthiness.

### 2.4 Unified Source and Specification Traditions (Contrast Lineage)

- **Reference model origins:**
  - Knuth, D. E. (1984). *Literate Programming*. The Computer Journal, 27(2),
    97–111. `https://doi.org/10.1093/comjnl/27.2.97`.
  - Piskala, D. B. (2026). *Spec-Driven Development: From Code to Contract in the
    Age of AI Coding Assistants*. `https://arxiv.org/abs/2602.00180`.
- **Stands in for / design relevance:** Knuth's literate programming unifies human
  explanation and executable source in a single artifact. Piskala (2026) maps the
  *Spec-Driven Development* spectrum (*Spec-First* → *Spec-Anchored* →
  *Spec-as-Source*), which governs **internal behavioral contracts**. Pragmatic
  *Source-Driven Development* complements rather than replaces Spec-Driven
  Development: specs define *what our system ought to do*, while authoritative
  sources (Stratum 1 reference models + Stratum 2 pinned dependency docs) constrain
  *how we ground design concepts and external API usage*.

## 3. Mapping to zed-kask's Two-Stratum Practice

| Lineage | zed-kask Stratum | Live Mechanism (IS) | Planned Extension (OUGHT) |
| --- | --- | --- | --- |
| Standards Reference Models (ISO/IEC, Angelov 2012) | Stratum 1 (Design) | `zk-ref-open`, `zk-ref-open-sync`, `onto_anchor` (`derived:reference_model`) | False-provenance check in `code-review` |
| Retrieval-Grounded Code Gen (DocPrompting 2023; Osmani SDD) | Stratum 2 (API) | Local `Cargo.lock` / LSP / `web_extract` (ad hoc) | Pre-edit source pin in `program-manager` + `idiomatic-rust` |
| Traceability & Provenance (Gotel 1994; W3C PROV-DM) | Both | `check-code-docs-citations.sh`, `CR-1` provenance cap | Offline-first citation hygiene + `code-review-refute` probe |
| Spec-Driven / Literate Contrast (Knuth 1984; Piskala 2026) | Boundary | `product-manager` / `program-manager` spec recovery | Keep internal specs distinct from external authority |
