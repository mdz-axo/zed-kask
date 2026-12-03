---
title: "Refactor-architecture follow-up — kask core crates (2026-12-03)"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-03
version: "1.0.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, trust]
---

# Refactor-architecture follow-up — kask core crates (2026-12-03)

Second pass over the `kask/crates/` core library crates and the MCP tool
surface, after the 2026-12-02 audit/remediation recorded in
[`refactor-audit-2026-12-02.md`](refactor-audit-2026-12-02.md). Baseline:
clean tree at `dd962ea`. Executed changes are commit `da42344`; this record
and the next-steps list are committed separately.

## Scope and anchors

- 24 in-scope crates (25 `kask/crates/` members minus
  `hkask-mcp-test-support`; `dme-harness` and `kask_bridge` included by
  directory membership). Root `crates/hkask-*` integration crates were out
  of scope.
- Reference-model inventory: 17 anchored (external model in `zk-ref-open`
  and/or a published standard with a docbase locator), 7
  internal-spec-only (`hkask-memory`, `hkask-lisp`, `hkask-inference`,
  `hkask-ipc-wire`, `hkask-keystore`, `hkask-steer-core`, `dme-harness`),
  0 unanchored. `onto_anchor` receipts: `refactoring` →
  `software_refactoring`; `deep module` → `deep_module` (both derived,
  Fowler 2018 / Ousterhout 2018).
- `patterns` refused all three top candidates: static code structure is not
  a dynamical regime. `logic` LOG-1 passed; D/P routing sent schema/count/
  reachability checks to deterministic tools and redundancy judgments to
  P. `falsifiability` on the `curator_consult` redundancy claim returned
  `untested_remainder` (the missing test is external-client usage).

## Executed (commit `da42344`)

| ID | Change |
|---|---|
| C1 | Deleted `hkask-mcp` dead surface: `ToolInfo`, `McpRuntime::get_tool_info`, `McpTool.server_id`; `health_failure_count` became a `test-fixture` seam so the crash-loop breaker test keeps its assertion path. Scoping tests now read the public `registered_servers()` snapshot. |
| C2 | `ledger_error_kind` uses the typed `InvocationFailed.kind` when present; untyped rmcp deserialization and transport errors keep the historical display classification. |
| C3 | `recall_outcome` is the one recall/fallback path for `curator_semantic_search` and `curator_consult`; both envelopes and degradation counts are unchanged. |
| C4 | `require_sign_grant` / `require_payload` collapse the 13 Nostr `admit_*` prologues; per-kind validation and the compiler-exhaustive dispatch match are untouched. |

Docs whose cited lines moved were re-anchored in the same commit.

## Validation evidence

- `cargo check -p hkask-mcp -p hkask-mcp-curator -p kask_bridge --all-targets`: clean.
- `cargo check -p zed --all-targets`: clean (reverse-dependency proof for
  the `McpTool` field removal).
- `cargo test -p hkask-mcp --lib`: 28 passed.
- `cargo test -p hkask-mcp --features test-fixture --test reconnect_integration -- --test-threads=1`: 18 passed.
- `cargo test -p hkask-mcp-curator`: 93 passed.
- `cargo test -p kask_bridge`: 355 passed.
- Scoped clippy on all three crates: clean (one pre-existing
  `result_large_err` warning in dependency crate `agent`, unrelated).
- Scoped rustfmt: clean.
- Docs gates: `check-docs-citations` 1578 resolved / 0 rotted;
  `check-docs-citation-anchors` 131 matched;
  `check-docs-citation-drift` 0 `@sym` mismatches (469 shifted-region
  warnings, pre-existing audit-hash noise);
  `check-code-docs-citations` 142 resolved / 0 rotted.
- RA-2 `overall_status`: `pass` for C1, C2, C3 and C4.

## Proposed next steps (not executed)

1. **C5 — corpus cache writer.** Extract one contained sidecar+content
   writer for `corpus_cache` and `corpus_cache_work`
   (`kask/mcp-servers/hkask-mcp-corpus/src/tools/storage.rs:18-120`,
   `tools/gather.rs:51-130`), preserving each tool's payload (`label` vs
   `slug` sidecar keys) and the sidecar-first rollback ordering.
2. **C6 — media EDL plan normalization.** Share the remaining range-merge
   logic between `educt_render_edl` and `layers_render_edl`
   (`tools/educt.rs:2091`, `tools/layers/edl.rs:324`); both already call
   `crate::assets::render_time_plan`.
3. **Tool-surface rulings (observable to MCP clients, so not pure
   refactors):** merge/retire `curator_consult`; unify the two corpus cache
   tools; reconcile `educt_*` vs `layers_*`; rename `forecast_list` /
   `scenario_forecast_list`; decide whether `job_submit`'s duplicated
   direct-operation surface is acceptable. For `curator_consult`, gather
   external-client usage telemetry first — the falsifiability run left the
   placeholder hypothesis untested.
4. **Anchor ingestion (D10 gate):** decide whether to ingest external
   models for the 7 internal-spec-only crates and whether the NIP-34 /
   NIP-100 texts belong in `zk-ref-open`.
5. **Measure before changing the envelope:** the success-path JSON
   serialize/parse round-trip (`hkask-mcp-server` `execute_tool` →
   `hkask-mcp` `parse_call_result`) has no measured token/latency cost
   yet; measure before adding `structured_content` to success responses.

No further refactor round starts without a new operator instruction.