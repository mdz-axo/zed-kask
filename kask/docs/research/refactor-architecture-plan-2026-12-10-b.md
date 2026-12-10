# zed-kask refactoring and optimization plan — 2026-12-10 (Plan B)

**Status:** read-only plan. No source, test, or config edit; no commit; no working-tree-wide mutation. This is the only repository file this session writes; baseline command logs went to `/tmp`.

**Canonical status (operator ruling, 2026-12-10):** this file is the canonical plan and closeout record for the 2026-12-10 refactoring work. `refactor-architecture-plan-2026-12-10.md` is superseded as a planning authority and retained only as the concurrent Plan A record; its remaining dispositions are folded into §10.4. The path note below is historical.

**Path note.** The requested path `kask/docs/research/refactor-architecture-plan-2026-12-10.md` is occupied by an untracked concurrent plan (preserved, not read as authority and not overwritten). This plan is delivered at `kask/docs/research/refactor-architecture-plan-2026-12-10-b.md`. The operator may merge or rename it.

**Concurrent-work boundary.** The concurrent plan's R1/R2/R3 have landed: `c48624bdb4` (Nostr RequestGeneration), `ac82b2000d` (DME byte-hash forwarder), and `3d49a4b035` (curator condensation cosine characterization). They are complete and outside this plan's write set. A separate concurrent feature is actively editing `kask/mcp-servers/hkask-mcp-scenarios/{src/hkask_mcp_scenarios.rs,src/requests.rs,tests/tool_behavior.rs}`, `crates/scenarios_panel/src/scenarios_panel.rs`, and `kask/docs/reference/mcp-servers/scenarios.md` (reviewed-marginal declaration). Those files are **out of this plan's write set**; M6 is deferred until they land. Earlier in this session `kask/crates/hkask-memory/src/federated_recall.rs`, `kask/crates/hkask-memory/tests/federated_source.rs`, and `kask/mcp-servers/hkask-mcp-corpus/src/tools/calibration.rs` were also modified; they are clean at the time of writing but must be re-checked before execution. No finding here depends on those bytes.

**Evidence discipline.** Every empirical claim cites `file:line` or an inspected path plus its inspection oracle. Every proposed check is labeled **not run** unless this session executed it. Reference-model citations were retrieved from `zk-ref-open` / `capabilities-researcher` in this session; the operator-supplied Rust Design Patterns ref ending `:554` was not independently retrieved and is not used as a load-bearing citation.

---

## 1. Executive summary and ranked priorities

Six candidates survive adversarial challenge. They are ranked by change amplification and correctness consequence, not crate size.

| Rank | ID | Change | Why now | Risk / cost |
|---:|---|---|---|---|
| 1 | **M1** | Consolidate curator memory maintenance into `hkask-memory`; delete the unused shared 3-tuple/no-admission methods and the curator's duplicate implementations; update the stale memory specification | Two production implementations of prune/dedup with different admission, provenance-lane, and scan-limit semantics; the shared methods have no production callers, while the curator's copies carry the real safety contract | High value, high care: provenance isolation is a security boundary. Structure-only if the canonical semantics are ratified first |
| 2 | **M2** | Unify curator private-DB path resolution and forward `HKASK_CURATOR_PRIVATE_DB` to the child | Editor and child can open different private stores under documented env overrides; the child ignores the documented private override entirely | Config-triggered correctness fix; behavior changes only under non-default overrides. Requires an operator choice between two override semantics |
| 3 | **M3** | Add a typed `gallery_list_assets` response to `hkask-media::wire`; serialize it in the server and deserialize it in `media_panel` | The server builds the listing as ad-hoc JSON and the panel re-parses it field-by-field, while sibling responses already have shared DTOs | Low/medium. Preserve tolerant defaults and the panel's contextual checks |
| 4 | **M4** | Route kata and scenarios test helpers through `hkask-mcp-test-support`; optionally promote media's recursive schema-closure check | Two exact test-helper duplicates; one stronger generic check trapped in a media test file | Test-only, low risk |
| 5 | **M5** | Delete the corpus `strip_gutenberg_headers` pass-through and correct the stale `kanban_wire` TaskStatus doc reference | Trivial pass-through and a false documentation claim | Trivial |
| 6 | **M6** (deferred) | Type the scenarios server's project list/get responses in `scenarios_wire` | Server responses are ad-hoc `json!`; the panel's types are intentional lossy projections, so this is server-side typing only | **Deferred:** concurrent feature edits are in the scenarios server; re-baseline before any work |

**Not in this plan's write set:** the landed R1 (Nostr RequestGeneration), R2 (DME byte hash), and R3 (curator f32 cosine) commits, and the active scenarios feature. Rejected candidates and reasons are in §3.4.

---

## 2. T1 — frozen scope and baseline

### 2.1 Inventory method and reconciliation

**Oracles:** root `Cargo.toml` workspace members (`Cargo.toml:259–321` for hKask/MCP, `:42–43` and `:291–305` for GPUI); filesystem `find`/`ls`; `find … -name '*.rs' -not -path '*/target/*' | xargs cat | wc -l` for physical LOC; `grep -rhE '#\[([a-zA-Z_]+::)*test\]|#\[rstest\]'` for test markers (counts `#[test]`, `#[tokio::test]`, `#[gpui::test]`, and `#[rstest]`). Test markers are a lexical proxy, not discovered/runnable tests; feature gates, macro expansion, and custom harnesses can differ.

| Class | Directories | LOC | Test markers | Reconciliation |
|---|---:|---:|---:|---|
| hKask library crates, top-level `kask/crates/*` | 27 | 184,511 | 2,055 | All 27 are explicit members at `Cargo.toml:259–289`; `hkask-won` counted excluding its `interop/` subtree |
| MCP servers, `kask/mcp-servers/*` | 11 | 174,994 | 1,688 | All 11 are explicit members at `Cargo.toml:310–321` |
| GPUI surfaces, named `crates/*` | 16 | 70,341 | 566 | All 16 are explicit members at `Cargo.toml:42–43,291–305` |
| **Total active scope** | **54** | **430,846** | **4,309** | 27 + 11 + 16 = 54 |
| Nested WoN interop members (supporting-only) | 3 | 4,368 | 54 | `Cargo.toml:281–283`; excluded from the parent `hkask-won` count and from the refactor backlog |

`crates/outline_panel` and `crates/project_panel` are upstream Zed panels, not hKask surfaces; they are out of scope. No other `crates/hkask-*` or hKask `*_panel` directories exist beyond the 16 named surfaces.

### 2.2 Scope map and T2 boundary screen

Each unit has an alignment entry or a named exclusion. "Aligned" means the entry surface earns its keep under the deletion test; it is not a certification of every internal seam. LOC/test markers are the live-worktree snapshot and will move with concurrent edits.

#### hKask library crates (`kask/crates/`)

| Manifest | Unit | LOC | Tests | Alignment / disposition |
|---:|---|---:|---:|---|
| 259 | hkask-types | 9,491 | 121 | Aligned: shared vocabulary, similarity, hashing, tool schema. M1/M3 consume it; no structural change |
| 260 | hkask-ipc-wire | 1,923 | 11 | Aligned: wire/IPC change boundary. M5 corrects one stale doc reference; M6 (deferred) would add scenarios DTOs |
| 261 | kask_bridge | 39,248 | 423 | Aligned: D8 sole bidirectional seam. M1 changes one private-forgetting call; M2 changes env allowlist/passthrough only |
| 262 | hkask-keystore | 1,693 | 27 | Aligned: keychain/namespace policy; no change |
| 263 | hkask-regulation | 17,538 | 202 | Aligned: cybernetic control surface; no change |
| 264 | hkask-forecast | 2,435 | 62 | Aligned: shared forecast math already consumed by scenarios server and graph widget; no change |
| 265 | hkask-lisp | 8,114 | 105 | Aligned: bounded evaluator; no change |
| 267 | hkask-memory | 13,148 | 148 | **M1 target:** maintenance kernel; dead 3-tuple methods removed, admission/provenance-aware API added |
| 268 | hkask-mcp | 5,450 | 39 | Aligned: editor-side runtime, distinct from child server framework; no change |
| 269 | hkask-mcp-server | 4,373 | 58 | Aligned: child bootstrap, security, tool execution; no change |
| 270 | hkask-mcp-test-support | 211 | 2 | Aligned: dev-only shared harness. **M4** routes two duplicates through it |
| 271 | hkask-storage | 13,006 | 107 | Aligned: SQLCipher/h_mem/embedding ownership; no change |
| 272 | hkask-inference | 8,790 | 84 | Aligned: inference IPC/client/providers; no change |
| 273 | hkask-bridge-ontology | 13,760 | 126 | Aligned: published ontology ladder; no change |
| 274 | hkask-condenser | 3,791 | 60 | Aligned: context compression, distinct from curator condensation policy; no change |
| 275 | hkask-steer-core | 283 | 9 | Aligned: zed-free prompt/advertisement rules; no change |
| 276 | dme-harness | 6,897 | 56 | R2 landed (`ac82b2000d`); no further change. Local f64 cosine rejected as a consolidation (single caller, different precision contract) |
| 277 | hkask-nostr-core | 1,263 | 22 | Aligned: public event operations; no change |
| 278 | hkask-git-nostr | 1,393 | 7 | Aligned: NIP-34 construction; no change |
| 279 | hkask-kanban-nostr | 1,089 | 7 | Aligned: NIP-100 projection; no change |
| 280 | hkask-won | 3,178 | 24 | Aligned: WoN codec/settlement; local `sha256_hex` retained (no `hkask-types` dependency; protocol independence) |
| 284 | hkask-rubric | 1,447 | 11 | Aligned: rubric/decision contract; no change |
| 285 | hkask-nostr-signer | 3,115 | 37 | Aligned: editor-only secret operations; no change |
| 286 | hkask-wallet-core | 1,891 | 23 | Aligned: spend policy/amount/BOLT11; no change |
| 287 | hkask-experimentation | 8,206 | 78 | Aligned: experiment store/contracts; no change |
| 288 | hkask-kata-kanban | 8,286 | 97 | Aligned: board/task/goal service; **M4** only touches its server's test fixture |
| 289 | hkask-media | 4,492 | 109 | Aligned: media algebra/wire. **M3** adds the missing listing response DTO |

