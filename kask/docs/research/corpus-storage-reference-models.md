---
title: "Corpus Storage — Reference Models from Vector Search, Embedding, and Database Literature"
audience: [architects, developers, agents]
last_updated: 2026-12-29
version: "1.0.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, trust, lifecycle]
---

# Corpus Storage — Reference Models from Vector Search, Embedding, and Database Literature

This document records the reference models for **corpus database construction
and storage** — how passage embeddings are chunked, quantized, stored, sealed,
and consumed across the three storage classes (curator memory, corpus memory,
shipped bundle) — drawn from published vector-search, embedding, and embedded
database literature, following the kanban-board and goal-system precedents. It
exists because the storage design took two major optimization waves (wave-5+6,
2026-10-31) and the rationale lived only as commit-history annotations inside
`kask/docs/reference/mcp-servers/corpus.md` and
`kask/docs/architecture/memory-system-specification.md`. Future optimization
decisions (MRL dimension reduction, binary quantization, passage-text
compression) must anchor on published models rather than re-derive from commit
archaeology.

> **Reference model origin:** Su et al. (2023, INSTRUCTOR, *Findings of ACL*);
> Karpukhin et al. (2020, DPR, *EMNLP*); Asghar (sqlite-vec); Kuznetsov et al.
> (2024, Matryoshka Representation Learning, *ICML*); SQLCipher (Zetetic LLC);
> W3C PROV-O (2013); Dublin Core Metadata Initiative.
> **Stands in for:** Publisher-rights works enter `zk-ref-open` only as
> operator-authorized own-words definitional commentary (`operator_owned`).

## 1. Purpose and scope

This document anchors:

- **What** a corpus database is (three storage classes with different table
  requirements — §3).
- **How** embeddings are stored (int8-quantized vec0 virtual tables — §4).
- **Why** the seal invariant exists (read-write open invalidates byte digests — §5).
- **What** the multi-tier representation model is (reference / current / fine /
  parents — §6).
- **The invariants** (R1–R8, §7) that any storage-format change must satisfy.

It does **not** cover chunk-policy calibration (that is `build-corpus-pipeline`
Stage 2 and `calibrate-chunk-retrieval.sh`), QA generation/ingestion (Stages
6–9), or the sync procedure (`zk-ref-open-sync` skill).

## 2. The anchor models

1. **INSTRUCTOR** — Su et al. (2023), "One Embedder, Any Task:
   Instruction-Finetuned Text Embeddings", *Findings of ACL*,
   doi:10.18653/v1/2023.findings-acl.71. A single embedder fine-tuned with
   task instructions produces task-aware embeddings without per-task models.
   → the `[Source: <stem>]` contextual prefix prepended to embedding input
   (`corpus_embed`), and the asymmetric `Instruct: <task>\nQuery: <query>`
   formatting for Qwen3 retrieval queries (arXiv:2506.05176).

2. **Dense Passage Retrieval (DPR)** — Karpukhin et al. (2020), *EMNLP*,
   arXiv:2004.04906. Dense vector representations of passages enable efficient
   open-domain QA retrieval via maximum inner product search. → the
   `embeddings` + `vec_embeddings` dual-table design: metadata and passage
   text in a relational table, vectors in a dedicated virtual table optimized
   for KNN.

3. **sqlite-vec** — Asghar (alexgc), "An extremely small, 'fast enough' vector
   search SQLite extension." vec0 virtual tables provide KNN search via the
   `MATCH` operator with cosine distance, stored as quantized blobs. →
   `CREATE VIRTUAL TABLE vec_embeddings USING vec0(embedding int8[$DIM]
   distance_metric=cosine)`
   (`kask/crates/hkask-storage/src/core/sql/schema.sql:8`).

4. **Matryoshka Representation Learning (MRL)** — Kuznetsov et al. (2024),
   *ICML*. Embedding models trained with MRL produce vectors whose first *k*
   dimensions are independently useful, enabling dimension truncation without
   re-training. → `HKASK_EMBEDDING_DIM` (default 1024) is the width embed
   requests ask MRL-capable models for; Qwen3-Embedding-8B supports MRL
   natively, making dimension reduction (1024→512→256) a viable future
   optimization lever without re-embedding from scratch.

