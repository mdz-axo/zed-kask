---
title: "Temporal, Bitemporal & TBox Consistency Reference Models"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-29
version: "1.0.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, trust, lifecycle]
---

# Temporal, Bitemporal & TBox Consistency Reference Models

> **Reference model origin:** Jensen & Snodgrass (1999) / Snodgrass (2000); Allen (1983); ISO/IEC 9075:2011 (SQL:2011) via Kulkarni & Michels (2012); Fowler (2000–2005); W3C OWL 2 Direct Semantics (2012); Tarjan (1972).
> **Stands in for:** Publisher-rights works (Snodgrass 2000, Allen 1983 ACM, Kulkarni & Michels 2012 ACM, Fowler Temporal Patterns, Tarjan 1972 SIAM) in `zk-ref-open` as operator-owned own-words definitional commentary (`operator_owned`), alongside the open W3C OWL 2 Direct Semantics Recommendation (`w3c_ietf_open`).

This document grounds two architectural capabilities in `zed-kask`:
1. **Static TBox self-consistency auditing** in `kask/crates/hkask-bridge-ontology/src/ontology_graph.rs` (`audit_graph_consistency`).
2. **Pure-Rust temporal interval overlap and sweep-line contradiction grouping** in `kask/crates/hkask-memory/src/temporal_conflicts.rs` and its write-path integration in `kask/mcp-servers/hkask-mcp-curator/`.

---

## 1. Temporal & Bitemporal Relational Data Management (Jensen & Snodgrass 1999; Snodgrass 2000)

- **Origin:** C. S. Jensen & R. T. Snodgrass, *"Temporal Data Management"*, IEEE Transactions on Knowledge and Data Engineering 11(1):36–44 (1999), doi:10.1109/69.755613; R. T. Snodgrass, *Developing Time-Oriented Database Applications in SQL*, Morgan Kaufmann (2000).
- **Core model:** A database fact can vary along two orthogonal temporal dimensions:
  1. **Valid time** (world time): the time period during which a fact is true in the modeled reality, represented as a half-open interval `[valid_from, valid_to)` where `None` denotes an unbounded endpoint.
  2. **Transaction time** (record/belief time): the time period during which a fact is current in the database, recorded append-only (`observed_at` / `recorded_at` through `invalidated_at`), enabling `AS OF` replay of past system beliefs.
- **Uni-temporal vs. bitemporal:** A uni-temporal store tracks only one clock (`hkask-storage::HMem` currently tracks `observed_at` and `recalled_at` as system/recall timestamps). Adding optional `[valid_from, valid_to)` validity bounds to mutable-state facts separates **temporal succession** (a fact changing over time in the world) from **epistemic contradiction** (two conflicting claims asserting different values over an overlapping valid-time interval).
- **Nameable violation:** Treating a successor state `[t1, ∞)` as a contradiction of a closed predecessor `[t0, t1)`, or overwriting an earlier valid-time row in place so historical queries lose what was previously true.

## 2. Interval Algebra (Allen 1983)

