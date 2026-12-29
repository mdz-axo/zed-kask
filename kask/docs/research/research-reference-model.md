---
title: "Research Reference Model — a quilted evidence-retrieval, SSRF-extraction, and citation graph"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-29
version: "1.0.0"
status: "Active"
domain: "Inference / Web & Scholarly Research"
mds_categories: [domain, composition, trust, lifecycle]
---

# Research reference model (quilted retrieval & provenance graph)

This document synthesizes the external retrieval, scholarly-identity, citation, and evidence-ledger authorities that `hkask-mcp-research` (11 pinned tools) stitches together into one auditable research instrument.

**Provenance.** Authored 2026-12-27 under operator ruling R2 (Code Simplification Ratchet Cycle 8, Open Questions card `49a8f661-9a7e-4a68-8e55-69aee726bbc1`). Every tool, provider, and policy below is verified against `hkask-mcp-research` and `kask/docs/reference/mcp-servers/research.md`; no citation is fabricated. The accepted 2026-12-27 revision is indexed in sealed `zk-ref-open` run `c7372037…`; this edited working-tree revision is a post-seal delta and must be re-synced before release.

---

## 1. The Quilted Research Graph

```mermaid
flowchart TD
    subgraph SegA [Segment A — Multi-Provider Search & RRF Fusion: Cormack et al. 2009]
        A1[web_search & web_find_similar\nIntent-routed scoring or RRF fusion across\nExa/Tavily/Brave/SerpAPI + OpenAlex/arXiv/Semantic Scholar]
        A2[Response Cache blake3 + Provider Pacer\nBypassed on run_id searches so ledger records live responses]
    end

    subgraph SegB [Segment B — Three-Layer SSRF Extraction & PDF Gate]
        B1[web_extract\nLayer 1: validate_tool_url_with_dns\nLayer 2: extract_with_fallback re-validation\nLayer 3: transport-level guard]
        B2[Local pdftotext text-layer extraction\nScanned PDFs refused -> corpus OCR route]
    end

    subgraph SegC [Segment C — Scholarly Resolution & APA 7 Bibliography]
        C1[resolve_paper\nDOI / arXiv / PMID / PMCID / OpenAlex ID\nor Crossref title lookup + OpenAlex enrichment]
        C2[cite_sources\nDeterministic APA 7 reference list]
    end

    subgraph SegD [Segment D — Server-Recorded Research-Run Evidence Ledger]
        D1[begin_research_run → server-recorded sources\nannotate_research_run → finish_research_run]
        D2[get_research_run & evaluate_evidence\nServer-recomputed confidence from own excerpt copies\nShingle floor or optional semantic cosine >= 0.85 dedup]
    end

    A1 --> A2
    A1 -->|run_id| D1
    A1 --> B1
    B1 --> B2
    B1 -->|run_id| D1
    C1 -->|run_id| D1
    D1 --> D2
    D2 --> C2
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REF-RESEARCH-001
verified_date: 2026-12-28
verified_against: kask/mcp-servers/hkask-mcp-research/src/hkask_mcp_research.rs
status: VERIFIED
-->

---

## 2. Segment Authority Table

| Segment | Published Authorities / Standards | Server Tools (`hkask-mcp-research`) | Key Contract |
|---|---|---|---|
| **A. Search & Rank Fusion** | Cormack, Clarke & Buettcher (2009), Reciprocal Rank Fusion (RRF); live-merged provider scoring (static profile + live success/p50 penalties) | `web_ping`, `web_search`, `web_find_similar` | Explicit `provider` disables fusion/fallback; `intent` selects top-scored provider and surfaces `provider_recommendations`; `google_scholar`/`google_books` are explicit-only; domain allow/denylists re-enforced at server boundary. |
| **B. Safe Extraction** | OWASP SSRF defense-in-depth (3-layer URL + DNS + redirect validation); local `pdftotext` text-layer extraction | `web_extract` | Refuses private/loopback IPs and embedded credentials; raw PDF bytes never returned as Markdown; scanned PDFs surface an error naming the corpus OCR route. |
| **C. Scholarly Identity & Citation** | Crossref REST API & OpenAlex Works API (typed DOI/arXiv/PMID/PMCID/OpenAlex identities); APA 7th ed. reference format | `resolve_paper`, `cite_sources` | Title search returns up to 3 Crossref candidates so the caller verifies the match; APA 7 preserves sentence-case titles and emits `https://doi.org/...` when DOI is present. |
| **D. Evidence Ledger & Audit** | Server-side ledger provenance (`recorded_by='server'` vs. agent-declared verification states); ISA 500 evidence reliability via `grounding-verify` | `begin_research_run`, `annotate_research_run`, `get_research_run`, `finish_research_run`, `evaluate_evidence` | `verified` annotation accepted **only** for URLs the server itself recorded under that run; `completed`/`partial` finish requires ≥1 server-recorded source; duplication defaults to deterministic shingle floor with optional semantic tier (`cosine >= 0.85`, explicit degradation on failure). |

---

## 3. Security & Epistemic Invariants

1. **No Unrecorded `verified` Claims:** Agent-declared `verified` state is rejected for any URL not present in the run's server-recorded ledger.
2. **Visible Credential & Provider Degradation:** Missing API keys for recognized providers return `permission_denied` naming the env var; unknown provider names return `invalid_argument` naming the registered set—never a silent empty result.
3. **Cache Bypass Under Active Runs:** Run-scoped `web_search(run_id=...)` bypasses cache reads so the ledger records what *this* request returned.
4. **Bounded Reads & Pacing:** Provider response bodies are bounded before parsing, and concurrent bursts are paced against cumulative budgets.

---

## 4. Verification Oracles

| Layer | Oracle / Artifact | What It Pins |
|---|---|---|
| **Rust Unit & Integration Suite** | `cargo test -p hkask-mcp-research --lib` (205 unit tests) + integration tests | SSRF DNS/redirect gates, `pdftotext` timeout/cap handling, Crossref 429 retry/rate-limit surfacing, response-body bounds, blake3 `cache_key` determinism, and APA 7 formatting. |
| **Surface & Ontology Pins** | `tool_surface_pin!` (11 tools) & `src/ontology.rs` (`dual_axis_annotate!`) | Exact 11-tool surface and P5.4 dual-axis ontology coverage. |

---

## 5. Open Gaps & Maintenance Rules

- **`zk-ref-open` Sync:** The accepted revision is in sealed run `c7372037…`. Re-run `zk-ref-open-sync` after this edit, verify the new seal, and keep the post-seal delta visible until the release is re-bound.
- **Surface Alignment:** The built server surface is documented in [`reference/mcp-servers/research.md`](../reference/mcp-servers/research.md).
