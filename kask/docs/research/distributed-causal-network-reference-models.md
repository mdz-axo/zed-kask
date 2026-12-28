---
title: "Replicated State, Causal Abstraction, and Network Economics — Reference Model Commentary"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-28
version: "0.1.0"
status: "Active"
domain: "Reference Models"
mds_categories: [domain, data_systems, verification, networks, trust]
---

# Replicated State, Causal Abstraction, and Network Economics — Reference Model Commentary

> **Provenance and licensing note (`zk-ref-open` commentary form, D10 `operator_owned`).**
> - **Reference model origins:**
>   1. **Local-first replicated state:** Leslie Lamport (1978), *"Time, Clocks, and the Ordering of Events in a Distributed System"*, CACM 21(7), pp. 558–565, doi:10.1145/359545.359563; Alan Demers et al. (1987), *"Epidemic Algorithms for Replicated Database Maintenance"*, PODC '87, pp. 1–12, doi:10.1145/41840.41841; Marc Shapiro, Nuno Preguiça, Carlos Baquero, & Marek Zawirski (2011), *"Conflict-Free Replicated Data Types"*, SSS 2011, LNCS 6976, pp. 386–400, doi:10.1007/978-3-642-24550-3_29.
>   2. **Causal abstraction & mechanistic interpretability:** Atticus Geiger, Hanson Lu, Thomas Icard, & Christopher Potts (2021), *"Causal Abstractions of Neural Networks"*, NeurIPS 2021, arXiv:2106.02997; Catherine Olsson et al. (2022), *"In-context Learning and Induction Heads"*, Transformer Circuits Thread, arXiv:2209.11895.
>   3. **Network economics, game theory & information cascades:** David Easley & Jon Kleinberg (2010), *Networks, Crowds, and Markets: Reasoning About a Highly Connected World*, Cambridge University Press, ISBN 978-0-521-19533-1.
> - **Stands in for:** Origin works under ACM, Springer, and Cambridge University Press copyright are not redistributed raw in `zk-ref-open`. This operator-authorized, own-words definitional commentary stands in for all three non-overlapping reference-model clusters as applied to zed-kask.
> - **Ontology anchors (`onto_anchor`, checked 2026-12-28):** `cso:distributed_computing`, `cso:neural_network`, `cso:game_theory`, `cso:social_network`, `cso:mechanism_design`, `derived:reference_model`. Unmatched/wrong-sense terms (`causal model` → `null`, `causality` → `null`, `replication` → biological `sumo:Replication`) carry no invented URI and are anchored by the cited reference models.

---

## 1. Local-First Replicated State (Lamport 1978; Demers et al. 1987; Shapiro et al. 2011)

These three models govern **coordination-free convergence** across autonomous replicas — the complement to single-cluster transactional isolation (`data-systems-correctness-reference-models.md`).

- **Logical clocks and happens-before (Lamport, 1978):** Wall-clock timestamps across independent peers suffer from skew and untrusted clocks. Lamport defines the strict partial order **happens-before** ($a \to b$) from local program order, send-before-receive, and transitivity; unrelated events are **concurrent** ($a \parallel b$). A scalar Lamport clock preserves causality ($a \to b \implies C(a) < C(b)$), while detecting concurrency requires vector clocks or explicit causal parent links.
- **Epidemic / gossip anti-entropy (Demers et al., 1987):** Decentralized updates spread via **rumor mongering** (fast push with non-zero residue of missed peers) paired with **anti-entropy** (periodic pull/push-pull comparison of state digests to guarantee eventual completeness across connected components). Deletions require bounded tombstones so stale replicas do not resurrect deleted records.
- **Conflict-Free Replicated Data Types (Shapiro et al., 2011):** **Strong Eventual Consistency (SEC)** guarantees that any two replicas receiving the same updates in any order converge without synchronous coordination. State-based CRDTs (CvRDTs) form a bounded join-semilattice $(S, \sqcup)$ whose merge $\sqcup$ is **commutative**, **associative**, and **idempotent** (e.g., G/PN-Counters, LWW-Register with causal tie-break, Observed-Remove Set).

### Mapping onto zed-kask (`IS` vs. `OUGHT`)
- **`IS`:** Local SQLCipher stores are single-node; imported NIP-100 Nostr boards are strictly `BoardMode::ReadOnlyMirror` (`kask/crates/hkask-kata-kanban/src/kanban/types/board.rs:11-19`, enforced at `kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:695-703`). NIP-100 cards (`kind: 30302`) are replaceable by `(author_pubkey, d-tag)`, so multi-author concurrent edits to one card cannot be solved by a local CRDT merge alone without an overlay or event-log protocol.
- **`OUGHT`:** Do not add a Rust CRDT crate before a multi-peer writable consumer exists (`deep-module` deletion test `DM-1` → `DELETE`). When multi-device/multi-peer writable sync is approved, anchor ordering in causal metadata `(author_pubkey, logical_clock)` or parent event IDs, prove commutativity/associativity/idempotency via property tests or Lean (`kask/lean/`), and surface incomplete sync windows explicitly.