5. **SQLCipher** — Zetetic LLC. Transparent 256-bit AES encryption of SQLite
   database files. A read-write open rewrites the header page (page 1),
   changing the file's byte digest. → the **seal invariant** (§5): sealed
   databases are never opened read-write; the seal binds after the last
   read-write open (the export itself).

6. **W3C PROV-O** (2013) and **Dublin Core** — provenance and metadata
   vocabularies for digital objects. → `hmems` rows carry
   `ontology.dc_source`, `ontology.dc_type`, and PROV-derived provenance
   lanes (`tool_verified`, `platform_derived`, `model_inference`, etc.);
   `entity_ref` encodes source identity as reversible `utf8-` + hex of the
   UTF-8 filename bytes.

## 3. The three storage classes

The `hmems`/`embeddings`/`vec0` storage schema in `hkask-storage` has three
live consumers with different table requirements. **No schema change can be
made "for one of them" without naming the others.**

| Consumer | File | Requires `hmems` | Access | Why |
|---|---|---|---|---|
| Curator memory | `~/.local/share/zed-kask/agents/curator/curator.db` | yes | read-write | `MemoryStore` deletion paths depend on it; ingestion writes it |
| Corpus memory | `~/.local/share/zed-kask/mcp/corpus/corpus-memory.db` | yes | read-write | QA/passage storage writes it (`corpus_ingest_qa`); style-centroid path reads salience/method-signal rows |
| Shipped bundle | `zk-ref-open.db` parts named by `kask/registry/zk-ref-open/bundle.json` | **no** | **read-only** | federated read path reads exactly `embeddings` + `vec_embeddings` (`federated_recall.rs`); `hmems` is producer-owned and never read there |

The shipped bundle is a **deliberate consumer-scoped divergence**, not a schema
change: `corpus_export_bundle` strips producer-owned tables
(`DISTRIBUTION_EXCLUDED_TABLES`, `hkask-mcp-corpus/src/tools/calibration.rs`)
that the read-only distribution path never reads, then reclaims their pages.
The authoring sealed run keeps every row — a stripped copy is read-only by
construction, and opening one read-write would read every embedding as an
orphan (`MemoryStore::delete_orphaned_embeddings` joins on `hmems`).

## 4. Embedding storage format

### 4.1 Dual-table design

```
embeddings (relational)          vec_embeddings (vec0 virtual)
├── rowid (PK)                   ├── rowid (PK, mirrors embeddings.rowid)
├── entity_ref (TEXT)            └── embedding (int8[$DIM])
├── model (TEXT)
├── passage_text (TEXT)
└── created_at (TEXT)
```

The `entity_ref` invariant (`entity_ref == entity` for h_mems) is enforced by
application code, not a foreign key — the columns are plain `TEXT` with no FK
constraint (`kask/crates/hkask-storage/src/core/sql/schema.sql`).

### 4.2 Quantization: int8 exclusively

`vec_embeddings` stores `int8[$DIM]` — one byte per dimension — quantized via
`vec_quantize_int8(v, 'unit')` and decoded via
`hkask-storage/src/vec0.rs:264-274@decode_int8_blob`. Commit `c913fce3d4`
(2026-11-19) removed the legacy `float[$DIM]` query compatibility fallback and
the `convert-vec0-int8` binary; all live stores now run int8 exclusively.

**Measured impact** (wave-6, 2026-10-31, run `d6aa019e…`):

| Step | Shipped bundle size | Cut |
|---|---|---|
| Baseline (float32, with duplicate `embeddings.vector`) | 2.30 GiB | — |
| Wave-6 dedupe (drop byte-identical `embeddings.vector`) | 1.29 GiB | 47% |
| Wave-6 int8 quantization | 0.43 GiB | 66% (on top of dedupe) |

Recall cost was gated on the calibration harness's own replicate spread
(`run-retrieval-replicates.sh`): both recall@5 deltas equal their noise floors,
both int8 medians inside the float32 arms' observed ranges. One secondary
metric (`correct_source_mrr`) shifted 0.004 beyond its spread — disclosed.

### 4.3 vec0 shadow tables are canonical

Since the wave-6 storage dedupe, the vec0 shadow tables are the canonical
vector store. The pre-dedupe `embeddings.vector` column was byte-identical and
has been dropped (pinned by `tests/vector_dedupe_probe.rs`). The export path
copies vec0 verbatim; export+strip preserve every shadow row.