#### MCP servers (`kask/mcp-servers/`)

| Manifest | Unit | LOC | Tests | Alignment / disposition |
|---:|---|---:|---:|---|
| 310 | hkask-mcp-scenarios | 14,429 | 126 | Aligned: delegates forecast math to `hkask-forecast`. **M4** test helper; **M6 deferred** behind concurrent feature edits |
| 311 | hkask-mcp-research | 21,069 | 276 | Aligned: provider pool, evidence, runs; `provider_http_client` name twin is intentional per-call-class policy; no change |
| 312 | hkask-mcp-curator | 18,384 | 177 | **M1 target** (maintenance duplication), **M2 target** (private path). Cosine R3 landed (`3d49a4b035`) and is excluded |
| 313 | hkask-mcp-kata-kanban | 8,487 | 94 | Aligned: delegates to `hkask-kata-kanban`. **M4** removes its duplicate `parse_envelope` |
| 315 | hkask-mcp-corpus | 32,578 | 294 | Aligned: services/tools split; **M5** deletes one pass-through wrapper |
| 316 | hkask-mcp-media | 46,494 | 423 | Aligned: media domain server. **M3** types the listing response; **M4** optionally promotes its recursive schema check |
| 317 | hkask-mcp-experimentation | 4,453 | 48 | Aligned: delegates to `hkask-experimentation`; no change |
| 318 | hkask-mcp-nostr-relay | 5,260 | 79 | Aligned: relay/admission/archive; no change |
| 319 | hkask-mcp-nostr-client | 12,900 | 116 | Aligned: uses `hkask-nostr-core`, `hkask-git-nostr`, `hkask-won`; relay dependency is dev-only (`Cargo.toml:66–70`); no change |
| 320 | hkask-mcp-nostr-blossom | 4,147 | 20 | Aligned: Blossom sidecar; no change |
| 321 | hkask-mcp-wallet | 6,793 | 35 | Aligned: delegates policy/BOLT11 to `hkask-wallet-core`; no change |

#### GPUI surfaces (`crates/`)

| Manifest | Unit | LOC | Tests | Alignment / disposition |
|---:|---|---:|---:|---|
| 42 | kanban_panel | 4,759 | 45 | Aligned: uses `hkask-panel-ui`, `hkask-tool-invoker`, `hkask-kata-kanban`; no change |
| 43 | hkask-panel-ui | 248 | 2 | Aligned: `RequestGeneration`, panel chrome; no change |
| 291 | hkask-tool-invoker | 160 | 0 | Aligned: governed dispatch leaf; no change |
| 292 | hkask-viz-core | 573 | 9 | Aligned: D18 block-renderer composition; no change |
| 293 | hkask-graph-widget | 2,480 | 40 | Aligned: delegates posterior math to `hkask-forecast`; no change |
| 294 | hkask-composition-graph-widget | 1,782 | 13 | Aligned: GOLEM projection; no change |
| 295 | hkask-kanban-widget | 2,949 | 61 | Aligned: passive renderer + governed move; no change |
| 296 | hkask-steer | 1,023 | 8 | Aligned: Steer lifecycle; re-exports zed-free `hkask-steer-core`; no change |
| 298 | composition_panel | 3,559 | 35 | Aligned: file-backed composition view; no change |
| 299 | media_panel | 21,636 | 149 | **M3 target:** listing parser consumes the new DTO; contextual validation remains |
| 300 | nostr_panel | 15,844 | 80 | R1 landed (`c48624bdb4`); no further change. Otherwise aligned |
| 301 | scenarios_panel | 5,587 | 16 | **Concurrent feature write set; excluded.** Tolerant projections over server snapshots; M6 would leave it unchanged |
| 302 | hkask-scenarios-widget | 1,056 | 21 | Aligned: scenario status widget, distinct from DAG; no change |
| 303 | hkask-media-widget | 8,149 | 87 | Aligned: media rendering behind D18; no change |
| 304 | hkask-media-benchmarks | 316 | 0 | Benchmark-only; inventory-only exclusion, no production surface |
| 305 | hkask-scenarios-benchmarks | 220 | 0 | Benchmark-only; inventory-only exclusion, no production surface |

### 2.3 Named exclusions

| Exclusion | Evidence | Reason |
|---|---|---|
| `kask/crates/hkask-won/interop/client-a` (`won-interop-a`) | `Cargo.toml:281`; 2,093 LOC / 22 markers | Independent protocol conformance harness; sharing its `sha256_hex` would weaken independent verification |
| `kask/crates/hkask-won/interop/client-b` (`won-interop-b`) | `Cargo.toml:282`; 1,442 / 31 | Explicitly "shares no protocol code with harness A or hkask-won" (`client-b/Cargo.toml` description); preserve independence |
| `kask/crates/hkask-won/interop/regtest` (`won-regtest`) | `Cargo.toml:283`; 833 / 1 | Local bitcoind chain fixture; test infrastructure, not production. Re-check compilation only if `hkask-mcp-wallet` changes (it does not here) |
| Upstream Zed crates | `Cargo.toml:3–322` | Out of scope except registered D-seams. D8 (`DIVERGENCE.md:51`), D18 (`:55`), D100 (`:123`) constrain M1/M2/M3; no upstream edit is proposed |
| `crates/outline_panel`, `crates/project_panel` | filesystem | Upstream panels, not hKask surfaces |
| Active scenarios feature files (`hkask-mcp-scenarios`, `scenarios_panel`, scenarios reference doc) | `git status` at writing | Avoid clobbering active uncommitted work; M6 deferred. Landed R1/R2/R3 commits are also outside this plan's write set |

### 2.4 Validation baseline (run in this session)

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | **Run:** rc 0 |
| `bash kask/scripts/test -p hkask-types -p hkask-memory -p hkask-mcp-curator -p hkask-mcp-scenarios` | **Run:** 581 tests, 581 passed, 2 skipped, rc 0 |
| `cargo clippy --locked -p hkask-types -p hkask-memory -p hkask-mcp-curator -p hkask-mcp-scenarios` | **Run:** rc 0 |
| `bash kask/scripts/test -p hkask-mcp-media -p hkask-mcp-kata-kanban -p hkask-mcp-corpus -p media_panel -p scenarios_panel` | **Run:** 1,143 tests, 1,143 passed, 2 skipped, rc 0 |
| `cargo clippy --locked -p hkask-mcp-media -p hkask-mcp-kata-kanban -p hkask-mcp-corpus -p media_panel -p scenarios_panel` | **Run:** rc 0 |
| `bash kask/scripts/test --list` | **Run:** 11 MCP servers + `kask_bridge` + `dme-harness` + `hkask-*` |

**Not run:** full `bash kask/scripts/test`, full `bash kask/scripts/check-clippy.sh`, `./script/clippy`, benchmarks, rust-analyzer/code actions, mutation checks, live MCP probes. The baseline reflects the live worktree, including concurrent edits; re-run scoped baselines before executing any phase.

---

## 3. T2/T4 — challenged findings register

### 3.1 Reference models and claim discipline

- **Fowler, _Refactoring_ (2nd ed., 2018):** refactoring is behavior-preserving; Inline Function and Strangler Fig guide the migrations. Verified carriers: `corpus:zk-ref-open::fine:utf8-646572697665642d72656769737472792d7265666572656e63652d6d6f64656c732e6d64:44` (derived-registry commentary) and `corpus:researcher::fine:utf8-5265666163746f72696e675f4d617274696e5f466f776c65722e706466:3345` (behavior-preserving inverse). `onto_anchor` → `derived:software_refactoring`, `derived:strangler_fig_pattern`.
- **Ousterhout, _A Philosophy of Software Design_ (2018), Ch. 2.1, 4, 7.1:** change amplification, deep modules, pass-through methods. Verified carriers: `corpus:zk-ref-open::fine:utf8-6f7573746572686f75742d706f73642d646565702d6d6f64756c65732e6d64:10` and `corpus:researcher::fine:utf8-5068696c6f736f7068795f6f665f536f6674776172655f44657369676e5f5f4f7573746572686f75742e706466:370`. `onto_anchor` → `derived:deep_module`, `derived:deletion_test`, `derived:change_amplification`.
- **Gamma et al., _Design Patterns_ (1994):** Adapter/Facade vocabulary only; no new pattern is introduced. Verified carrier: `corpus:researcher::fine:utf8-44657369676e5f7061747465726e735f47616d6d612d48656c6d2e706466:29`. `adapter pattern` resolves to `core:5w1h_core`; no private definition is assigned.
- **Rust Design Patterns:** corpus presence verified (`corpus:zk-ref-open::fine:utf8-727573742d64657369676e2d7061747465726e732e706466:21` table of contents; `:653` facade discussion). The operator-supplied Newtype ref ending `:554` was not independently retrieved and is not relied on; no Newtype citation is load-bearing here.
- **Pragmatic semantics:** source observations are IS/declarative; expected improvements are hypotheses, not measured results. Plan-only and no-clobber are Prohibitions; preservation and P5.5 deletion are Guardrails; "smallest existing module" is a Guideline. `code reuse` resolves to `core:5w1h_core` and requires an operator ruling before promotion; this plan uses the concrete operations instead of defining it.

