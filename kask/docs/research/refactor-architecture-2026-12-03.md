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
- Reference-model inventory: 24 anchored, 0 internal-spec-only,
  0 unanchored. The 7 formerly internal-spec-only crates now cite their
  external models in their crate roots; the `anchor-crates-2026-12-03`
  revision added NIP-34, Kanbanstr NIP-100, and the Weight-Space
  Programming commentary to `zk-ref-open` (run `78e1e4ee…`, 291,460
  passages). `onto_anchor` receipts: `refactoring` →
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

## Tool-surface deletion (executed 2026-12-03, operator rulings 1 and 2a)

A 30-day `reg.tool` census (6,684 records, 6,552 on the current surface
after excluding retired servers) and a live `tools/list` capture of all 11
servers (252 advertised tools) preceded the ruling. 86 of 252 tools had
zero calls in the window; the removal list was narrowed to what had no
runtime or skill callers.

- **Corpus:** deleted `corpus_cache`, `corpus_cache_work`,
  `corpus_dedup_chunks`, and `corpus_consolidate_chunks`; removed the
  gather module, the consolidation service, the clustering/dedup helpers,
  and their tests. The server is 20 tools.
- **Media:** deleted 10 of the 13 `layers_*` tools, keeping the three the
  media panel calls at runtime (`layers_store`, `layers_transcript`,
  `layers_render_redactions`). The deleted passes' templates, the
  track-stitcher module, the scene-detection/keyframe-range helpers, and
  their tests were removed. The server is 81 tools.
- **Settings:** `tagging_model` / `HKASK_MEDIA_TAGGING_MODEL` and
  `DEFAULT_MEDIA_TAGGING_MODEL` were removed with the grounded tagging
  pass, their only production consumer; the sound-annotation setting stays
  (the speaker pass's audio source still uses it).
- Fleet total is 238 tools. C5 (corpus cache writer) and C6 (media EDL
  plan normalization) are moot: their target tools were deleted.

`curator_consult` was kept: 13 calls in the window and designed callers in
`create-skill` and `story-craft`; its internal recall path was already
shared in C3. `forecast_list` / `scenario_forecast_list` and `job_submit`
remain distinct surfaces.

The success-envelope cost was measured: the body is nested once, and the
`duration_ms` + `usage` wrapper adds a constant 41 bytes (15-byte, 698-byte
and 550,016-byte bodies). No envelope refactor is warranted; the earlier
double-serialization framing was wrong.

## Remaining queue (not executed)

1. **Anchor ingestion (executed 2026-12-03):** the 7 internal-spec-only
   crates now cite external models held in `zk-ref-open`; NIP-34 (public
   domain) and Kanbanstr NIP-100 (MIT, from `vivganes/kanbanstr` — not the
   closed NIPs-repo PR #852) were ingested, plus operator-owned
   Weight-Space Programming commentary. Release upload is deferred; the
   bundle is installed locally and recall-verified.
2. **Adoption watch:** the deleted tools stay deleted — their entry
   points, exclusive pass machinery, and tests are removed from code, not
   feature-flagged. A follow-up pass removed the residual layer-pass
   execution core, the unified-search recording query, and the stale
   `cluster` module name. If a future corpus pipeline needs
   cache/dedup/consolidate stages, reintroduce them as a deliberate
   design, not a compatibility shim.

No further refactor round starts without a new operator instruction.