### 4.4 Interior orphan vec0 rows

An interior orphan is a vector whose metadata row was deleted through a path
that did not also delete the vector (therapy SQL passes, interrupted
re-embeds). Orphans are invisible to retrieval (KNN inner-joins them out) and
cost space only. The only orphan removal is:

```bash
HKASK_DB_PASSPHRASE=… cargo run -p hkask-storage --bin purge-orphaned-vectors -- <db> [<db> …]
```

This binary opens each database through the production pool so vec0 shadow
tables stay consistent (a raw `DELETE FROM vec_embeddings` from the `sqlcipher`
CLI would corrupt the index), checkpoints, sweeps, and full-vacuums. It runs on
source databases **before** export — a shipped bundle carries the sealed run's
interior orphans.

## 5. The seal invariant

**A sealed database is never opened read-write.** A read-write open of a
sealed SQLCipher database rewrites its header page (measured: 4,064 bytes =
one page) and invalidates the seal's byte digest. Therefore:

- The seal binds **after** the last read-write open — which is the export
  itself (`corpus_export_bundle` opens the DB read-write to rekey and strip).
- Federated consumers **always open read-only**.
- The two-phase seal chain (`seal-single-index-run.sh`) runs `interim` before
  export and `final` after export's read-write open.
- Any storage-format change requires a full re-embed → re-seal → re-export →
  re-materialize cycle. There is **no in-place migration path** for sealed DBs.

## 6. Multi-tier representation model

`corpus_build_chunk_representations` produces five JSONL tiers from the same
canonical boilerplate-filtered source view:

| Tier | File | Purpose |
|---|---|---|
| `reference` | `reference.jsonl` | Greedy sentence-bounded 100-word passages, no overlap (Lewis et al. 2020 baseline) |
| `current` | `current.jsonl` | The caller's proposed structure/sentence-aware policy |
| `fine` | `fine-children.jsonl` | Fine deterministic child units — the shipped retrieval index |
| `parents` | `parents.jsonl` | Source-faithful parent passages linked to fine children |
| `child-parent-map` | `child-parent-map.jsonl` | Maps each fine child to its parent |

Only `fine.db` (built from `fine-children.jsonl`) is shipped for federated
recall (`bundle.json` pins `index_name: "fine"`). Routine refreshes do NOT
maintain legacy `reference.db` or `current.db` tiers. The small-to-big
challenger pattern (retrieve children, expand parents) is a calibration
candidate, not the production default.

## 7. The converged reference model — invariants R1–R8

Every corpus storage design in this system must satisfy all of the following.
These are the invariants to anchor and test against:

| # | Invariant | Evidence / enforcement |
|---|---|---|
| **R1** | **Three storage classes exist and are named.** Curator memory (RW, needs `hmems`), corpus memory (RW, needs `hmems`), shipped bundle (RO, needs only `embeddings`+`vec_embeddings`). No schema change is made "for one consumer" without naming the other two. | `corpus.md` §"Shared h_mems storage contract" (L278–347); `DISTRIBUTION_EXCLUDED_TABLES` in `calibration.rs` |
| **R2** | **Vectors are stored in a dedicated vec0 virtual table**, keyed on `rowid` mirroring `embeddings.rowid`, using cosine distance. Metadata and passage text live in the relational `embeddings` table. | `schema.sql:8`; DPR (Karpukhin et al. 2020) |
| **R3** | **Vectors are int8-quantized** (one byte per dimension), never float32. Quantization recall cost is gated on the calibration harness's replicate spread before landing. | `vec0.rs:264-274@decode_int8_blob`; commit `c913fce3d4`; wave-6 measured cuts |
| **R4** | **vec0 shadow tables are canonical.** No duplicate vector column exists in `embeddings`. Export copies vec0 verbatim. | `tests/vector_dedupe_probe.rs`; wave-6 dedupe (commit `08dc8faf4b`) |
| **R5** | **Sealed databases are never opened read-write.** The seal binds after the last read-write open (the export). Federated consumers open read-only. Format changes require full re-embed + re-seal + re-export. | SQLCipher header-page rewrite (measured: 4,064 bytes); `seal-single-index-run.sh` two-phase chain |
| **R6** | **The shipped bundle strips producer-owned tables** the read-only path never reads (`hmems` et al.), then reclaims pages. The authoring sealed run retains every row. | `DISTRIBUTION_EXCLUDED_TABLES`; `corpus_export_bundle` |
| **R7** | **Embedding input carries a contextual prefix** (`[Source: <stem>]`) while the stored `passage_text` remains raw. Retrieval queries use asymmetric `Instruct:`/`Query:` formatting for instruction-tuned models. | INSTRUCTOR (Su et al. 2023); `corpus_embed` tool reference; arXiv:2506.05176 |
| **R8** | **Orphan vec0 rows are removed only via `purge-orphaned-vectors`** (production pool, checkpoint, sweep, full-vacuum), never via raw SQL `DELETE`. The sweep runs on source DBs before export. | `hkask-storage --bin purge-orphaned-vectors`; `corpus.md` L324–345 |