- **Origin:** J. F. Allen, *"Maintaining Knowledge about Temporal Intervals"*, Communications of the ACM 26(11):832–843 (1983), doi:10.1145/182.358434. (Already cited indirectly in `sumo-Merge.kif` for SUMO's temporal axioms.)
- **Core model:** Any two non-empty, convex temporal intervals stand in exactly one of 13 mutually exclusive qualitative relations: `before` (`<`), `meets` (`m`), `overlaps` (`o`), `finished-by` (`fi`), `contains` (`di`), `starts` (`s`), `equals` (`=`), and their six inverses (`>`, `mi`, `oi`, `f`, `d`, `si`).
- **Operationalization in half-open `[from, to)` coordinates:**
  - An interval `[a, b)` is empty (never holds) when `a >= b`; an empty interval never overlaps any other interval.
  - Two non-empty intervals `[a1, b1)` and `[a2, b2)` **overlap** if and only if `max(a1, a2) < min(b1, b2)` (with `None` treated as `-∞` on the lower bound and `+∞` on the upper bound).
  - Touching intervals `[a, b)` and `[b, c)` satisfy Allen's **`meets`** relation, not `overlaps`: their intersection is empty (`b >= b`), so they represent contiguous succession rather than simultaneous conflict.
- **Nameable violation:** Using closed-interval overlap (`<=`) on half-open `[from, to)` boundaries, which misclassifies contiguous handovers (`meets`) as contradictions.

## 3. SQL:2011 Temporal Features (ISO/IEC 9075:2011; Kulkarni & Michels 2012)

- **Origin:** K. Kulkarni & J.-E. Michels, *"Temporal Features in SQL:2011"*, ACM SIGMOD Record 41(3):34–43 (2012), doi:10.1145/2380776.2380786 (summarizing ISO/IEC 9075:2011).
- **Core model:** Standardizes `APPLICATION TIME` (valid-time periods, closed-open `[start, end)`) and `SYSTEM TIME` (transaction-time periods, immutable history). Introduces temporal uniqueness (`PRIMARY KEY / UNIQUE (key, period WITHOUT OVERLAPS)`), which enforces that at any instant `t`, at most one value may hold for a functional key—while permitting multiple non-overlapping rows for the same key across time.
- **Operationalization in `hkask-memory`:** `detect_temporal_clashes` implements the in-memory `WITHOUT OVERLAPS` check for `(entity, attribute)` keys: identical canonical values (`value_hash`) corroborate rather than clash; differing canonical values over overlapping `[valid_from, valid_to)` intervals form connected conflict components (`ConflictGroup`).

## 4. Temporal Domain Patterns (Fowler 2000–2005)

- **Origin:** M. Fowler, *Temporal Patterns* (`martinfowler.com/eaaDev/timeNarrative.html`: `Effectivity`, `Temporal Property`, `Temporal Object`, `Bitemporal History`, `Audit Log`).
- **Core model:**
  - **Effectivity:** Attach a validity range directly to a fact or association so readers know when it applies.
  - **Temporal Property:** Represent a property whose value changes over time as a collection of `(value, validity_span)` entries rather than a single mutable slot.
  - **Audit Log / Bitemporal History:** Record corrections as new entries with provenance rather than mutating historical assertions in place.
- **Operationalization in `zed-kask`:** `hkask-mcp-curator::memory_insert` preserves `evidence` citations and append-only `reg.curation` records (`memory_resolve_contradiction`); optional `valid_from` / `valid_to` payload fields add `Effectivity` without breaking existing uni-temporal `HMem` rows.

## 5. OWL 2 Direct Semantics & Static TBox Consistency (W3C 2012)

- **Origin:** W3C Recommendation, *OWL 2 Web Ontology Language Direct Semantics (Second Edition)* (2012-12-11, `https://www.w3.org/TR/owl2-direct-semantics/`, `w3c_ietf_open`), and *OWL 2 Profiles* (`OWL 2 RL`).
- **Core model:** Separates terminological axioms (**TBox**: class subsumption `SubClassOf`, class disjointness `DisjointClasses`, property hierarchy `SubObjectPropertyOf`, inverse properties `InverseObjectProperties`, property characteristics `Symmetric`, `Asymmetric`, `Irreflexive`, `Functional`, `InverseFunctional`, `Transitive`) from assertional facts (**ABox**).
- **Static TBox self-consistency invariants:**
  1. **Taxonomy acyclicity:** A cycle in `HasParent` (`A ⊑ B ⊑ … ⊑ A`) collapses distinct named concepts into equivalence; while syntactically legal in OWL, in a curated bridge ontology (`DERIVED_CONCEPTS` + pinned vocabularies) an unintended cycle indicates modeling drift or a broken parent reference.
  2. **Inverse mutuality & non-reflexivity:** `InverseObjectProperties(p, q)` is symmetric (`p⁻¹ = q ⇔ q⁻¹ = p`). A property declared inverse of itself (`p⁻¹ = p`) is a disguised symmetric property (`InverseOfSelf`), and an asymmetric pair (`p⁻¹ = q` while `q⁻¹ = r` or missing) is an `InverseNotMutual` defect.
  3. **Disjointness satisfiability & property-axiom coherence (when axioms are present):** A class disjoint with its own ancestor (`DisjointWithAncestor`) or inheriting from two disjoint ancestors (`InheritsDisjoint`) is unsatisfiable; a property declared both `Symmetric` and `Asymmetric`, or both `Transitive` and `Functional` (forbidden in OWL 2 DL), is incoherent.
- **Boundary in `zed-kask`:** `hkask-bridge-ontology::ontology_graph` explicitly remains a **read-only stated-relation graph** (no inferred transitive edges are ever materialized). `audit_graph_consistency` checks static TBox integrity at test/build time without introducing runtime inference.

## 6. Linear-Time Strongly Connected Components (Tarjan 1972)

- **Origin:** R. E. Tarjan, *"Depth-First Search and Linear Graph Algorithms"*, SIAM Journal on Computing 1(2):146–160 (1972), doi:10.1137/0201010.
- **Core model:** Partitions a directed graph `G = (V, E)` into strongly connected components (SCCs) in $O(|V| + |E|)$ time via a single DFS maintaining discovery `index` and `lowlink` values on an explicit stack. Every directed cycle lies strictly inside a single SCC of size $\ge 2$ (or a self-loop); DAG edges between SCCs can never participate in a cycle.
- **Operationalization in `zed-kask`:** `audit_graph_consistency` uses an **iterative** Tarjan SCC pass (avoiding call-stack overflow on deep taxonomies) to localize cycles deterministically across the compiled published vocabularies + `DERIVED_CONCEPTS` in linear time, canonicalizing each reported cycle to its lexicographically smallest concept ID so output is order-invariant.
