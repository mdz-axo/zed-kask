---
title: "hkask-condenser — Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-28
version: "1.6.2"
status: "Active"
domain: "Condensation"
mds_categories: [domain, lifecycle]
---

# hkask-condenser — Reference

`hkask-condenser` exposes synchronous compression (`cso:data_compression`) and
bounded in-memory spillover (`cso:cache_memory`, `cso:access_control`,
`dpv:HashFunctions` / `cso:hash_functions`) domain logic. Public modules are
`engine`, `spillover`, and `types`; `algorithms` and `saliency` remain
crate-private (`kask/crates/hkask-condenser/src/hkask_condenser.rs:53-57`).

| Section | Jump to |
| --- | --- |
| Public types & methods | [Public types and methods](#public-types-and-methods) |
| Class & bridge integration | [Class and integration diagram](#class-and-integration-diagram) |
| Compression budgets | [Profiles](#profiles) |
| Category-to-algorithm routing | [Algorithm routes](#algorithm-routes) |
| Runtime bridge & compaction split | [Runtime bridge contract](#runtime-bridge-contract), [Compaction](#compaction) |
| Tuning procedure | [Procedures](#procedures) |

## Public types and methods

| Surface | Purpose | Evidence |
| --- | --- | --- |
| `CondenserEngine::new` / `Default::default` | create an engine storing only `Profile::Normal`; `default` delegates to `new` | `kask/crates/hkask-condenser/src/engine.rs:26-37` |
| `CondenserEngine::compress` | derive ontology anchor, try AST-safe JSON array condensation when structured, classify, select algorithm, compress, and report metrics | `kask/crates/hkask-condenser/src/engine.rs:39-110` |
| `CondenserEngine::set_profile` / `profile` | mutate/read the active profile | `kask/crates/hkask-condenser/src/engine.rs:112-119` |
| `Profile` | heavy, normal, soft, light budgets | `kask/crates/hkask-condenser/src/types.rs:27-82` |
| `ContextCategory` | eight dispatch categories | `kask/crates/hkask-condenser/src/types.rs:84-96` |
| `CompressedOutput` | content, route, profile, size, reduction, signals | `kask/crates/hkask-condenser/src/types.rs:129-145` |
| `CondenserHealthSignal` | non-fatal algorithm anomaly data | `kask/crates/hkask-condenser/src/types.rs:147-169` |
| `SpilloverStore` / `SpilloverVault` | bounded LRU, `BLAKE3` content-addressed (`kask://spillover/<64-hex>`) in-memory store with `D100` `public_seen` non-interference | `kask/crates/hkask-condenser/src/spillover.rs:228-235`, `kask/crates/hkask-condenser/src/spillover.rs:713-816` |
| `SpilloverPrivacy` | `Public` / `Private` (`D100`) provenance lattice label | `kask/crates/hkask-condenser/src/spillover.rs:57-74` |
| `SpilloverReceipt` / `SpilloverSlice` / `SpilloverError` | handle metadata, bounded line/byte slice result, and typed URI/privacy/eviction errors | `kask/crates/hkask-condenser/src/spillover.rs:78-129`, `kask/crates/hkask-condenser/src/spillover.rs:189-211` |
| `SpilloverSearchMatch` / `SpilloverSearchOptions` / `SpilloverSearchResult` | literal substring search over a stored spillover entry (`SpilloverVault::search_lines`, capped at `MAX_SEARCH_MATCHES = 50`) | `kask/crates/hkask-condenser/src/spillover.rs:132-186`, `kask/crates/hkask-condenser/src/spillover.rs:800-808` |
| `SpilloverVault::read_slice` / `read_slice_bytes` | bounded 1-based line slice or 0-based byte-range continuation for lines exceeding `MAX_SLICE_BYTES` | `kask/crates/hkask-condenser/src/spillover.rs:774-796` |
| `SpilloverVault::rehydrate_verified` | re-insert persisted raw output only when its `BLAKE3` digest matches `expected_uri`, returning `Option<SpilloverReceipt>` | `kask/crates/hkask-condenser/src/spillover.rs:753-762` |
| `condense_text_with_spillover` | preserve existing spillover handles or attach a notice only when compressed text + notice achieve strict net byte savings (`MIN_NET_SAVINGS_BYTES = 64`) | `kask/crates/hkask-condenser/src/spillover.rs:905-965` |
| `is_spillover_uri` / `parse_spillover_hash` / `extract_spillover_uris` / `format_condensed_spillover_notice` | URI validation, parsing, extraction, and notice formatting | `kask/crates/hkask-condenser/src/spillover.rs:820-894` |

## Class and integration diagram

```mermaid
classDiagram
    class CondenserEngine {
        -profile: Profile
        +new()
        +compress(tool, output, category) CompressedOutput
        +set_profile(profile)
        +profile() Profile
    }
    class CondenserAlgorithm {
        <<interface>>
        +name()
        +compress(input, profile, category, anchor)
        +compress_budgeted(input, lines, budget, anchor)
    }
    class RtkStyleAlgorithm
    class WordRankAlgorithm
    class FlashrankAlgorithm
    class SpilloverVault {
        +put(tool, raw, privacy) SpilloverReceipt
        +read_slice(uri, start, end, caller_privacy) SpilloverSlice
        +read_slice_bytes(uri, start_byte, end_byte, caller_privacy) SpilloverSlice
        +search_lines(uri, query, opts, caller_privacy) SpilloverSearchResult
        +rehydrate_verified(tool, raw, expected_uri, privacy) Option~SpilloverReceipt~
    }
    class BridgeThreadCondenser {
        +compress_tool_result(tool, output)
    }
    CondenserEngine ..> RtkStyleAlgorithm : selects
    CondenserEngine ..> WordRankAlgorithm : selects
    CondenserEngine ..> FlashrankAlgorithm : selects
    CondenserEngine ..> CondenserAlgorithm : invokes via borrowed trait object
    RtkStyleAlgorithm ..|> CondenserAlgorithm
    WordRankAlgorithm ..|> CondenserAlgorithm
    FlashrankAlgorithm ..|> CondenserAlgorithm
    BridgeThreadCondenser --> CondenserEngine
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-COND-003
verified_date: 2026-12-28
verified_against: kask/crates/hkask-condenser/src/engine.rs:22-120; kask/crates/hkask-condenser/src/algorithms.rs:80-119,225,445,965; kask/crates/hkask-condenser/src/spillover.rs:228-235,713-816,905-965; kask/crates/kask_bridge/src/condenser_bridge.rs:18-72
status: VERIFIED
-->

## Profiles

| Profile | Retention | Maximum lines | Evidence |
| --- | ---: | ---: | --- |
| `Heavy` | 0.10 | 30 | `kask/crates/hkask-condenser/src/types.rs:39-55` |
| `Normal` | 0.20 | 80 | `kask/crates/hkask-condenser/src/types.rs:39-55` |
| `Soft` | 0.60 | 200 | `kask/crates/hkask-condenser/src/types.rs:39-55` |
| `Light` | 0.95 | none | `kask/crates/hkask-condenser/src/types.rs:39-55` |

Inputs below `MIN_COMPRESSIBLE_LINES` (8 lines) pass through uncompressed at
every profile (`kask/crates/hkask-condenser/src/algorithms.rs`).

## Algorithm routes

The engine stores only the active profile. Its exhaustive category match
borrows the selected stateless algorithm as `&dyn CondenserAlgorithm`, through
which it invokes compression. `Unknown` is an explicit match alternative, not
an algorithm-selection fallback:

| Algorithm | Categories | Evidence |
| --- | --- | --- |
| `try_compress_structured_json_array` | AST-safe pre-pass for homogeneous JSON object arrays (valid JSON preserved with `_kask_elided_count` markers, extrema, and error/null outliers) | `kask/crates/hkask-condenser/src/algorithms.rs:965`, `kask/crates/hkask-condenser/src/engine.rs:50-60` |
| `&RtkStyleAlgorithm` | `ShellCommand`, `TestOutput`, `BuildOutput` | `kask/crates/hkask-condenser/src/engine.rs:63-66` |
| `&WordRankAlgorithm` | `ConversationHistory`, `LogOutput` | `kask/crates/hkask-condenser/src/engine.rs:67-69` |
| `&FlashrankAlgorithm` | `FileContents`, `StructuredData`, `Unknown` (incremental Maximal Marginal Relevance, Carbonell & Goldstein, SIGIR 1998) | `kask/crates/hkask-condenser/src/engine.rs:70-72`; `kask/crates/hkask-condenser/src/algorithms.rs:462` |

`classify_tool` performs exact token matching before substring fallback
(`kask/crates/hkask-condenser/src/algorithms.rs`, `classify_tool`). An explicit
category overrides tool-name classification. The engine derives an ontology
anchor from the tool name before invoking the selected algorithm
(`kask/crates/hkask-condenser/src/engine.rs`, `CondenserEngine::compress`).
The retained `CondenserAlgorithm::compress` default body shares line collection,
profile budgeting, and unchanged-input passthrough before calling the selected
implementation's `compress_budgeted`
(`kask/crates/hkask-condenser/src/algorithms.rs`, `CondenserAlgorithm`).

## Runtime bridge contract

`BridgeThreadCondenser` owns a mutex-protected engine and the incoming-result
auto-compression flag
(`kask/crates/kask_bridge/src/condenser_bridge.rs:19-39`). Its single method's
gate:

| Method | Gate | Mutation target | Evidence |
| --- | --- | --- | --- |
| `compress_tool_result` | `auto_compress_tool_results` must be true | incoming stored result text | `kask/crates/kask_bridge/src/condenser_bridge.rs:42-73` |

The exact protected source-tool list is at `crates/agent/src/thread.rs:228-237`
(`NO_COMPRESS_TOOLS`) — an ingestion policy.

## Compaction

Compaction does not use this package. The deterministic pre-shrink
(run-length collapse + head+tail windowing) is owned by
`crates/agent/src/kask_compaction.rs`, runs in-process on the summarizer's
request copy for both manual and automatic compaction, and is specified in
`kask/docs/architecture/compaction-pipeline-spec.md`. The composition root
installs the bridge for ingestion only
(`crates/zed/src/main.rs`).

## Diagnostics

The engine emits diagnostic `hkask.condenser` events for routing and reduction;
these are not `reg.*` feedback signals
(`kask/crates/hkask-condenser/src/engine.rs`, module telemetry documentation
and `CondenserEngine::compress`). Health signals are
returned with content and describe anomalies rather than turning them into
compression failures (`kask/crates/hkask-condenser/src/types.rs:141-169`).

## Procedures

### Tune compression

Use this procedure to change compression aggressiveness and verify the runtime
entry point without changing native summary persistence.

```mermaid
flowchart TD
    A[Choose profile] --> B[Verify category-to-algorithm route]
    B --> C[Test incoming-result behavior]
    C --> D[Verify protected content remains unchanged]
    D --> E[Run focused tests]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-COND-002
verified_date: 2026-12-28
verified_against: kask/crates/hkask-condenser/src/types.rs:27-82; kask/crates/hkask-condenser/src/engine.rs:22-120; kask/crates/kask_bridge/src/condenser_bridge.rs:40-126; crates/agent/src/thread.rs:228-237,10006-10087
status: VERIFIED
-->

#### 1. Choose a profile

Set `kask.condenser.profile` to one of the four values parsed by `Profile`
(`kask/crates/hkask-condenser/src/types.rs:27-82`):

| Profile | Retention | Maximum lines |
| --- | ---: | ---: |
| `heavy` | 10% | 30 |
| `normal` | 20% | 80 |
| `soft` | 60% | 200 |
| `light` | 95% | none |

Inputs below `MIN_COMPRESSIBLE_LINES` (8 lines) pass through uncompressed at
every profile — a fenced one-line terminal result is three lines and must
reach the agent intact (`kask/crates/hkask-condenser/src/algorithms.rs`).

The bridge defaults to `normal`; incoming-result compression defaults off
(`kask/crates/kask_bridge/src/settings.rs:329-348`). The composition root
installs the condenser even when that flag is false so enabling it later needs
no restart beyond the settings observer
(`crates/zed/src/main.rs:2498-2508`).

#### 2. Verify algorithm selection

Run a representative output through `CondenserEngine::compress`. Without an
explicit category, `classify_tool` classifies the tool name; the engine's
exhaustive match selects the algorithm
(`kask/crates/hkask-condenser/src/engine.rs`, `CondenserEngine::compress`;
`kask/crates/hkask-condenser/src/algorithms.rs`, `classify_tool`). Expected routes are:

- shell/test/build → `rtk_style`;
- conversation/log → `word_rank`;
- file/structured/unknown → `flashrank`.

The mappings are declared in `CondenserEngine::compress`
(`kask/crates/hkask-condenser/src/engine.rs`).

#### 3. Test incoming tool-result compression

With `auto_compress_tool_results = false`, verify
`compress_tool_result(tool, output)` returns the original. Enable it and verify
the result is no larger than the source. Short inputs (below
`MIN_COMPRESSIBLE_LINES`) must return the original at every profile. The gate
and dispatch are at
`kask/crates/kask_bridge/src/condenser_bridge.rs:42-73`; focused tests are at
`kask/crates/kask_bridge/src/condenser_bridge.rs:75-126`.

#### 4. Verify preservation boundaries

Confirm the following remain byte-for-byte unchanged at ingestion:

- user and assistant prose (never routed through the condenser);
- tools in `NO_COMPRESS_TOOLS` (`crates/agent/src/thread.rs`);
- non-text content.

#### 5. Validate

Run focused tests for `hkask-condenser` and `kask_bridge` condenser behavior.
Inspect `CompressedOutput.reduction_pct` and
`health_signals`, defined at
`kask/crates/hkask-condenser/src/types.rs:129-169`. A smaller line-level output
is evidence of reduction, not proof that the provider's token ceiling is met.
For the compaction pipeline's own validation, see
`kask/docs/architecture/compaction-pipeline-spec.md`.

## Further reading

- [Condenser explanation](./explanation.md)