## 8. Known divergences and labeled decisions

- **Dimension width (1024)**: `HKASK_EMBEDDING_DIM` defaults to 1024. MRL
  (Kuznetsov et al. 2024) makes dimension reduction (→512 or →256) a viable
  future optimization — Qwen3-Embedding-8B supports MRL natively — but no
  reduction has been applied or calibrated as of this version. Any reduction
  requires a full re-embed + retrieval recalibration + re-seal cycle.
- **Binary quantization**: Not adopted. int8 was chosen after measured
  calibration; binary (1-bit) would be 8× smaller than int8 but the recall
  cost has not been measured. Labeled as a future experiment, not a current
  gap.
- **Passage-text in shipped bundle**: The shipped bundle retains full
  `passage_text` for every row. Compression or truncation for read-only
  consumers is a labeled future optimization, not yet evaluated.
- **Warm index**: The process-local warm index (`HKASK_CORPUS_WARM_INDEX_BYTES`,
  default 1/8 host RAM) is a convenience cache, not a storage class. It is
  explicitly out of scope for this reference model.

## 9. Implementation state (verified 2026-12-18)

| Invariant | Status | Evidence |
|---|---|---|
| R1 | ✅ Active | Three consumers documented and enforced; `DISTRIBUTION_EXCLUDED_TABLES` in use |
| R2 | ✅ Active | `schema.sql:8` — vec0 virtual table with cosine distance |
| R3 | ✅ Active | int8 exclusive since commit `c913fce3d4` (2026-11-19) |
| R4 | ✅ Active | `tests/vector_dedupe_probe.rs` pins vec0-canonical |
| R5 | ✅ Active | Two-phase seal chain in `seal-single-index-run.sh`; federated consumers read-only |
| R6 | ✅ Active | `corpus_export_bundle` strips + reclaims; shipped 563 MB vs authoring 1.5 GB |
| R7 | ✅ Active | `[Source: …]` prefix in `corpus_embed`; asymmetric query formatting in `openai_compat.rs:594-600` |
| R8 | ✅ Active | `purge-orphaned-vectors` binary; executed live 2026-10-19 on zk-ref-open authoring DB |

**Current zk-ref-open state** (run `c7372037…`, 2026-12-29):
- 311,865 passages · 1024 dimensions · int8 · Qwen3-Embedding-8B
- The 2026-12-17 size measurements — authoring `fine.db` 1.5 GB, shipped
  `zk-ref-open.db` 563 MB, representations JSONL 974 MB — are historical and
  were not re-measured for this run.

## 10. Future optimization levers (labeled, not yet evaluated)

These are recorded as candidate experiments, each requiring the full
re-embed → calibrate → re-seal → re-export cycle and operator approval:

1. **MRL dimension reduction** (1024→512 or 1024→256): 2–4× vector storage
   reduction. Model supports it natively; `HKASK_EMBEDDING_DIM` knob exists.
   Requires retrieval recalibration.
2. **Binary quantization** (int8→1-bit): 8× vector storage reduction vs int8.
   Recall cost unmeasured.
3. **Passage-text compression** in shipped bundle: variable savings. Read-only
   consumers may not need full text for every row.

---

*Version 1.0.0 (2026-12-18): Initial document. Anchors the storage design
after wave-5+6 optimizations (2026-10-31) and the int8-exclusive migration
(commit `c913fce3d4`, 2026-11-19). Written to fill the gap identified
2026-12-18: no dedicated corpus-storage reference model existed; rationale
lived only as commit annotations in `corpus.md` and
`memory-system-specification.md`.*