### 3.2 Surviving candidates

#### M1 — Curator memory maintenance is duplicated, and the shared methods are dead production surface (High)

**Evidence (IS).**

- `kask/crates/hkask-memory/src/memory_store.rs:249-270` defines `normalize_value`; `kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:624-642` defines `normalize_dedup_value`. The bodies are identical apart from the name and one comment (verified by extraction/diff).
- `memory_store.rs:1652-1739` `dedup_by_normalized_value` groups by `(entity, attribute, normalized_value)` and reads `query_all(limit)`. It has **no production callers** (grep across `kask/`, `crates/`).
- `memory_store.rs:1490-1507` `prune_by_age` has **no production callers**. `memory_store.rs:1514-1547` `prune_by_age_in_prefixes` has exactly one: `kask/crates/kask_bridge/src/memory.rs:483` (private-store forgetting).
- `hkask_mcp_curator.rs:644-716` `prune_admitted_by_age` and `:718-802` `dedup_admitted_by_normalized_value` are the real production implementations. They add `call_admits` filtering (`hkask_mcp_curator.rs:144-148`), provenance-lane grouping, uncapped pagination (`backfill.rs:29-61`), and filter-after-limit ordering.
- `kask/mcp-servers/hkask-mcp-curator/tests/tool_behavior.rs:5859-6027` (`public_prune_dedup_and_reg_query_enforce_provenance_isolation`) pins the safety contract: public prune/dedup must not delete `PrivateInference` rows, and private dedup must not delete a lower-confidence public row.
- The specification is stale: `kask/docs/architecture/memory-system-specification.md:1216-1222` describes dedup as grouping by `(entity, attribute, normalized string value)` with no provenance lane or admission rule.

**Anchor.** Ousterhout change amplification/deep module; Fowler behavior-preserving refactoring; `derived:change_amplification`, `derived:deletion_test`.

**Behavior preserved / changed.** Preserve the curator's admission filtering, provenance-lane isolation, uncapped scan, and filter-after-limit semantics exactly. Intentionally delete the unused 3-tuple/no-admission methods and their tests; update the specification to the canonical semantics. No user-visible behavior change is intended.

**Falsifiers.**

1. `public_prune_dedup_and_reg_query_enforce_provenance_isolation` fails after consolidation → cross-lane deletion regressed.
2. A mixed-provenance store with more than 100,000 rows and a small `limit` shows a different scanned/deleted set than the current curator (filter-before-limit vs filter-after-limit) → behavior changed.
3. `cargo check`/clippy finds a production caller of `prune_by_age` or the old `dedup_by_normalized_value` → the deletion premise is false.
4. The new API cannot express `call_admits` → the curator tests fail.

**Expected observable improvement.** One maintenance kernel; approximately 210 curator lines and 140 dead shared lines removed; one specification of record; the safety test remains the seam.

#### M2 — Curator private-DB path resolution diverges across the editor/child seam (High, config-triggered)

**Evidence (IS).**

- Child: `kask/mcp-servers/hkask-mcp-curator/src/db.rs:28-38` `sibling_private_db_path` derives `curator-private.db` from the parent directory of the public DB path; `db.rs:97-121` uses it in `from_context`. It never reads `HKASK_CURATOR_PRIVATE_DB`.
- Editor: `kask/crates/hkask-memory/src/curator_store.rs:70-76` `resolve_curator_private_db_path` honors `HKASK_CURATOR_PRIVATE_DB` and defaults to `agents/curator/curator-private.db`; `kask/crates/kask_bridge/src/memory.rs:270-275` uses it.
- Governed launch: `kask/crates/kask_bridge/src/mcp_servers/catalog.rs:93-105` allowlists `HKASK_CURATOR_DB` but not `HKASK_CURATOR_PRIVATE_DB`. `emit_operator_override_env` (`kask/crates/kask_bridge/src/mcp_env.rs:480-493`) passes through allowlisted parent env vars, so adding the name is sufficient for forwarding.
- The documented contract is explicit: `kask/docs/architecture/memory-system-specification.md:226` and `:1476` name `HKASK_CURATOR_PRIVATE_DB` as the private path override.
- Defaults coincide (`agents/curator/curator.db` and `agents/curator/curator-private.db`), so a default install does not diverge. The trigger is a non-default `HKASK_CURATOR_DB` or any `HKASK_CURATOR_PRIVATE_DB`.

**Anchor.** Ousterhout information hiding; D100 private routing; `derived:software_refactoring`.

**Behavior preserved / changed.** Default paths are unchanged. Under overrides, the child will open the same private DB as the editor. This is an intentional behavior change to configuration semantics and needs an operator ruling (Option A vs B in §8).

**Falsifiers.**

1. With `HKASK_CURATOR_DB=/tmp/x/curator.db` and `HKASK_CURATOR_PRIVATE_DB` unset, the child and editor resolve different private paths (current behavior); after the fix they resolve the same path.
2. With `HKASK_CURATOR_PRIVATE_DB=/tmp/y/private.db`, the child still opens the sibling path → incomplete fix.
3. `build_mcp_server_env("curator", …)` does not contain `HKASK_CURATOR_PRIVATE_DB` when set in the parent → the allowlist fix is missing.

**Expected observable improvement.** One resolver; the child honors the documented override; no split-brain private store.

#### M3 — `gallery_list_assets` is the remaining untyped media listing contract (Medium)

**Evidence (IS).**

- Server: `kask/mcp-servers/hkask-mcp-media/src/tools/gallery.rs:1623-1647` builds `gallery_id/total/offset/limit/assets` with `serde_json::json!`; each asset is an ad-hoc object.
- Panel: `crates/media_panel/src/media_viewer/wire.rs:39-118` `parse_gallery_listing` manually validates the envelope and rows; `:1929-1994` `merge_gallery_records` manually extracts `path`, `media_type`, `index`, and `id` from `Value`s.
- Shared wire already types sibling responses: `kask/crates/hkask-media/src/wire.rs:600-633` (`GalleryDeleteImageResponse`, `GalleryAnnotationListResponse`), `:664-667` (`EductListTranscriptsResponse`), `:782-792` (`LayersTranscriptResponse`), but has only `GalleryListAssetsRequest` (`:383-391`).

**Anchor.** Ousterhout deep module / information hiding; `derived:change_amplification`.

**Behavior preserved / changed.** JSON shape is unchanged. The DTO must keep tolerant defaults: existing panel tests construct rows with only `index`/`path`/`media_type` (`crates/media_panel/src/media_viewer/tests.rs:573-583`). Contextual checks (offset equality, `assets.len() <= limit`, index continuity, non-empty fields) remain in the panel.

**Falsifiers.**

1. A before/after JSON fixture for `gallery_list_assets` differs → contract changed.
2. A required DTO field breaks existing tolerant fixtures → tolerance lost.
3. `parse_gallery_listing`/`merge_gallery_records` still perform the same manual `Value` extraction → the claimed deletion is false.

**Expected observable improvement.** One response contract; roughly 40–60 net lines of manual extraction removed; server/panel drift becomes a compile/test failure.

#### M4 — Test-support helpers are duplicated (Medium, test-only)

**Evidence (IS).**

- `kask/mcp-servers/hkask-mcp-kata-kanban/src/test_support.rs:116-119` `parse_envelope` is identical to `kask/crates/hkask-mcp-test-support/src/lib.rs:19-22`; the server already has the dev-dependency.
- `kask/mcp-servers/hkask-mcp-scenarios/tests/review_pins.rs:108-117` reimplements the closed-schema loop provided by `kask/crates/hkask-mcp-test-support/src/schema.rs:13-25` (`assert_closed_schemas`); the server already has the dev-dependency.
- Optional: `kask/mcp-servers/hkask-mcp-media/src/tool_behavior_tests.rs:8051-8083` `every_tool_schema_is_closed_at_every_level` is a generic recursive check that could live in `hkask-mcp-test-support`.

**Anchor.** Ousterhout pass-through/deletion test; Fowler Inline Function.

**Behavior preserved / changed.** Test-only; no production behavior.

**Falsifiers.** Tests fail to compile or the shared helper's assertion semantics differ (e.g., exception list handling).

**Expected observable improvement.** One helper per contract; approximately 14 lines removed, or ~47 if the recursive media check is promoted.