---

## 2. Causal Abstraction and Mechanistic Interpretability (Geiger et al. 2021; Olsson et al. 2022)

Bridges `pearl-causality-2009`, `weight-space-programming-commentary.md`, and `neurosymbolic-master-loop-reference-model.md`.

- **Causal Abstractions of Neural Networks (Geiger et al., 2021):** Linear probes and activation contrasts are correlational and can decode features the network does not causally use. Under **Interchange Intervention**, an activation vector captured from a source input $s$ at neural site $N$ is patched into the forward pass on a base input $b$. Site $N$ implements a high-level symbolic causal variable $V$ if neural interchange interventions agree with setting $V$ in the symbolic causal model across counterfactual pairs $(b, s)$; the agreement rate is **Interchange Intervention Accuracy (IIA)**. Input–output behavioral minimal pairs test *invariance* (necessary), **not** internal causal abstraction (sufficient).
- **In-Context Learning and Induction Heads (Olsson et al., 2022):** A two-layer attention circuit (previous-token head + matching/copying head) implements $[A][B] \dots [A] \to [B]$ pattern continuation. Induction/copying circuits are a distinct mechanistic rival when diagnosing repetition loops or large zero-shot vs. few-shot conformance gaps.

### Mapping onto zed-kask (`IS` vs. `OUGHT`)
- **`IS`:** `.agents/skills/direct-model-edit/SKILL.md` (`dme-harness`, `DME-0..DME-4`, `kask/lean/dme_gates.lean`) explicitly marks Step 3 (`Localize`, `SKILL.md:146`) as correlational and tests whole-weight GGUF edits with norm-matched random-direction control (`DME-2c`) and strength series (`DME-2d`). Standard GGUF/`llama.cpp` serving does not expose arbitrary mid-pass activation patching.
- **`OUGHT`:** Never claim IIA without activation-level interchange intervention. Label behavioral minimal-pair checks honestly as **counterfactual invariance controls**, declare the putative symbolic variable before editing, and treat induction-head copying circuits as an explicit rival during Step 1/2 (`DME-1` / `DME-1S`) triage.

---

## 3. Network Economics, Strategic Interaction, and Information Cascades (Easley & Kleinberg 2010)

Complements `zk-ref-open`'s institutional/trust economics (`coase-1937`, `williamson-1985`, `akerlof-1970`, `fukuyama-1995`, `putnam-1993`, `hayek-1945`) with the **graph-theoretic and strategic-interaction layer** (`cso:social_network`, `cso:game_theory`, `cso:mechanism_design`).

- **Triadic closure, local bridges, and structural balance:** Strong ties form dense triangles; local bridges carry non-redundant information between communities. Signed trust graphs are **perspective-relative** — trust depends on the chosen observer node, not a global scalar.
- **Link analysis (HITS & Personalized PageRank):** Separates pointers (hubs) from primary sources (authorities), and measures observer-anchored proximity — but only meaningfully when the underlying graph sample's completeness is known.
- **Information cascades and herding:** When actors observe public endorsements/reposts rather than private signals, rational imitation causes cascades. $N$ agreeing posts sharing one upstream root are **one correlated signal**, not $N$ independent confirmations.
- **Matching markets and mechanism design:** Participants optimize against the actual payoff and rubric rules, not stated intent; poorly specified rubrics invite gaming or adverse selection.

### Mapping onto zed-kask (`IS` vs. `OUGHT`)
- **`IS`:** `.agents/skills/listening/profiles/nostr-follow-set.md` already treats `kind: 6/16` reposts as pointers, caps per-author quota, boosts quiet voices inversely to `kind: 1` volume, and bans social-proof ranking. An empirical H0 check across six `nostr-listening/` archives on 2026-12-28 found 0% shared-URL/repost cascades in the four curated archives and 1.6% shared-URL pairs (4 pairs / 503 items) in the largest raw dump — confirming that no Rust cascade-clustering crate is warranted today. `.agents/skills/listening/profiles/nostr-wot.md` (`t14`) unblocks 2-hop Web-of-Trust listening over local `kind: 3` follow graphs.
- **`OUGHT`:** Keep every WoT query anchored to an explicit operator-selected `observer` with raw bridge paths and `coverage.json` graph completeness; separate raw mention counts from **effective independent sources** when shared URL / `e`-tag / `q`-tag roots appear; keep Work on Nostr (`nostr_publish_won`, `wallet_won_settle`) pricing and rubric incentive judgment human-approved.