#### M5 — One pass-through wrapper and one stale wire doc (Low)

**Evidence (IS).**

- `kask/mcp-servers/hkask-mcp-corpus/src/text.rs:20-22` `strip_gutenberg_headers` only forwards to `hkask_memory::strip_gutenberg_headers`; the sole call site is `kask/mcp-servers/hkask-mcp-corpus/src/tools/document.rs:605-606`.
- `kask/crates/hkask-ipc-wire/src/kanban_wire.rs:5-9` claims the five status strings live in `crate::TaskStatus` re-exported from `crate::kanban_status`. Neither exists in `hkask-ipc-wire`; the actual type is `kask/crates/hkask-types/src/kanban_status.rs:14-20`, re-exported at `kask/crates/hkask-types/src/hkask_types.rs:72`.

**Anchor.** Ousterhout pass-through; pragmatic-semantics IS/OUGHT (the doc states a false IS).

**Behavior preserved / changed.** None.

**Falsifiers.** Build fails after the call-site change; a `TaskStatus` re-export is found in `hkask-ipc-wire` (it was not).

**Expected observable improvement.** Three lines removed; documentation matches the tree.

#### M6 — Scenarios server response typing, narrowed (Deferred / operator decision)

**Concurrency note.** The scenarios server, its `tool_behavior.rs`, `crates/scenarios_panel/src/scenarios_panel.rs`, and `kask/docs/reference/mcp-servers/scenarios.md` are being edited by a concurrent feature (`reviewed_marginals`). Do not start M6 until those edits land and the scope is re-baselined; the citations below are the pre-edit snapshot.

**Evidence (IS).**

- `kask/crates/hkask-ipc-wire/src/scenarios_wire.rs:12-16` contains only `SCENARIOS_SERVER` and `SCENARIOS_TOOL_NAMES`.
- `kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs:545-571` and `:648-692` build project list/get responses with `json!`.
- `crates/scenarios_panel/src/model.rs:30-108` declares `ProjectListResponse`, `ProjectSummary`, `ProjectDetail`, etc. These are **lossy, tolerant projections**, not duplicate full-response DTOs: they omit server fields (`count`, `provenance`, framing stakeholders/use-case/constraints) and flatten enums to `String` with `#[serde(default)]`.

**Anchor.** Ousterhout information hiding; `derived:change_amplification`.

**Behavior preserved / changed.** Server JSON shape unchanged; panel untouched. A single shared DTO cannot replace the panel projections without either dropping server fields or reintroducing projection structs, so the broad version is rejected.

**Falsifiers.** A DTO cannot represent every server field; a before/after JSON fixture differs; the panel would need to change.

**Expected observable improvement.** Server-side field-name/type safety and a documented contract. No panel deletion is claimed. Defer if the operator judges the benefit too small.

### 3.3 Adversarial challenge record

An independent examiner (`spawn_agent` session `db2ea65c-b632-4e4f-8d62-02c5126fc468`, read-only) challenged M1–M5 and the small duplicates. Verdicts and dispositions:

| Finding | Examiner verdict | Disposition in this plan |
|---|---|---|
| M1 | Confirmed; consolidation must make admission and provenance-lane isolation mandatory, not optional; preserve filter-after-limit and uncapped scan | Accepted. Target API makes `RowAdmission` and provenance-lane grouping explicit; stale spec updated |
| M2 | Confirmed, config-triggered; child allowlist also lacks the private override | Accepted; allowlist added to M2 scope |
| M3 | Confirmed with caveat: contextual checks remain; DTO must keep tolerant defaults | Accepted with caveats |
| M4 (kata/scenarios) | Confirmed, trivial | Accepted |
| Cosine (former M5a) | Confirmed with f32/f64 numerical caveat | **Removed from this plan:** R3 landed in `3d49a4b035` |
| Env parser (former M5d) | Rejected: local trims and a test pins `" 240 "` → 240; `parse_env_warn` does not trim | Rejected; recorded in §3.4 |
| Broad scenarios DTO (former M3) | Weakened: panel types are lossy projections | Narrowed to server-side-only M6; broad version rejected |

The examiner's evidence was spot-checked against the tree before filing (per `refactor-architecture` constraint). No examiner claim is treated as verified solely on its report.

### 3.4 Rejected candidates

| ID | Candidate | Why rejected |
|---|---|---|
| R-a | Replace curator `parse_env_u64`/`parse_u64_value` with `hkask_mcp_server::parse_env_warn` | Not equivalent: local trims (`distillation.rs:199-201`) and `distillation_config_parses_values_with_warn_on_malformed` pins `" 240 "` → 240 (`distillation.rs:3232-3235`); `parse_env_warn` does not trim (`credentials.rs:131-143`). Warning target/message also differ |
| R-b | Consolidate curator `levenshtein` and media `levenshtein_similarity` via `strsim` | Different contracts (raw char distance vs lowercased normalized similarity) and only two small callers; a shared primitive would be speculative abstraction. `strsim` is already a workspace dep (`Cargo.toml:1028`), so revisit if a third caller appears |
| R-c | Replace `dme-harness` f64 `cosine` with `hkask-types::similarity` | Single caller, f64 precision, and the shared kernel is f32-input/f64-accumulate; different contract. R2 has landed (`ac82b2000d`); excluded as completed concurrent work |
| R-d | One shared scenarios response DTO replacing panel projections | Panel types are intentionally lossy/tolerant; a full-response DTO cannot delete them without changing panel behavior |
| R-e | Deduplicate `transcript_export::EXPORT_FORMATS` and `hkask_media::wire::TRANSCRIPT_EXPORT_FORMATS` | Already pinned by a compile-time assertion (`transcript_export.rs:60-75`); no change amplification |
| R-f | Merge research `provider_http_client` with `hkask-inference`'s same-named helper | Intentional per-call-class semantics (30s web vs 120s embedding; Result vs panic), documented at `research/providers.rs:36-55` |
| R-g | Curator cosine consolidation | R3 landed in `3d49a4b035`; excluded as completed concurrent work |
| R-h | Nostr RequestGeneration / DME byte-hash forwarder | Landed in `c48624bdb4` and `ac82b2000d`; excluded as completed concurrent work |
| R-i | M6 scenarios server response typing | Deferred, not rejected on merit: the active scenarios feature is editing the target files and `scenarios_panel`; re-baseline after it lands |

---

## 4. T3/T5 — structural, cybernetic, and target module map

### 4.1 Seam diagnosis and feedback loops

| Seam | Regulator and signal | Diagnosis / variety |
|---|---|---|
| Editor `RealMemoryPort` ↔ `hkask-memory` ↔ curator MCP maintenance | Regulator: `MemoryStore` maintenance API. Signal: `PruneOutcome`/`DedupOutcome` counts (`scanned`, `deleted_count`, `excluded_private`) and `reg.consolidation` spans | **Broken closure today:** two regulators implement the same operations with different admission/provenance/scan variety. The curator's regulator has more response classes (public/private admission, provenance lanes, uncapped scan), so the shared regulator is bypassed. M1 moves that variety into one regulator |
| Editor private store ↔ curator child private store | Regulator: path resolver. Signal: the DB file actually opened; `reg.storage.open.<role>` spans | **Divergent sense inputs:** two resolvers and a missing env allowlist entry. M2 makes one resolver and one forwarded override |
| Media server listing → `media_panel` projection | Regulator: shared wire DTO + serde. Signal: compile/test failure when the response shape changes | **Long delay today:** ad-hoc JSON + manual `Value` parsing fails at runtime, not compile time. M3 shortens the loop to a type error |
| MCP tool schemas → `hkask-mcp-test-support` pins | Regulator: shared schema assertions. Signal: test failure on schema drift | **Attenuated variety:** duplicate local checks mean a fix to the shared helper does not propagate. M4 restores one regulator |
| Scenarios server → panel projections | Regulator: tolerant `#[serde(default)]` projections. Signal: panel tests / runtime parse | **Intentionally decoupled:** the panel is a lossy projection, not a duplicate. M6 only types the server side; no loop change claimed |

**VSM (bounded, not a viability verdict):** S1 = the maintenance/wire operations above; S2 = `hkask-ipc-wire`, `hkask-mcp-test-support`, `hkask-mcp-server`; S3 = `call_admits`, `AUTO_PRUNABLE_ENTITY_PREFIXES`, tool-boundary refusals; S4 = tests, clippy, `tool_surface_pin!`, and this plan's drift checks; S5 = the operator, Magna Carta P1–P4/P1–P12, and the no-backward-compatibility ruling. The algedonic channel is the operator decision points in §8. No PC-1 gate was run; no disturbance window was sampled, so no `viable` claim is made.

**Patterns lens:** refused. None of the eight dynamical patterns has a discriminating signature in static module structure. Repeated polling is not Kuramoto synchronization without coupled oscillators and phase-lock evidence; no tier is assigned.

### 4.2 Target module map and exact edit boundary

#### M1 — `hkask-memory` maintenance kernel

**New/changed surface (library target; private fields, one error/config style):**

- `RowAdmission` enum: `All` and `PublicOnly` (excludes `PrivateInference`), with `admits(&HMem) -> bool`.
- `MaintenanceScope` struct: `prefixes: Option<Vec<String>>`, `max_age_days: i64`, `spare_recalled_within_days: Option<i64>`, `limit: Option<usize>` (`None` = uncapped scan; `Some(n)` = newest-n raw rows before admission, the curator's dedup ordering), `admission: RowAdmission`.
- `MemoryStore::scan_hmems_by_prefix_uncapped(prefix)` — moved from curator `backfill.rs`.
- `MemoryStore::prune_by_age_in_scope(&MaintenanceScope) -> PruneOutcome`.
- `MemoryStore::dedup_by_normalized_value_in_scope(&MaintenanceScope) -> DedupOutcome`, grouping by `(entity, attribute, normalized_value, inference_provenance)` (canonical provenance-lane semantics).
- Add `excluded_private: usize` to `PruneOutcome` and `DedupOutcome` (default 0 for `RowAdmission::All`), replacing the curator's tuple returns.
- Reuse `prune_cutoffs` and `prune_candidates` internally.

**Deleted:** `MemoryStore::prune_by_age`, `prune_by_age_in_prefixes`, old `dedup_by_normalized_value`; curator `normalize_dedup_value`, `prune_admitted_by_age`, `dedup_admitted_by_normalized_value`, `scan_hmems_by_prefix_uncapped`.

**Callers after migration:**

- `hkask-mcp-curator`: builds a `MaintenanceScope` from the request and `call_admits` (`PublicOnly` for public calls, `All` for private calls), calls the two `MemoryStore` methods, and returns the outcome. `backfill.rs` calls `scan_hmems_by_prefix_uncapped` on the store.
- `kask_bridge/src/memory.rs:483`: `fire_private_forgetting_pass` calls `prune_by_age_in_scope` with `RowAdmission::All` and the turn prefix.
- `kask/docs/architecture/memory-system-specification.md`: prune/dedup sections updated to admission + provenance-lane + uncapped-scan semantics.

**Reuse/composition points:** `hkask-storage` query primitives; `hkask-types::InferenceProvenance`; existing `PruneOutcome`/`DedupOutcome`; curator `call_admits`; bridge private forgetting.

#### M2 — `hkask-memory` curator paths + child/env wiring

- Add `resolve_curator_private_db_path_for(public_db_path: &str) -> String` (or a `CuratorPaths::resolve()` pair) in `hkask-memory/src/curator_store.rs`. Semantics are an operator decision (§8):
  - **Option A (recommended):** `HKASK_CURATOR_PRIVATE_DB` if set; otherwise the default `agents/curator/curator-private.db`, independent of `HKASK_CURATOR_DB`.
  - **Option B:** `HKASK_CURATOR_PRIVATE_DB` if set; otherwise sibling of the resolved public path (preserves current child behavior, changes editor behavior under `HKASK_CURATOR_DB`).
- `hkask-mcp-curator/src/db.rs`: use the shared resolver; delete `sibling_private_db_path`.
- `kask_bridge/src/mcp_servers/catalog.rs`: add `HKASK_CURATOR_PRIVATE_DB` to the curator `config_env` allowlist; `emit_operator_override_env` then forwards it.
- `kask_bridge/src/mcp_servers/tests.rs`: extend the existing `HKASK_CURATOR_DB` passthrough test to the private override.
- `hkask-memory` tests: resolver matrix for default/public-only/private-only/both overrides.

**Deleted:** `sibling_private_db_path` and the implicit public→private path coupling (Option A) or the editor/child disagreement (Option B).

#### M3 — `hkask-media::wire` listing contract

- Add `GalleryAssetWireRow` (`index`, `id`, `missing`, `metadata_stale`, `path`, `media_type`, `width`, `height`, `format`, `added_at`, with tolerant defaults where the current panel fixtures omit fields) and `GalleryListAssetsResponse` (`gallery_id`, `total`, `offset`, `limit`, `assets`).
- `hkask-mcp-media/src/tools/gallery.rs`: construct the typed response; delete the `json!` object construction.
- `media_panel/src/media_viewer/wire.rs`: deserialize `GalleryListAssetsResponse`; keep offset/limit/index/non-empty checks; delete manual field extraction in `merge_gallery_records` for listing rows. `GalleryListing` may remain as a view model if it still earns its keep.

**Deleted:** ad-hoc listing JSON and the manual row extraction it forced.

#### M4 — `hkask-mcp-test-support` as the single test-helper home

- `hkask-mcp-kata-kanban/src/test_support.rs`: delete local `parse_envelope`; import `hkask_mcp_test_support::parse_envelope`.
- `hkask-mcp-scenarios/tests/review_pins.rs`: replace the local closed-schema loop with `hkask_mcp_test_support::schema::assert_closed_schemas(&tools, &[])`.
- Optional: move media's recursive `open_objects` check into `hkask-mcp-test-support/src/schema.rs` as `assert_closed_schemas_at_every_level(&tools)` and delete the local copy.

**Deleted:** duplicate helpers; no production surface.

#### M5 — pass-through and doc corrections

- `hkask-mcp-corpus/src/tools/document.rs:606`: call `hkask_memory::strip_gutenberg_headers` directly; delete `text.rs:20-22` wrapper.
- `hkask-ipc-wire/src/kanban_wire.rs:5-9`: correct the `TaskStatus` reference to `hkask_types::TaskStatus` (`hkask-types/src/kanban_status.rs`).

#### M6 — deferred scenarios server DTOs

- Add `ProjectSummaryWire`, `ProjectListResponseWire`, `ProjectDetailWire`, and nested tree/forecast/calibration wire types to `hkask-ipc-wire/src/scenarios_wire.rs`; use them in `hkask_mcp_scenarios.rs` list/get serialization.
- `scenarios_panel` is unchanged; its projections remain the tolerant UI contract.

**Deleted:** the corresponding `json!` construction blocks. No panel deletion is claimed.

---

## 5. T6 — phased migration, validation, and rollback

**Discipline for every phase:** one domain per commit; structure-only commits keep surviving tests green with assertions unchanged; behavior changes (M2, and any ratified semantic change) go in separate commits; no mixed commits (`RA-CS-1`). A test that pins a deleted API is removed with that API, and new tests for the replacement API are added in the same phase; no surviving test is rewritten to make a structure commit pass. Use pathspec commits only; never bare stash/restore/reset, never mutating `cargo fmt --all`. Re-check `git status` and re-run the scoped baseline before starting. If a new caller appears outside the named edit boundary, stop and re-plan rather than expanding silently.

All commands below are **not run** in this session.

| Phase | Steps and stop condition | Validation (canonical or scoped canonical) | Rollback |
|---|---|---|---|
| **0. Safety net** | For M1, add characterization tests in `hkask-memory` that pin the curator's current semantics: admission filtering, provenance-lane dedup, uncapped scan, filter-after-limit. For M2, pin resolver outputs under the env matrix. For M3, pin the current `gallery_list_assets` JSON fixture. Mutation-check each pin (one mutation per behavior, revert immediately). **Stop:** every change point has a killed mutant and production code is unchanged |
| | `bash kask/scripts/test -p hkask-memory -p hkask-mcp-curator -p kask_bridge -p hkask-mcp-media -p media_panel` | R0: revert only the owned characterization tests; production untouched |
| **1. M1 structure** | 1a. Add `RowAdmission`, `MaintenanceScope`, `scan_hmems_by_prefix_uncapped`, and the two `*_in_scope` methods to `hkask-memory`; keep old methods. 1b. Reimplement curator prune/dedup/backfill as thin delegates; delete `normalize_dedup_value` and local `scan_hmems_by_prefix_uncapped`. 1c. Migrate `kask_bridge` private forgetting. 1d. Delete old `prune_by_age`, `prune_by_age_in_prefixes`, old `dedup_by_normalized_value`, and their stale tests; update the spec. **Stop:** one maintenance kernel, curator and bridge tests green, no old callers |
| | `bash kask/scripts/test -p hkask-memory -p hkask-mcp-curator -p kask_bridge`; `cargo clippy --locked -p hkask-memory -p hkask-mcp-curator -p kask_bridge`; `cargo fmt --all -- --check` | R1a: revert 1d (restore old methods) while keeping the new API; R1b: revert 1b/1c to the last green delegate state |
| **2. M2 behavior** | 2a. Add the shared resolver and its matrix tests. 2b. Switch `CuratorDb::from_context` to it; delete `sibling_private_db_path`. 2c. Add `HKASK_CURATOR_PRIVATE_DB` to the curator allowlist and extend the env passthrough test. **Stop:** resolver matrix and governed env test pass; default paths unchanged |
| | `bash kask/scripts/test -p hkask-memory -p hkask-mcp-curator -p kask_bridge`; `cargo clippy --locked -p hkask-memory -p hkask-mcp-curator -p kask_bridge` | R2: revert 2b/2c; the old sibling behavior returns. This is a behavior commit and must not be squashed into M1 |
| **3. M3 structure** | 3a. Add the listing DTOs with tolerant defaults and a server JSON-shape pin. 3b. Serialize the typed response in `gallery_list_assets`. 3c. Deserialize in `media_panel`, keep contextual checks, delete manual extraction. **Stop:** JSON fixture unchanged, panel tests green, manual extraction gone |
| | `bash kask/scripts/test -p hkask-mcp-media -p media_panel -p hkask-media`; `cargo clippy --locked -p hkask-mcp-media -p media_panel -p hkask-media` | R3: revert 3c (restore manual parser) while keeping the DTO; then revert 3b/3a if needed |
| **4. M4/M5 structure** | 4a. Replace kata `parse_envelope` and scenarios closed-schema loop; optionally promote media's recursive check. 4b. Delete the corpus wrapper and fix the `kanban_wire` doc. **Stop:** no local duplicates, tests green |
| | `bash kask/scripts/test -p hkask-mcp-kata-kanban -p hkask-mcp-scenarios -p hkask-mcp-corpus -p hkask-mcp-test-support`; `cargo clippy --locked -p hkask-mcp-kata-kanban -p hkask-mcp-scenarios -p hkask-mcp-corpus -p hkask-mcp-test-support` | R4: revert the helper moves; they are independent of M1–M3 |
| **5. M6 optional structure (deferred)** | Do not start while the scenarios files are dirty. After they land: 5a. Add scenarios response DTOs and a server serialization pin. 5b. Replace the `json!` blocks. **Stop:** server JSON fixture unchanged; panel untouched and green |
| | `bash kask/scripts/test -p hkask-mcp-scenarios -p scenarios_panel`; `cargo clippy --locked -p hkask-mcp-scenarios -p scenarios_panel` | R5: revert 5b/5a; no panel rollback needed |
| **6. Closeout** | Full scoped validation, removal-ledger reconciliation against `git diff --numstat`, docs updated. **Stop:** acceptance checklist in §9 passes item by item |
| | `bash kask/scripts/test` (full kask set); `bash kask/scripts/check-clippy.sh`; `./script/clippy -p media_panel -p scenarios_panel -p nostr_panel -p kanban_panel`; `cargo fmt --all -- --check` | R6: stop at the last green phase; do not debug a red full-suite run into a mixed commit |

**Bounds:** at most two re-verifications per domain after identifying a cause; a third failure stops with its evidence. A red test between commits means revert to the last green commit, not debug forward.

---

## 6. Test and harness recomposition

| Change | Stale tests to delete or rewrite | New seam tests / harness changes |
|---|---|---|
| **M1** | Rewrite `hkask-memory/src/memory_store.rs` tests that pin the old 3-tuple/no-admission API: `prune_by_age_deletes_old_h_mems` (2296), `prune_by_age_in_prefixes_spares_knowledge_rows` (2337), `prune_by_age_in_prefixes_filters_before_the_limit` (2403), `prune_by_age_sares_recalled_within_grace_window` (2443), `prune_by_age_cleans_references_of_emptied_entities` (2892), `dedup_by_normalized_value_deletes_near_duplicates` (2492), `dedup_skips_turn_storage` (2538), `dedup_keeps_highest_confidence` (2555), `dedup_removes_the_deleted_rows_passage_embedding_under_a_live_entity` (2806), and the `normalize_value_*` tests (2605, 2616). Preserve the valid expectations: turn-storage exclusion, highest-confidence retention, embedding cleanup, prefix-before-limit, and knowledge-row protection | Keep `public_prune_dedup_and_reg_query_enforce_provenance_isolation` (`hkask-mcp-curator/tests/tool_behavior.rs:5859`) unchanged as the security seam. Add a >100k-row/limit-ordering characterization and an admission-before-limit test. Update `kask_bridge/src/memory/tests.rs` private-forgetting coverage to the new API |
| **M2** | None identified | Add resolver matrix tests in `hkask-memory`; extend `kask_bridge/src/mcp_servers/tests.rs` env passthrough to `HKASK_CURATOR_PRIVATE_DB`; add a `CuratorDb::from_context` path test if a seam exists without live credentials |
| **M3** | Update panel parser tests only where they construct raw listing JSON; keep all contextual-validation cases | Add a server-side `gallery_list_assets` JSON-shape pin (literal fixture, not a second call to the production serializer as oracle). Keep `media_viewer/tests.rs:573-583` tolerant-row fixtures |
| **M4** | None; imports only | Existing kata/scenarios tests remain the seam. If promoted, `assert_closed_schemas_at_every_level` gets one direct test in `hkask-mcp-test-support` |
| **M5** | None | Existing corpus tests cover the call site |
| **M6** | None | Add a server DTO serialization pin; panel tests unchanged |

**Harness rule:** no new test-support crate and no new mock. Tests use the real `Parameters<T>` tool seam and in-memory stores. Expected values come from literals/spec, never from re-running the implementation's own formula.

---

## 7. Removal ledger and net-lines estimate

Estimates are planning ranges, not measured diffs. Moves count as delete + add. Recompute from `git diff --numstat` before claiming savings.

| Change | Production add / delete | Test add / delete | Net estimate | What is retired |
|---|---:|---:|---:|---|
| **M1** curator | ~30 / ~210 | — | **−180** | `normalize_dedup_value`, `prune_admitted_by_age`, `dedup_admitted_by_normalized_value`, `scan_hmems_by_prefix_uncapped` |
| **M1** memory kernel | ~120–160 / ~140 | ~200 / ~250 | **−20 to +20 production; ~−50 tests** | Old `prune_by_age`, `prune_by_age_in_prefixes`, 3-tuple `dedup_by_normalized_value`; stale tests rewritten |
| **M2** private path | ~25 / ~11 | ~40 / 0 | **+14 production; +40 tests** | `sibling_private_db_path`; implicit path coupling. Behavior fix, not line-driven |
| **M3** media listing | ~45 / ~85–105 | ~20 / 0 | **−40 to −60 production; +20 tests** | Ad-hoc listing JSON and manual row extraction |
| **M4** test helpers | 0 / ~14 (or ~47 with recursive promotion) | ~10 / 0 | **−14 to −47** | Duplicate `parse_envelope`, closed-schema loop, optional media recursive check |
| **M5** wrapper/doc | 0 / ~3 | 0 / 0 | **−3** | Corpus pass-through wrapper; false doc claim |
| **M6** deferred scenarios | ~50 / ~50 | ~20 / 0 | **~0 production; +20 tests** | Ad-hoc server `json!` blocks only |
| **Total (M1–M5)** | | | **≈ −240 to −260 production; ≈ +20 tests** | No add-only proposal; every addition replaces or deletes |

If M6 is deferred, subtract its row. If the M1 estimates prove wrong, re-rank before proceeding; an unverified saving is not an acceptance result.

### 7.1 Measured actuals at closeout (2026-12-10)

Recomputed from `git show --numstat` for the execution commits; these are
whole-commit counts (production, tests, docs/spec), not the planning
production/test split. The estimates above were optimistic.

| Change | Commit(s) | Insertions | Deletions | Net |
|---|---|---:|---:|---:|
| **M1** maintenance kernel + consolidation | `6ae1810e61`, `044c438ba1` | 1,038 | 660 | **+378** |
| **M2** private curator path | `34253084ab` | 96 | 9 | **+87** |
| **M3** media listing DTO | `0911bce346` | 168 | 111 | **+57** |
| **M4/M5** helpers + wrapper/doc, including scenarios follow-up | `3e5f204c85`, `356fdc9607` | 91 | 50 | **+41** |
| **M1–M5 total** | | **1,393** | **830** | **+563** |
| **M6** scenarios response typing | `78aae208d1` | 784 | 113 | **+671** |
| Experimentation allowlist correction | `a9ebf344d4` | 9 | 1 | **+8** |

M1 is the material variance: the new maintenance kernel and its
characterization tests were additive before the old API and stale tests
came out, and the consolidation commit also carries the spec/doc updates.
M6 adds a literal seam pin (431 test lines) and the shared wire DTOs (147
lines); the server file itself nets +93 lines. No net-line saving is
claimed for M6 — its benefit is compile-time contract checking, and the
plan's falsifier (panel change required) did not fire.

---

## 8. Operator decision points

1. **Plan path and concurrency.** Accept Plan B at `refactor-architecture-plan-2026-12-10-b.md`, or name a merge target with the concurrent plan. R1/R2/R3 have landed (`c48624bdb4`, `ac82b2000d`, `3d49a4b035`) and are excluded as completed work. Confirm the active scenarios feature remains out of scope until it lands.
2. **M1 canonical dedup semantics.** Ratify provenance-lane grouping `(entity, attribute, normalized_value, inference_provenance)` as canonical and update `memory-system-specification.md` (recommended; required by `public_prune_dedup_and_reg_query_enforce_provenance_isolation`). The alternative—3-tuple grouping—would let a high-confidence private row delete a lower-confidence public row in a private call, which the existing test forbids.
3. **M1 deletion authority.** Confirm deletion of the unused `MemoryStore::prune_by_age` and 3-tuple `dedup_by_normalized_value` and their tests under the no-backward-compatibility ruling. `prune_by_age_in_prefixes` is deleted only after the bridge private-forgetting call migrates.
4. **M2 override semantics.** Choose **Option A** (independent `HKASK_CURATOR_PRIVATE_DB`; recommended, matches the documented contract) or **Option B** (private path follows the public path's parent unless explicitly overridden; preserves current child behavior but changes editor behavior under `HKASK_CURATOR_DB`). Tests must use the chosen semantics for isolation.
5. **M3 tolerance.** Confirm that the listing DTO may use `#[serde(default)]` for fields the panel's existing fixtures omit, and that contextual validation stays in the panel.
6. **M4 recursive promotion.** Decide whether promoting media's recursive schema check is worth touching a large test file, or whether the two exact duplicates are enough.
7. **M6 proceed/defer.** Decide whether server-side scenarios typing is worth a phase after the concurrent scenarios feature lands, or whether it belongs in the backlog. Do not start it against the dirty server, panel, or reference-doc files.
8. **Vocabulary.** `code reuse` and `adapter pattern` resolve only to `core:5w1h_core`. Rule on whether to leave them coarse (this plan does) or record published definitions in the derived registry. No private definition is assigned.

---

## 9. T7 — verification log and acceptance checklist

### 9.1 Run in this session

| Check | Command / oracle | Result |
|---|---|---|
| Workspace membership | `grep -n` over root `Cargo.toml`; `ls -d` over the three scope roots | 27 + 11 + 16 = 54; three nested interop members classified |
| LOC/test census | `find … -name '*.rs' | xargs cat | wc -l`; `grep -rhE '#\[([a-zA-Z_]+::)*test\]|#\[rstest\]'` | Counts in §2; lexical proxy, not runnable-test discovery |
| Format gate | `cargo fmt --all -- --check` | rc 0 |
| Library test baseline | `bash kask/scripts/test -p hkask-types -p hkask-memory -p hkask-mcp-curator -p hkask-mcp-scenarios` | 581 run, 581 passed, 2 skipped, rc 0 |
| Library clippy baseline | `cargo clippy --locked -p hkask-types -p hkask-memory -p hkask-mcp-curator -p hkask-mcp-scenarios` | rc 0 |
| Media/kata/corpus/panel test baseline | `bash kask/scripts/test -p hkask-mcp-media -p hkask-mcp-kata-kanban -p hkask-mcp-corpus -p media_panel -p scenarios_panel` | 1,143 run, 1,143 passed, 2 skipped, rc 0 |
| Media/kata/corpus/panel clippy baseline | `cargo clippy --locked -p hkask-mcp-media -p hkask-mcp-kata-kanban -p hkask-mcp-corpus -p media_panel -p scenarios_panel` | rc 0 |
| Duplicate/identity checks | `diff` of extracted `normalize_value` vs `normalize_dedup_value`; `grep` for production callers of `prune_by_age*`/`dedup_by_normalized_value`; `git --no-pager log`/`git diff HEAD` on concurrent files | Bodies identical modulo name/comment; no production callers for the two old methods; R1/R2/R3 commits and the active scenarios `reviewed_marginals` feature confirmed |
| Ontology anchors | `onto_anchor` for `code reuse`, `refactoring`, `change amplification`, `feedback loop`, `deep module`, `deletion test`, `strangler fig`, `adapter pattern` | Results in §3.1 and Appendix A |
| Reference carriers | `curator_federated_search` for Fowler, Ousterhout, GoF, Rust Design Patterns | Carriers cited in §3.1; `:554` not independently retrieved |
| Deterministic lens gates | `lisp_eval` LOG-1 and DM-1 | LOG-1 `true` for the claim labels; DM-1 `EXTRACT` for shared kernels, `DELETE` for pass-through duplicates, `DEEPEN` for wire projections |
| Adversarial challenge | Independent read-only examiner session `db2ea65c-b632-4e4f-8d62-02c5126fc468` | Verdicts in §3.3; evidence spot-checked before filing |

Baseline logs: `/tmp/kask-baseline-2026-12-10.log`, `/tmp/kask-clippy-baseline-2026-12-10.log`, `/tmp/kask-baseline-gpui-2026-12-10.log`, `/tmp/kask-clippy-gpui-2026-12-10.log`.

### 9.2 Not run (proposed follow-on checks)

Every command in §5, full `bash kask/scripts/test`, full `bash kask/scripts/check-clippy.sh`, `./script/clippy`, benchmarks, rust-analyzer/code actions, mutation checks, live MCP probes, and any experiment/efficacy comparison. No green/red claim is made for them.

Execution-session follow-on results are recorded in §10; the list above is
the plan-authoring session's not-run set, preserved for provenance.

### 9.3 Acceptance checklist

| Criterion | Status |
|---|---|
| Design/refactor findings cite `file:line` and a reference-model or pattern anchor; empirical findings cite path + inspection oracle | **Pass as plan** — §§2–3 |
| Every proposed refactor states preserved/changed behavior, falsifier, and canonical validation command labeled not-run | **Pass as plan** — §§3, 5 |
| Every change names what it replaces/deletes; removal ledger and net-lines estimate present; no add-only proposal | **Pass as plan** — §§4, 7 |
| Test evolution explicit per change; stale tests named; no test pins an anachronistic requirement | **Pass as plan** — §6; M1 rewrites the stale 3-tuple tests and updates the stale spec |
| Scope coverage: all three classes inventoried with counts; exclusions named | **Pass** — §2 |
| Each phase has a stop condition; no unbounded loops | **Pass as plan** — §5 |
| Honesty: no claim a check ran unless this session ran it | **Pass** — §9.1 vs §9.2 |
| Shared-tree discipline for follow-on execution | **Pass as plan** — pathspec commits, no mutating `fmt --all`, no bare stash/restore/reset, concurrent files excluded |

**Overall:** bounded ranked backlog, not a claim of exhaustive internal-seam coverage. Untraversed internals (storage migrations, Lisp evaluator internals, keystore recovery, corpus bundle processing, media codec/renderer internals, provider selection, signing/payment custody, rubric execution, interop) are named exclusions, not cleared surfaces. Stop until the operator selects a slice and rules on §8.

---

## 10. Execution closeout (2026-12-10)

### 10.1 Commits

| Change | Commit | Note |
|---|---|---|
| Plan B | `7e433e66ba` | Plan document only |
| M3 media listing DTO | `0911bce346` | |
| M2 private curator path | `34253084ab` | Behavior fix; separate from M1 as required |
| M4/M5 cleanups | `3e5f204c85` | |
| M1a maintenance kernel | `6ae1810e61` | Additive characterization/kernel phase |
| M1b–d consolidation | `044c438ba1` | Old prune/dedup APIs and stale tests removed; spec/docs updated |
| M4 scenarios/helper follow-up | `356fdc9607` | |
| M6 scenarios response typing | `78aae208d1` | Structure-only; `scenarios_panel` untouched |
| Experimentation allowlist correction | `a9ebf344d4` | Separate from M6 as required |

### 10.2 Run in this execution session

| Check | Command / oracle | Result |
|---|---|---|
| M6 characterization pin, before refactor | `bash kask/scripts/test -p hkask-mcp-scenarios -- project_list_and_get_match_the_literal_wire_shape` | 1 passed against the old `json!` construction |
| M6 characterization pin, after refactor | Same command | 1 passed against the typed DTOs; the literal key sets and values are the oracle, not the serializer |
| M6 canonical tests | `bash kask/scripts/test -p hkask-mcp-scenarios -p scenarios_panel` | 151 run, 151 passed, 0 skipped, rc 0 |
| M6 clippy | `cargo clippy --locked -p hkask-ipc-wire -p hkask-mcp-scenarios -p scenarios_panel` | rc 0 |
| Experimentation allowlist pin | `bash kask/scripts/test -p kask_bridge -- all_mcp_servers_allowlists_match_source_env_reads` | 1 passed after adding `HKASK_INFERENCE_SOCKET` to `config_env` |
| Full `kask_bridge` tests, first run | `bash kask/scripts/test -p kask_bridge` | 429 run, 428 passed, 1 failed: `experimentation_registration_entry_is_pinned` is an exact-allowlist pin and needed the same new entry |
| Full `kask_bridge` tests, after updating the pin | Same command | 429 run, 429 passed, 0 skipped, rc 0 |
| `kask_bridge` clippy | `cargo clippy --locked -p kask_bridge` | rc 0 |
| Format gate (both changes) | `cargo fmt --all -- --check` | rc 0 |

Prior-session results reported at handoff, not re-run here: memory/curator
344 passed / 2 skipped; scenarios/test-support 138 passed; scoped clippy and
fmt; full M1 scoped run 772 passed / 1 failed / 2 skipped, where the one
failure was the experimentation allowlist pin now corrected by
`a9ebf344d4`. The full M1 scoped suite was not re-run, so no claim is made
that its total is now green.

### 10.3 Not run in this execution session

Full `bash kask/scripts/test`, `bash kask/scripts/check-clippy.sh`,
`./script/clippy`, benchmarks, mutation checks, live MCP probes, and any
experiment/efficacy comparison. No claim is made for them. The allowlist
fix was validated at the `kask_bridge` seam only; child-process launch under
the governed env was not exercised.

This section records the execution session's limits. §10.4 records the later
independent closeout run that closed the full-test, full-clippy, panel-clippy,
and format gaps.

### 10.4 Independent closeout validation and Plan A dispositions

**Authority.** The operator accepted the review's recommendations on
2026-12-10: this plan is canonical; the independent full-validation results
below belong in its closeout; and the dispositions below govern the remaining
Plan A items. No source, test, or config edit was made by the review itself.

**Validation run in the review session.** HEAD at the end of the run was
`e9f0191471`; the only commit that landed during the run was a docs-only
citation re-anchor, so the tested code is the current code. The working tree
was clean at check time.

| Check | Result |
|---|---|
| `bash kask/scripts/test` | 4,210 run: 4,210 passed (1 leaky), 5 skipped; nextest run `43dd8119-723a-42d8-bf1c-4821e5449060` |
| `bash kask/scripts/check-clippy.sh` | OK: workspace lint profile held over 11 MCP servers, `hkask-*`, `kask_bridge`, `dme-harness`, and `wa-read` |
| `./script/clippy -p media_panel -p scenarios_panel -p nostr_panel -p kanban_panel` | OK; `cargo machete` found no unused dependencies and `check-unused-deps.sh` passed over 49 kask crates |
| `cargo fmt --all -- --check` | rc 0 |
| `curator_ping` (after the operator rebuilt/restarted) | `status: ok`; Regulation store open, memory open and readable |
| `curator_status` (same runtime) | Regulation enabled; 0 new alerts; 0 critical alerts; loop `homeostatic`; editor memory store `ok`; 12 review cards not Done. Overall `partial`: `tool_reliability` and `context_server_health` have no data. Store readiness does not prove that every rebuilt M1–M6 path has executed. |

Benchmarks, mutation checks, live MCP probes of the refactored paths, and any
experiment/efficacy comparison remain **not run**. The governed child-process
launch path was not separately exercised.

**Phase 6 closeout:** complete for the canonical test, clippy, and format gates.
The removal ledger is reconciled in §7.1; no net-line saving is claimed. No
M1–M6 implementation work remains.

**Plan A dispositions (`refactor-architecture-plan-2026-12-10.md`):**

| Plan A item | Disposition |
|---|---|
| R1 — Nostr `RequestGeneration` | Accepted complete in `c48624bdb4`; no further work. |
| R2 — DME byte-hash forwarder | Accepted complete in `ac82b2000d`; no further work. |
| R3 — Curator condensation cosine | **Held.** `3d49a4b035` is characterization only; the local f32 implementation remains at `kask/mcp-servers/hkask-mcp-curator/src/condensation.rs:380`. Any f64 consolidation is a separate behavior change requiring an operator ruling on threshold and non-finite semantics. |
| R4 — Kanban fixture projection | **Accepted as landed** in `59497e25ed`; Hold B is released by the operator's acceptance. No further work. |
| P1 — media/scenarios performance backlog | **Unstarted.** `839c9d83dd` touched the scenarios benchmark and `hkask-graph-widget` but is not a P1 measurement result and supports no efficacy claim. Before optimization, select one workload and run `experimental-design` + `hypothesis-testing` through the experimentation MCP with a sealed comparison. |

Post-closeout work in wa-read/WhatsApp, thematic-analysis ontology, scenarios
benchmarking, and citation maintenance is outside this plan's write set and is
not admitted as additional refactoring scope by this closeout. Further
implementation requires a new operator-selected slice; R3 and P1 remain gated
as stated above.

---

## Appendix A — Lens outputs

### A.1 `deep-module` deletion tests (DM-1 via `lisp_eval`)

| Module / candidate | `complexity_reappears` | `behavior_lost` | Verdict |
|---|---|---|---|
| `hkask-memory` maintenance kernel | true | true | **EXTRACT** — admission/provenance/scan complexity would reappear in callers |
| `hkask-mcp-server` | true | true | **EXTRACT** — bootstrap/security/tool execution would reappear in 11 servers |
| `hkask-mcp` | true | true | **EXTRACT** — editor runtime would move into `zed` |
| `hkask-ipc-wire` | true | true | **EXTRACT** — wire edits would invalidate 20+ core crates |
| `hkask-tool-invoker` | true | true | **EXTRACT** — panels would depend on the heavy runtime or duplicate dispatch |
| `hkask-panel-ui` | true | true | **EXTRACT** — five panels would reimplement chrome/generation |
| `hkask-viz-core` | true | true | **EXTRACT** — D18 composition would move into `agent_ui`/`zed` |
| `hkask-steer-core` | true | true | **EXTRACT** — zed-free prompt verification would be lost |
| `hkask-media` | true | true | **EXTRACT** — transcript algebra would scatter across server/panel |
| `hkask-forecast` | true | true | **EXTRACT** — math would duplicate across scenarios server and graph widget |
| `kask_bridge` | true | true | **EXTRACT** — D8 requires the seam |
| Curator `normalize_dedup_value`, `prune_admitted_by_age`, `dedup_admitted_by_normalized_value`, `scan_hmems_by_prefix_uncapped` | true | true | **EXTRACT** into `hkask-memory` with admission/provenance variety preserved |
| Curator local `cosine` | false | false | **DELETE** in principle; R3 landed (`3d49a4b035`) and is excluded |
| Kata local `parse_envelope`; scenarios local closed-schema loop | false | false | **DELETE** — use `hkask-mcp-test-support` |
| Corpus `strip_gutenberg_headers` wrapper | false | false | **DELETE** — call `hkask_memory` directly |
| `scenarios_panel` response projections | true | false | **DEEPEN** only at the server boundary (M6); the projections themselves stay |
| `media_panel` listing parser | true | false | **DEEPEN** into a typed wire response while retaining contextual checks |

No numerical depth score or converged interface is claimed; the table is the qualitative deletion test backed by the DM-1 gate.

### A.2 `logic` routing and LOG-1

- Exact duplicate bodies and caller counts → **deductive**, `certain` relative to the inspected tree (LOG-1 passed).
- Private-path divergence → **deductive**, `certain` relative to the two code paths; the operational frequency of non-default overrides is **inductive**, `probable`, and is labeled config-triggered rather than a default-install failure.
- Change-amplification and maintenance-risk claims → **inductive**, `probable`.
- "Best consolidation target" judgments → **abductive**, `plausible`.
- No description-logic subsumption or categorical proof is claimed. LOG-1 was run with claims `[["deductive","certain"],["deductive","certain"],["inductive","probable"],["abductive","plausible"],["inductive","probable"]]` → `true`.

### A.3 `falsifiability` and `grill-me`

Each surviving candidate has a concrete falsifying observation in §3.2. The independent examiner's verdicts and this plan's dispositions are in §3.3. Rejected candidates record why. No claim is labeled "proven"; survivors are corroborated by source inspection and the baseline runs only.

### A.4 `pragmatic-semantics`

| Statement | Mode | Force / provenance |
|---|---|---|
| "`normalize_value` and `normalize_dedup_value` are identical" | IS, declarative | Evidence; implementation, verified by extraction/diff |
| "The shared 3-tuple methods have no production callers" | IS, declarative | Evidence; implementation, verified by grep |
| "The child ignores `HKASK_CURATOR_PRIVATE_DB`" | IS, declarative | Evidence; implementation |
| "Consolidating will reduce change amplification" | IS, probabilistic | Hypothesis; inference, not measured |
| "Provenance-lane grouping must be canonical" | OUGHT, subjunctive | Guardrail pending operator ruling; grounded in the S044-F03 test |
| "Do not overwrite the concurrent plan" | OUGHT, declarative | Prohibition; shared-tree discipline |

`code reuse` and `adapter pattern` remain coarse (`core:5w1h_core`); no private definition is assigned. `refactoring`, `change amplification`, `feedback loop`, `deep module`, `deletion test`, and `strangler fig` resolve to the derived rung with the authorities cited in §3.1.

### A.5 `pragmatic-cybernetics`

Loop/variety analysis is in §4.1. The key Ashby point: the curator's maintenance regulator has more response variety (admission × provenance lane × scan bound) than the shared regulator, so callers route around the shared one. M1 moves that variety into the shared regulator rather than adding another wrapper. No PC-1 gate was run; no `viable` verdict is asserted.

### A.6 `coding-guidelines` and `idiomatic-rust`

- **Think before coding:** the concurrent-work boundary and operator decisions are explicit; no silent selection among override semantics.
- **Simplicity first:** no new service layer, trait hierarchy, macro, or generic "maintenance framework"; one enum, one scope struct, two methods.
- **Surgical changes:** each phase names its exact files and stops on a newly discovered caller.
- **Goal-driven execution:** every phase has a falsifier and a canonical validation command.
- **Type-driven Rust:** `RowAdmission` and `MaintenanceScope` make invalid maintenance calls unrepresentable; wire DTOs replace `Value` extraction; library targets (`hkask-memory`, `hkask-media`, `hkask-ipc-wire`) keep fields private and use the existing error/config style; application targets (MCP servers, panels) stay concrete.
- **Oracles:** clippy and rust-analyzer are the extrinsic oracles for the follow-on work. Clippy baselines ran in this session; rust-analyzer/code actions did not. No IR-1/IR-2 convergence is claimed.

### A.7 `tdd` / `refactor-architecture` safety net

Phase 0 is the `ra-safety-net`: characterization pins at the public seams (`MemoryStore` API, `CuratorDb::from_context`, `Parameters<T>` tool seam, panel parser), one mutation per pinned behavior, production unchanged, and `RA-SN-1` before any structural edit. Red→green cycles apply only to new behavior (M2's resolver semantics and any ratified M1 semantic change); structure-only phases keep existing tests green. No completed red/green cycle is claimed in this session.
