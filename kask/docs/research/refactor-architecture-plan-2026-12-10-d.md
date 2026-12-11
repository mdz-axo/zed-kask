# zed-kask refactoring and optimization plan D — 2026-12-10

**Status:** execution-successor plan. This is the only file written for plan D; no source, test, or config edit and no commit was made. It combines the supplied Plan C (`refactor-architecture-plan-2026-12-10-c.md`) with the concurrent plan in `refactor-architecture-plan-2026-12-10.md` (called "Input A" below), resolves their disagreements, and supersedes both for execution. Plan C's references to earlier, deleted Plans A/B are historical; Input A is the separate artifact supplied with this request.

**Baseline:** `8369fe5406`. Plan B's M1–M6 changes are landed ancestors and are not reopened. The tree was rebuilt/restarted during the session; the final validation results below were run after that restart.

**Execution authority:** operator selection is still required. Plan D ranks work, names exact contracts, and marks every proposed check **not run**. It does not convert OUGHT recommendations into IS facts or authorize a commit by itself.

---

## 1. Executive status and the selected execution set

### 1.1 Current system and repository status

- `HEAD` is `8369fe5406`; no source commit was created by this session. The two input plans and `kask/docs/security/` remain untracked and untouched.
- Curator child-store readiness is **ok** (`curator_ping`): regulation store, memory, and memory readability are all true.
- `curator_status` is **partial**, loop reading **homeostatic**, no critical alerts, zero new-cycle alerts, memory store ok, 12 Algedonic review cards not Done, and algedonic log 4/200. Overall variety deficit is **2**. `tool_reliability` and `context_server_health` have no data, so MCP health closure must not be inferred from the homeostatic reading.
- Validation run after the rebuild/restart: `cargo fmt --all -- --check` rc 0; `bash kask/scripts/check-clippy.sh` rc 0; `./script/clippy` over the five underscore-named panels rc 0; `bash kask/scripts/test` rc 0 (4,213 passed, five skipped); panel suite rc 0 (326 passed).
- **Open baseline defect:** `bash kask/scripts/check-duplication-ratchet.sh` remains rc 1, 3,805 clusters against 3,798, reproduced on re-scan. This is not caused by plan D and is not silently refreshed.

Recommended next steps: approve the decision points in §10 that affect selected work, triage the duplication baseline separately, and execute one phase at a time from §7. `algedonic-review` is advisable for the 12 open review cards; there is no log-cap pressure and no reason to clear the log.

### 1.2 Corrections made while combining the plans

| Issue | Resolution in plan D |
|---|---|
| Input C counts 27 top-level `kask/crates/*`; Input A counts 28 | **28 is correct.** `kask/crates/wa-read` is a top-level workspace member at `Cargo.toml:290` and belongs to the canonical `hkask-*`/explicit test sets. Active scope is 28 + 11 + 16 = **55 packages**, not 54. |
| The three WoN interop members were in scope in Input A and excluded in C | **Named exclusions from the refactor backlog**, with reasons, but retained in the inventory and compile checks when their dependencies change. They are not silently dropped from T1 accounting. |
| C excludes the two benchmark crates although the mission names them | They remain in the GPUI inventory as benchmark/supporting packages; no refactor action and no expectation of unit tests. |
| C proposes the shared graph kernel in `hkask-viz-core` | **Not valid for `hkask-graph-widget`.** `crates/hkask-viz-core/Cargo.toml:15-18` already depends on `hkask-graph-widget`; making the graph widget depend back is a cycle. A neutral new `hkask-graph-core` or a cross-widget dependency is the actual choice; D1/Q1 below decides. |
| C proposes moving 12 `embed_with_dimensions` stubs and 4–5 schema-pin helpers | **Narrowed.** The stubs have different behavior and stay local. The standalone `live_router_schemas_are_strict_for_all_registered_tools` tests in client and blossom are already covered by their in-module `tool_surface_pin!` expansion (`no_boolean_schema_positions_in_live_router` plus the exact-count test), so those two redundant tests are deleted rather than moved. |
| C proposes one `ensure_steer` | **Rejected as stated.** `hkask_steer::ensure_steer` is already the shared implementation. The four panel wrappers only assemble panel-specific context. Only the exact duplicated scenario `project_clause` is selected for local extraction. |
| C proposes one `generate_passphrase` | **Deferred.** `hkask-keystore::generate_passphrase` and `hkask-wallet-core::generate_db_passphrase_hex` are identical CSPRNG wrappers, but `hkask-types` lacks `rand`/`zeroize`/`hex`, and making wallet-core depend on the keychain crate weakens isolation. No neutral existing home is worth the dependency change. |
| C proposes unifying not-wired messages and testing `hkask-tool-invoker` | The many panel messages are intentionally action-specific; no production unification. The taxonomy tests are valuable but are a **separate add-only test-hardening task**, excluded from this no-add-only refactor ledger. |
| C treats `parse_env_warn` as having only two call sites | The tree shows six existing call sites in corpus OCR config and research alone, plus more elsewhere. The helper is adopted but under-adopted; D4 uses a fresh call-site census at execution. |
| Input A deferred the graph work; C ranks it | Plan D keeps it **conditional**, not in the critical path, and corrects the home decision before any work is authorized. |
| Input A deferred NIP-34 canonicalization | It remains deferred for the same trust-boundary reason; C's N1 host/secret predicates and N8 hex validators are separate issues and are not conflated with it. |

### 1.3 Selected work and rank

| Rank | Plan D ID | Work | Consequence | Net-line estimate |
|---:|---|---|---|---:|
| 1 | **D1** | One SQLCipher key-PRAGMA constructor with escaping and NUL rejection | Security-relevant construction drift; defense-in-depth, not an exploit claim | +15 |
| 2 | **D2** | Reuse `ScenariosPanel::dispatch_mutation` at six sites | Existing helper; highest-confidence panel change-amplification reduction | -40 |
| 3 | **D3** | Unify stale-response generation predicates and `RequestLifecycle` epoch arithmetic | Three semantic copies and one superset; behavior-preserving first | +30 |
| 4 | **D4** | Adopt `parse_env_warn` at the three silent wallet-cap fallbacks; bool semantics stays behind Q3 | Silent malformed wallet limits become visible; trimmed/ranged/context-specific parsers stay local | +11 |
| 5 | **D5** | One private Nostr publish-feedback envelope for six actions | Six repeated spawn/receipt/feedback envelopes | +15 |
| 6 | **D6** | Share exact Blossom MIME-extension mapping | Prevents cross-server URL drift; no admission-policy change | +10 |
| 7 | **D7** | Shared 64-hex validators with lower/ASCII variants | One lower-hex rule while preserving wallet's case-insensitive contract | +23 |
| 8 | **D8** | Case-insensitive experiment dispatch destination | Fixes divergent prefix semantics; intentional behavior change | +12 |
| 9 | **D9** | Delete two redundant strict-schema tests already covered by `tool_surface_pin!` | Removes stale test duplication without moving behavior-specific stubs | -30 |
| 10 | **D10** | Mechanical media-viewer test setup helpers | Test-only locality with assertions preserved | -60 |
| 11 | **D11** | Extract the exact scenario active-project clause used by full/compact prompts | Byte-identical prompt refactor; no generic steer framework | +5 |

**Estimated combined ledger:** 697 lines removed, 688 added, net **-9**. This is an estimate, not acceptance evidence. The arithmetic is in §9; actual `git diff --numstat` reconciliation is mandatory per phase, with the >2× variance stop rule.

Conditional/deferred items (graph kernel, Nostr host semantics, request digest, passphrase generator, NIP-34 predicate, tool-invoker test hardening, panel tabs/annotation editors) are in §11 and are not silently in the selected set.

---

## 2. Scope and baseline (T1)

### 2.1 Reconciled inventory

| Class | Packages | `.rs` files | Physical LOC | Nextest-discovered tests |
|---|---:|---:|---:|---:|
| Top-level `kask/crates/*` (including `wa-read`) | 28 | 361 | 187,292 | 2,088 |
| `kask/mcp-servers/*` | 11 | 263 | 176,178 | 1,889 |
| GPUI surfaces named by the mission | 16 | 77 | 70,373 | 567 |
| **Active scope** | **55** | **701** | **433,843** | **4,544** |
| Named verification exclusions: WoN interop `client-a`, `client-b`, `regtest` | 3 | 14 | 4,368 | 54 |
| **Total including named exclusions** | **58** | **715** | **438,211** | **4,598** |

The active test count reconciles as 4,598 discovered − 54 nested-interop tests − five skipped = **4,539 executed** across the canonical kask run (4,213) and panel run (326). Nested packages are compiled only when their dependencies change. `hkask-media-benchmarks` and `hkask-scenarios-benchmarks` have zero unit tests by design.

**Interop exclusion reasons:**

- `client-a`: independent protocol-conformance producer; sharing its implementation with production or its peer would weaken the cross-check (`kask/crates/hkask-won/interop/client-a/Cargo.toml:1-12`).
- `client-b`: explicitly an independent verifier that "shares no protocol code" with harness A or `hkask-won` (`client-b/Cargo.toml:1-14`). Its duplicate protocol logic is the oracle.
- `regtest`: a local `bitcoind` fixture for settlement lifecycle, reorgs, timelocks, and fee/RBF behavior (`regtest/Cargo.toml:1-9`), not a production library refactor target. Re-check compilation if `hkask-mcp-wallet` or shared WoN dependencies change; do not run it without a local regtest environment.

**Other exclusions:** upstream Zed crates outside registered D-seams; `outline_panel`, `project_panel`; generated docs/scripts/templates; Plan B's landed M1–M6 surfaces except where a selected candidate explicitly names a current call site. No selected work requires an upstream Zed file.

### 2.2 Per-package baseline

Method: physical `.rs` LOC via `find … -name '*.rs' | xargs cat | wc -l`; `hkask-won` excludes `interop`. Tests are nextest-discovered under `[profile.kask]`, not proof of execution. `hkask-mcp-media` is re-baselined at the current 46,873 LOC.

| Unit | Package | Files | LOC | Tests |
|---|---|---:|---:|---:|
| `kask/crates/dme-harness` | `dme-harness` | 17 | 6,897 | 56 |
| `kask/crates/hkask-bridge-ontology` | `hkask-bridge-ontology` | 21 | 13,809 | 127 |
| `kask/crates/hkask-condenser` | `hkask-condenser` | 7 | 3,791 | 60 |
| `kask/crates/hkask-experimentation` | `hkask-experimentation` | 6 | 8,206 | 78 |
| `kask/crates/hkask-forecast` | `hkask-forecast` | 6 | 2,445 | 63 |
| `kask/crates/hkask-git-nostr` | `hkask-git-nostr` | 3 | 1,393 | 7 |
| `kask/crates/hkask-inference` | `hkask-inference` | 12 | 8,790 | 84 |
| `kask/crates/hkask-ipc-wire` | `hkask-ipc-wire` | 8 | 2,070 | 11 |
| `kask/crates/hkask-kanban-nostr` | `hkask-kanban-nostr` | 1 | 1,089 | 7 |
| `kask/crates/hkask-kata-kanban` | `hkask-kata-kanban` | 22 | 8,286 | 97 |
| `kask/crates/hkask-keystore` | `hkask-keystore` | 4 | 1,693 | 27 |
| `kask/crates/hkask-lisp` | `hkask-lisp` | 6 | 8,114 | 105 |
| `kask/crates/hkask-mcp` | `hkask-mcp` | 5 | 5,450 | 37 |
| `kask/crates/hkask-mcp-server` | `hkask-mcp-server` | 16 | 4,373 | 55 |
| `kask/crates/hkask-mcp-test-support` | `hkask-mcp-test-support` | 3 | 293 | 4 |
| `kask/crates/hkask-media` | `hkask-media` | 12 | 4,530 | 109 |
| `kask/crates/hkask-memory` | `hkask-memory` | 18 | 13,448 | 152 |
| `kask/crates/hkask-nostr-core` | `hkask-nostr-core` | 7 | 1,263 | 22 |
| `kask/crates/hkask-nostr-signer` | `hkask-nostr-signer` | 4 | 3,115 | 37 |
| `kask/crates/hkask-regulation` | `hkask-regulation` | 35 | 17,731 | 215 |
| `kask/crates/hkask-rubric` | `hkask-rubric` | 6 | 1,447 | 11 |
| `kask/crates/hkask-steer-core` | `hkask-steer-core` | 1 | 283 | 9 |
| `kask/crates/hkask-storage` | `hkask-storage` | 28 | 13,037 | 107 |
| `kask/crates/hkask-types` | `hkask-types` | 41 | 9,491 | 121 |
| `kask/crates/hkask-wallet-core` | `hkask-wallet-core` | 8 | 1,891 | 23 |
| `kask/crates/hkask-won` (excl. interop) | `hkask-won` | 10 | 3,178 | 24 |
| `kask/crates/kask_bridge` | `kask_bridge` | 51 | 39,633 | 429 |
| `kask/crates/wa-read` | `wa-read` | 3 | 1,546 | 11 |
| `kask/crates/hkask-won/interop/client-a` | `won-interop-a` | 6 | 2,093 | 22 |
| `kask/crates/hkask-won/interop/client-b` | `won-interop-b` | 5 | 1,442 | 31 |
| `kask/crates/hkask-won/interop/regtest` | `won-regtest` | 3 | 833 | 1 |
| `kask/mcp-servers/hkask-mcp-corpus` | `hkask-mcp-corpus` | 60 | 32,572 | 301 |
| `kask/mcp-servers/hkask-mcp-curator` | `hkask-mcp-curator` | 15 | 18,693 | 194 |
| `kask/mcp-servers/hkask-mcp-experimentation` | `hkask-mcp-experimentation` | 6 | 4,453 | 55 |
| `kask/mcp-servers/hkask-mcp-kata-kanban` | `hkask-mcp-kata-kanban` | 15 | 8,461 | 101 |
| `kask/mcp-servers/hkask-mcp-media` | `hkask-mcp-media` | 47 | 46,873 | 582 |
| `kask/mcp-servers/hkask-mcp-nostr-blossom` | `hkask-mcp-nostr-blossom` | 10 | 4,147 | 27 |
| `kask/mcp-servers/hkask-mcp-nostr-client` | `hkask-mcp-nostr-client` | 23 | 12,900 | 83 |
| `kask/mcp-servers/hkask-mcp-nostr-relay` | `hkask-mcp-nostr-relay` | 13 | 5,260 | 86 |
| `kask/mcp-servers/hkask-mcp-research` | `hkask-mcp-research` | 33 | 21,069 | 283 |
| `kask/mcp-servers/hkask-mcp-scenarios` | `hkask-mcp-scenarios` | 24 | 14,957 | 135 |
| `kask/mcp-servers/hkask-mcp-wallet` | `hkask-mcp-wallet` | 17 | 6,793 | 42 |
| `crates/hkask-viz-core` | `hkask-viz-core` | 1 | 573 | 9 |
| `crates/hkask-media-widget` | `hkask-media-widget` | 8 | 8,149 | 87 |
| `crates/hkask-graph-widget` | `hkask-graph-widget` | 5 | 2,503 | 40 |
| `crates/hkask-kanban-widget` | `hkask-kanban-widget` | 4 | 2,949 | 61 |
| `crates/hkask-scenarios-widget` | `hkask-scenarios-widget` | 3 | 1,056 | 21 |
| `crates/hkask-composition-graph-widget` | `hkask-composition-graph-widget` | 4 | 1,782 | 13 |
| `crates/hkask-media-benchmarks` | `hkask-media-benchmarks` | 1 | 316 | 0 |
| `crates/hkask-scenarios-benchmarks` | `hkask-scenarios-benchmarks` | 1 | 220 | 0 |
| `crates/kanban_panel` | `kanban_panel` | 4 | 4,759 | 45 |
| `crates/media_panel` | `media_panel` | 12 | 21,598 | 149 |
| `crates/nostr_panel` | `nostr_panel` | 14 | 15,885 | 81 |
| `crates/scenarios_panel` | `scenarios_panel` | 6 | 5,593 | 16 |
| `crates/composition_panel` | `composition_panel` | 6 | 3,559 | 35 |
| `crates/hkask-tool-invoker` | `hkask-tool-invoker` | 1 | 160 | 0 |
| `crates/hkask-panel-ui` | `hkask-panel-ui` | 3 | 248 | 2 |
| `crates/hkask-steer` | `hkask-steer` | 4 | 1,023 | 8 |

---

## 3. Method and anchors used for the synthesis

The four composable lenses from `refactor-architecture` remain binding:

- **Fowler (2018):** Extract Function and behavior-preserving migration. Anchors verified in Input A: `corpus:zk-ref-open::fine:utf8-646572697665642d72656769737472792d7265666572656e63652d6d6f64656c732e6d64:44` and `:43`.
- **Ousterhout (2018):** deep modules, pass-through detection, change amplification, and deletion tests. Anchor: `corpus:zk-ref-open::fine:utf8-6f7573746572686f75742d706f73642d646565702d6d6f64756c65732e6d64:0`.
- **GoF (1994):** vocabulary only; no pattern is introduced for its own sake. Corpus presence verified in Input A.
- **Rust Design Patterns:** Input A verified the document and retrieved `:297` (YAGNI) and `:400` (closure composition). The operator-supplied `:554` locator is not used as evidence of content not retrieved.
- **TDD/Feathers:** safety nets and mutation-killed characterization pins precede production edits. Red between commits means revert, not debug forward.

`onto_anchor` results carried from Input A: `refactoring`, `change amplification`, `deep module`, `design pattern`, `strangler fig`, `feedback loop`, and `requisite variety` resolve at derived rungs; `code reuse`, `adapter pattern` (C), and `test seam` resolve only to coarse `core:5w1h_core`. No private definitions are assigned. A vocabulary ruling remains operator decision Q7.

Logic/patterns discipline: N2/N8/N13 are IS claims checked against source; consolidation choices are abductive/plausible OUGHT hypotheses. LOG-3 composition checks from Input A remain valid for the scenarios and Nostr panel seams. The `patterns` lens remains **refused**: static code structure has no measured dynamical signature, so no tier is assigned.

Cybernetic discipline: every consolidation keeps its existing regulator and signal. In particular, SQLCipher key construction must keep open/rotate failures visible; env parsing must preserve the distinction between absent and configured-but-malformed; panel envelopes must keep `submitting`/feedback/refresh signals and `reg.mcp` outcomes; test consolidation must preserve failure-on-contract-drift. PC-1 in Input A returned `viable` for the panel→MCP→Regulation loop with 7/7 classes; plan D does not turn that into a claim that S4 spec-drift sensing exists.

---

## 4. Reconciliation of every input candidate

| Input finding | Plan D disposition |
|---|---|
| C-N1 Nostr host/secret predicates | **Deferred to Q2.** The relay (`is_public_hostname`) and client (`is_public_fqdn`) semantics are real and SSRF-adjacent; no mechanical merge before the ruling. `is_secret_key_like` remains a distinct redaction-oriented contract unless ruled otherwise. |
| C-N2 PRAGMA key copies | **Selected D1.** Confirmed at `connection.rs:805-807`, `:896-898`, `:964-965`, `rotation.rs:612-622`, and `kask_bridge/src/nostr_dm.rs:107-124`. NUL guard at `connection.rs:453-460`; centralization also covers rotation and DM paths. |
| C-N3 env parsers | **Narrowed to D4.** Only the three silent wallet-cap fallbacks use `parse_env_warn`. Trimmed/ranged/context-specific parsers stay local: `parse_env_warn` does not trim and cannot express >0 or 0..1 constraints. Bool semantics remains Q3. C's call-site count was stale; the tree was re-read. |
| C-N4 test duplication | **Narrowed to D9.** Only the two redundant strict-schema tests are deleted. Behavior-specific embedding stubs, wire-list tests, and live dual-axis tests remain local. |
| C-N5 graph interaction kernel | **Conditional D-X1 / Q1.** Home corrected: `hkask-viz-core` would cycle for the event-graph widget. |
| C-N6 stale-response guards | **Selected D3**, with the scenarios mutation generation guard separated as optional behavior change Q5. Media keeps its `ResourceState` superset and delegates only epoch arithmetic. |
| C-N7 steer wiring | **Narrowed to D11.** Only the byte-identical scenarios `project_clause` is extracted. One shared `hkask_steer::ensure_steer` already exists; panel wrappers stay. |
| C-N8 64-hex validators | **Selected D7.** Add both `is_lower_hex_64` and `is_ascii_hex_64`; wallet keeps case-insensitive acceptance. `hkask-won` and interop copies stay untouched. |
| C-N9 passphrase generator | **Deferred.** No neutral home without adding `rand`/`zeroize`/`hex` to `hkask-types` or coupling wallet-core to the keychain crate. Re-open only with an approved dependency home. |
| C-N10 request digest | **Deferred to Q4.** `preserve_order` is enabled at `Cargo.toml:917`; experimentation hashes insertion order at `server.rs:212-217`, while kata-kanban sorts keys at `idempotency.rs:24-48`. |
| C-N11 tool-invoker tests | **Separate test-debt task, not in D's refactor ledger.** The taxonomy is load-bearing and untested, but adding tests alone is add-only work under this plan's constraint. Do not unify the action-specific not-wired messages. |
| C-N12 scenarios DTO re-declaration | **Not re-proposed.** No new defect evidence; M6 landed. |
| C-N13 dispatch prefix case | **Selected D8** as an intentional, separately tested behavior change using `strip_prefix_ascii_ci`; `hkask-mcp-experimentation` already depends on `hkask-inference`. |
| Input A F1 scenarios mutation reuse | **Selected D2.** |
| Input A F2 Nostr publish feedback | **Selected D5**, including `request_delete`, excluding `redeem_nutzap` and `NostrRelayView`. |
| Input A F3 media test setup | **Selected D10**, mechanical setup only. |
| Input A F4 Blossom MIME mapping | **Selected D6**, exact mapping only; no admission-policy unification. |
| Input A F5 graph extraction | **Conditional D-X1**, same home correction as C-N5. |
| Input A F6 NIP-34 predicate | **Deferred to Q8.** Independent construction/signing gates are deliberate; do not reuse the stricter `validate_repo_address`. |
| Input A F7 crate count | **Resolved:** 28 including `wa-read`; active scope 55. |
| Input A F8 interop | **Resolved:** named exclusions from refactor work, retained in inventory. |
| Input A F9 intermittent panel test | Current rerun passed; the earlier keychain-stack-overflow incident remains a separate `diagnose` recommendation, not evidence of a source defect. |
| Input A F10 duplication baseline | **Open operator decision Q6.** No blind refresh. |
| Input A F11 MCP scaffolding / F12 tool-invoker depth | **Keep.** No generic bootstrap extraction or shallow-score deletion. N11 is separate test debt. |
| Input A F13 interop dedup | **Rejected** for the same independence reason. |
| Input A F14 panel tabs/annotation editors | **Deferred.** Low-value generic abstraction; the scenario prompt clause is the only prompt duplication selected. |
| Input A F15 S4 spec-drift gap | **Unresolved architecture question**, not filled by this plan. |

---

## 5. Target module map and reuse contracts (T5)

No new crate is required for D1–D11. The only new module is the private Nostr `publish_feedback.rs`; the only public API additions are small typed helpers in existing crates. No MCP tool schema, settings key, data format, trait hierarchy, macro, or upstream D-seam file changes.

```text
hkask-storage
  pub fn pragma_key_sql(passphrase: &str) -> Result<String, &'static str>
    <- core/connection.rs (all three pool/probe paths)
    <- rotation.rs
    <- kask_bridge/src/nostr_dm.rs
  Error is mapped to DatabaseError::KeyDerivation,
  RotationError::InvalidNewPassphrase, and the DM String error at their boundaries.

scenarios_panel
  existing ScenariosPanel::dispatch_mutation
    <- six additional call sites with action-specific success closures
    -> hkask_tool_invoker::ToolInvoker -> PanelToolInvoker/McpRuntime

hkask-panel-ui
  RequestGeneration (existing)
  pub fn response_is_current<T: PartialEq>(...)  (one predicate)
    <- kanban_panel, scenarios_panel, media RequestLifecycle (epoch only)
  ResourceState and media's owner/loading semantics remain media-local.

hkask-mcp-server
  existing parse_env_warn<T: FromStr + Debug>  (no trim, no range predicate)
    <- the three wallet numeric cap fallbacks; bool sites only after Q3
  Curator/corpus trimmed, ranged, and context-logged parsers stay local.

nostr_panel/src/nostr_viewer/
  publish_feedback.rs  (new private submodule, declared in nostr_viewer.rs)
    NostrViewer::dispatch_publish_feedback  (pub(super))
      <- reaction, repost, follow, request_delete, bookmark, mute
      -> invoke + parse_publish_receipt (existing)

hkask-ipc-wire::nostr_wire
  pub fn blossom_extension_for_mime(mime: &str) -> Option<&'static str>
    <- hkask-mcp-nostr-blossom/src/http.rs
    <- hkask-mcp-nostr-client/src/blossom.rs

hkask-types::hashing
  pub fn is_lower_hex_64(&str) -> bool
  pub fn is_ascii_hex_64(&str) -> bool
    <- signer/client/blossom use lower-preserving semantics
    <- wallet-core uses ASCII-preserving semantics
    (hkask-won and interop do not adopt these helpers)
```

### 5.1 D1 — SQLCipher key PRAGMA constructor

**Target:** `hkask_storage::pragma_key_sql(&str) -> Result<String, &'static str>` in `core/connection.rs`, re-exported from `hkask-storage/src/hkask_storage.rs` beside `Database`/`DatabaseError`.

- Escaping: single quotes doubled. NUL: `Err("Passphrase cannot contain NUL bytes")`; no SQL is built.
- `connection.rs` uses it for read-only pool, passphrase probe, and file pool; `open_impl` maps its NUL result to the existing `DatabaseError::KeyDerivation("Passphrase cannot contain NUL bytes")` message.
- `rotation.rs` maps the same error to `RotationError::InvalidNewPassphrase`; this intentionally closes the NUL path in rotation/export.
- `kask_bridge/src/nostr_dm.rs` maps it into its existing `String` error; the multiline WAL/schema batch is preserved.

**Behavior preserved:** every valid passphrase, including quote-containing passphrases, produces the same effective SQL. **Intentionally changed:** NUL-containing passphrases are rejected uniformly instead of reaching some construction sites. No exploitability claim is made.

**Falsifier:** `rg -n "PRAGMA key" --glob '*.rs'` finds one production constructor plus test literals; quote round-trips and NUL rejection are identical at open/read-only/verify/rotate/export/DM. Any valid-passphrase difference or NUL acceptance fails.

### 5.2 D2 — scenarios mutation envelope

The exact contract from Input A is retained: caller-side `submitting` guards remain; `dispatch_mutation` owns invoker lookup, submitting state, error parsing, spawn/update, and notification. Success closures preserve:

| Call site | Preserved effect |
|---|---|
| Delete project `935-981` | Clear form; `Deleted scenario project '<id>'.`; `last_changes=None`; `fetch_projects` |
| Final-event clear tree `1345-1384` | Clear form; `Deleted final event '<id>'.`; `fetch_project_detail`; **no** `last_changes=None` |
| Quantify `1390-1431` | Clear form; supplied notice; `last_changes=None`; `fetch_projects` |
| Indicators `1740-1787` | Conditionally clear form; `Signposts updated.`; `fetch_project_detail` |
| Link board `1799-1849` | Clear form; `Linked Kanban board updated.`; `fetch_project_detail` |
| Unlink board `1851-1892` | Clear form; `Kanban board unlinked.`; `fetch_project_detail` |

`commit_graph_evidence` is excluded. Exact error prefixes remain. The generation-guard behavior change is Q5, not part of D2.

**Falsifier:** any pre/post difference in `submitting`, `mutation_error`, `status_notice`, `active_form`, `last_changes`, selected project, or refresh calls for success, tool error, immediate invoke error, or transport error.

### 5.3 D3 — stale-response generation and predicate unification

- Add to `hkask-panel-ui`:

```rust
pub fn response_is_current<T: PartialEq>(
    requested_id: &T,
    requested_generation: u64,
    selected_id: Option<&T>,
    current_generation: u64,
) -> bool;
```

- Replace the kanban `task_response_is_current` and scenarios `project_response_is_current` / `linked_board_response_is_current` conjunctions with this predicate. The existing tests at `scenarios_panel.rs:2486-2496` keep their truth tables.
- Replace media `RequestLifecycle`'s raw `epoch: u64` with `RequestGeneration` (`bump`/`get`/`is_current`) while preserving `Idle/Loading/Ready/Failed`, owner, duplicate-request suppression, and completion semantics. Do not force media into the panels' simpler two-field model.
- This phase is structure-only. Adding a generation guard to `dispatch_mutation` is Q5 and a separate behavior commit.

**Falsifier:** any existing stale-response/owner/media lifecycle test changes meaning; any direct `wrapping_add` epoch remains outside `RequestGeneration`; or media starts treating a failed/idle resource as loading.

### 5.4 D4 — env parsing adoption (narrowed)

C's broad adoption list was rejected after reading the implementations. `parse_env_warn` (`kask/crates/hkask-mcp-server/src/server/credentials.rs:126-148`) does **not** trim and has no range predicate. Adopting it at the curator/corpus sites would therefore change accepted inputs:

- `parse_u64_value` (`hkask-mcp-curator/src/distillation.rs:199-207`) and `parse_days_value` (`forgetting.rs:92-103`) trim and warn; tests at `distillation.rs:3226-3243` and `forgetting.rs:1120-1124` pin whitespace acceptance. Keep them local.
- `consolidation_floor` (`hkask_mcp_curator.rs:559-570`) requires 0.0..=1.0; `max_concurrency` (`hkask_mcp_corpus.rs:173-179`) and `chunk_max_tokens` (`settings.rs:199-211`) require >0; `ocr_timeout_hint_secs` (`ocr/llm_ocr.rs:76-84`) has its own target/message. Keep them local rather than inventing a generic predicate/logging framework.
- The three wallet caps at `kask/mcp-servers/hkask-mcp-wallet/src/config.rs:73-84` are the selected cases: they currently use `.ok().and_then(parse().ok()).unwrap_or(default)` with no trim and no warning. Replace only these with `parse_env_warn` (u64). Absent and valid values are unchanged; **malformed values intentionally warn instead of silently defaulting**. Q3 approves that behavior and the shared warning contract.
- `HKASK_WALLET_MAINNET_ENABLED` and relay `parse_bool` are separate Q3 vocabulary/error-contract decisions. Collect-and-report configuration (blossom/relay `RefusedEntry`) remains a distinct named contract.

**Falsifier:** a wallet cap changes for an absent/valid value, a malformed cap falls back silently instead of emitting the shared warning, or any trimmed/ranged/context-specific parser is changed without a separate behavior ruling.

### 5.5 D5 — Nostr publish-feedback envelope

The contract from Input A is binding:

```rust
fn dispatch_publish_feedback(
    &mut self,
    feedback_target: String,
    task: Result<gpui::Task<Result<String, InvokeError>>, String>,
    no_relay_message: String,
    on_accepted: impl FnOnce(&mut Self, &PublishOutcome, &mut Context<Self>) + Send + 'static,
    cx: &mut Context<Self>,
);
```

Callers keep the early `reaction_in_flight` guard before action preparation. The helper clears it, owns spawn/update/notify, parses with `parse_publish_receipt`, calls the success closure on `any_accepted()`, uses the exact no-relay message on `AllFailed`, preserves unsanitized parse errors and direct immediate-invoke errors, and sanitizes transport errors. Include reaction, repost, follow, `request_delete`, bookmark, and mute; exclude `redeem_nutzap` and `NostrRelayView`.

**Falsifier:** any accepted/zero-accepted/malformed/transport/immediate/re-entrant path differs in state, exact feedback, sanitization, or guard timing; or the helper grows a generalized outcome enum/failure-closure family.

### 5.6 D6 — exact Blossom MIME mapping

Add `blossom_extension_for_mime(&str) -> Option<&'static str>` in `hkask-ipc-wire/src/nostr_wire.rs`, preserving trim/lowercase and the current eleven mappings. Callers use `unwrap_or("")`. Unknown and parameterized MIME values return `None`; there is no semicolon stripping. Server passive-serving and client magic-byte admission policies stay independent.

**Falsifier:** any old/new descriptor/public-base URL difference for the eleven mappings, unknown MIME, mixed case, whitespace, or `video/mp4; codecs=...`; or any admission-policy change.

### 5.7 D7/D8 — hex validators and dispatch case semantics

- `hkask-types::hashing::is_lower_hex_64` is the lower-case 64-byte-hex predicate for signer/client/blossom; `is_ascii_hex_64` preserves wallet-core's case-insensitive NWC contract. Both are pure, no-dependency helpers. `hkask-won` and interop retain their own validators.
- D8 uses `hkask_inference::openai_compat::strip_prefix_ascii_ci` in `dispatch_destination` for `OpenRouter/`, `ollama/`, and `RunPod/`. **Intentional behavior change:** all three prefixes become ASCII-case-insensitive, matching the existing inference helper. Socket routing and unknown-prefix fallback remain unchanged.

**Falsifier D7:** lower/ASCII acceptance differs from the old site, won/interop changes, or a new dependency is added to `hkask-types`. **Falsifier D8:** any of the three prefixes still routes case-sensitively, unknown prefixes change destination, or socket precedence changes.

### 5.8 D9 — redundant schema-test deletion

Delete only:

- `hkask-mcp-nostr-client/src/hkask_mcp_nostr_client.rs:91` `live_router_schemas_are_strict_for_all_registered_tools`;
- `kask/mcp-servers/hkask-mcp-nostr-blossom/src/hkask_mcp_nostr_blossom.rs:113` `live_router_schemas_are_strict_for_all_registered_tools`.

Their checks are already emitted by `tool_surface_pin!` in the same modules: exact count, `TOOL_NAMES` parity, nullable/required consistency, and `no_boolean_schema_positions_in_live_router`. The wire-list tests and behavior-specific embedding stubs remain; test counts drop by one per server with no production change.

**Falsifier:** the macro's generated tests are absent or fail, or either crate loses a distinct assertion (tool count or bare-boolean positions) rather than duplicating it.

### 5.9 D10 — media test setup

Only two helpers are allowed in `viewer_layout_tests.rs`:

```rust
fn attach_narrow_viewer(cx: &mut TestAppContext, viewer: Entity<MediaViewer>);
fn resize_and_park(cx: &mut TestAppContext, width: f32, height: f32);
```

They use fresh entities/windows per call. Viewer/transcript/media state construction and assertions stay explicit. The attach-without-resize case at `viewer_layout_tests.rs:2729-2732` remains. Test names and the 149-test count stay unchanged.

**Falsifier:** a test fails alone or reordered, debug bounds/assertions differ, a helper owns shared mutable state, or test-specific state moves into the fixture.

### 5.10 D11 — scenario active-project clause

`crates/scenarios_panel/src/scenarios_panel.rs:127-138` and `:212-223` build the same `project_clause`. Extract one private `active_project_clause(project_id, focal_question) -> String` in that file and call it from both prompt functions. No cross-panel steer skeleton and no `ensure_steer` change. Kanban's full/compact board clauses have different suffixes and stay local.

**Falsifier:** the full and compact prompt strings are not byte-identical to their pre-change forms, sanitization changes, or either prompt-token test loses coverage.

---

## 6. Test evolution and safety nets

### 6.1 Safety Net Map

| ID | Change point | Pins required before production edit | Harness |
|---|---|---|---|
| CP1 | D1 key PRAGMA sites | Literal SQL for quote-containing passphrase; NUL rejection at connection, rotation, export, DM; valid open/rotate/export behavior | `hkask-storage` and `kask_bridge` tests |
| CP2 | D2 six scenario mutations | Success/tool-error/immediate/transport × `submitting`, `mutation_error`, `status_notice`, `active_form`, `last_changes`, selection and refresh | Test-only panel constructor + fake `ToolInvoker` + global lock |
| CP3 | D3 generation/lifecycle | Existing kanban/scenarios truth tables; media `Idle/Loading/Ready/Failed`, duplicate suppression, stale completion, invalidation | `hkask-panel-ui` and per-panel tests |
| CP4 | D4 env parsing | Literal valid/absent/malformed outcomes and warning presence/absence per migrated site | Env-scoped tests that serialize process-global env mutation |
| CP5 | D5 six publish actions | Accepted/AllFailed/malformed/transport/immediate/re-entrant; exact feedback and state | Fake invoker + global lock |
| CP6 | D6 MIME map | Literal table including parameterized MIME; descriptor and public-base URLs | `hkask-ipc-wire` + both server tests |
| CP7 | D7/D8 validators/dispatch | Lowercase/uppercase/63/64/65/non-ASCII; three case-insensitive prefixes; unknown prefix; socket precedence | `hkask-types`, consumer crates, experimentation |
| CP8 | D9 schema-test deletion | Confirm macro-generated count and bare-boolean tests exist and pass before deleting the standalone duplicates | Client and blossom test modules |
| CP9 | D10 media setup | Existing assertions and debug bounds across attach/resize/attach-without-resize and reordered runs | Fresh entities/windows only |
| CP10 | D11 prompts | Literal full/compact prompt strings before and after extraction | Existing prompt tests plus exact-clause assertions |

For every pin, apply one transient mutation, confirm the test fails, revert the mutation, and record the killed mutant. At most two strengthening attempts per change point; production remains unchanged during the safety-net step. RA-SN-1 must be true before the corresponding production phase. These checks are **not run**.

### 6.2 Stale tests and harness changes

| Phase | Test changes |
|---|---|
| D1 | Add NUL/quote tests; no stale test deleted. Existing passphrase tests remain. |
| D2 | Add test-only panel constructor, fake invoker, global lock, and six-action matrix. Existing five panel + 11 model tests remain. |
| D3 | Add `response_is_current` truth table and lifecycle delegation tests. Existing panel stale-response tests remain unchanged in intent. |
| D4 | Wallet-cap parsing tests pin absent/valid/malformed values and the shared warning; trimmed/ranged/context-specific parsers are explicitly untouched. Bool tests wait for Q3. |
| D5 | Add fake invoker/global lock and six-action outcome matrix. Existing 81 Nostr tests remain. |
| D6 | Move literal mapping tests to `hkask-ipc-wire`; retain caller URL tests. Existing 27 Blossom + 83 client tests remain (minus D9's one redundant test per server). |
| D7/D8 | Add literal boundary tests; won/interop tests remain untouched. D8 tests the intentional case-insensitive behavior. |
| D9 | Delete only the two named redundant tests. The macro-generated count/schema tests are the replacement, not a moved copy. |
| D10 | Mechanical setup rewritten in named media tests; 149 test names and assertions unchanged. |
| D11 | Add exact prompt/clause literals; existing prompt token tests remain. |

No test may derive its expected value from the extracted implementation. No test is deleted without the replacement coverage landing in the same phase.

---

## 7. Phased migration and rollback

### 7.1 Shared rules

- One domain per pathspec commit; structure and behavior never share a commit. D4 (warning behavior), D8 (case behavior), and optional Q5 (generation guard) are explicitly behavior-changing.
- Record the actual commit SHA as the rollback point. Use `git revert --no-edit <sha>` or a pathspec restore from the named pre-phase commit. No bare stash, `restore .`, `reset --hard`, or mutating `cargo fmt --all`.
- A red test between commits means revert to the last green commit. At most two re-verifications per phase; a third failure stops with evidence.
- Preserve other sessions' untracked plans and `kask/docs/security/`. Stage only the exact paths in the phase.

### 7.2 Execution order and stop conditions

| Phase | Work | Validation (all **not run**) | Rollback / stop |
|---|---|---|---|
| D0 | Attribute duplication-baseline delta; run CP1–CP10 safety nets as each phase approaches. No production refactor. | Canonical scoped commands below; RA-SN-1 per change point | Stop the affected candidate on an unkillable mutant or absent seam |
| D1 | SQLCipher key PRAGMA constructor, one construction site per commit: connection, rotation, DM | `bash kask/scripts/test -p hkask-storage -p kask_bridge`; `./script/clippy -p hkask-storage -p kask_bridge`; `cargo fmt --all -- --check` | Revert per file; stop on any valid-passphrase or error-contract difference |
| D2 | Scenarios mutation reuse, in the 1b–1d groupings from Input A | `bash kask/scripts/test -p scenarios_panel`; `./script/clippy -p scenarios_panel`; `cargo fmt --all -- --check` | Revert to D2 safety net on any state-matrix difference |
| D3 | `response_is_current` and media epoch delegation | `bash kask/scripts/test -p hkask-panel-ui -p kanban_panel -p scenarios_panel -p media_panel -p nostr_panel`; `./script/clippy -p hkask-panel-ui -p kanban_panel -p scenarios_panel -p media_panel -p nostr_panel`; fmt | Revert per panel; stop if media lifecycle semantics differ |
| D4 | Wallet-cap env parsing only; bool sites wait for Q3 | `bash kask/scripts/test -p hkask-mcp-server -p hkask-mcp-wallet`; `./script/clippy -p hkask-mcp-server -p hkask-mcp-wallet`; `cargo fmt --all -- --check` | Revert per site; stop on valid/absent behavior change or silent malformed fallback |
| D5 | Nostr publish-feedback helper, one action group per commit (reaction/delete, repost/follow, bookmark/mute) | `bash kask/scripts/test -p nostr_panel`; `./script/clippy -p nostr_panel`; fmt | Revert per action group; stop if helper signature grows beyond the contract |
| D6 | Exact Blossom MIME mapping | `bash kask/scripts/test -p hkask-ipc-wire -p hkask-mcp-nostr-blossom -p hkask-mcp-nostr-client`; `./script/clippy -p hkask-ipc-wire -p hkask-mcp-nostr-blossom -p hkask-mcp-nostr-client`; fmt | Revert on any URL or admission-policy difference |
| D7 | Lower/ASCII hex validators in types, then consumers; won/interop untouched | `bash kask/scripts/test -p hkask-types -p hkask-nostr-signer -p hkask-mcp-nostr-client -p hkask-mcp-nostr-blossom -p hkask-wallet-core`; `./script/clippy` over the same packages plus `won-interop-a`, `won-interop-b`, `won-regtest`; fmt | Revert per consumer; stop on wallet case behavior or any interop/won diff |
| D8 | Case-insensitive experiment dispatch (behavior) | `bash kask/scripts/test -p hkask-mcp-experimentation`; `./script/clippy -p hkask-mcp-experimentation`; fmt | Revert to exact-prefix behavior if Q9 is not approved or unknown/socket routing changes |
| D9 | Delete the two redundant strict-schema tests | `bash kask/scripts/test -p hkask-mcp-nostr-client -p hkask-mcp-nostr-blossom`; `./script/clippy` over both; fmt | Revert if macro-generated coverage is absent or a distinct assertion was lost |
| D10 | Media test setup helpers | `bash kask/scripts/test -p media_panel`; `./script/clippy -p media_panel`; fmt | Revert per test group; stop on any assertion, bounds, or test-count change |
| D11 | Scenario prompt clause (can run immediately after D2; listed separately to keep commits surgical) | `bash kask/scripts/test -p scenarios_panel`; `./script/clippy -p scenarios_panel`; fmt | Revert on any non-byte-identical prompt change |
| Closeout | Full validation and actual numstat ledger | `bash kask/scripts/test`; `bash kask/scripts/check-clippy.sh`; `./script/clippy -p kanban_panel -p media_panel -p nostr_panel -p scenarios_panel -p composition_panel`; `cargo fmt --all -- --check` | Stop at last green phase; report duplication gate separately |

Every command in the table is **not run** for the post-change tree. The closeout also re-runs the scoped clone scan as supplementary evidence and compares actual `git diff --numstat --no-renames -- <pathspec>` against §9.

---

## 8. Test and harness recomposition

The safety-net and per-phase test changes in §6 are the complete test evolution plan. Summary:

- No production behavior test is deleted to make a refactor pass. The only intentional test deletions are D9's two redundant strict-schema tests, whose assertions are already emitted by `tool_surface_pin!`.
- Test-only helpers are local and behavior-preserving. Behavior-specific inference stubs stay in their servers; no universal `embed_with_dimensions` abstraction is created.
- All new public helpers have literal boundary tests. All changed behavior (D1 NUL, D4 warnings/bools, D8 case-insensitive prefixes) has explicit tests and is called out in its commit.
- The 149 media tests, 16 scenario tests, 81 Nostr panel tests, 27 Blossom tests, and 83 client tests are the baseline census; D9 intentionally reduces Blossom and client by one each after coverage is proven.

---

## 9. Removal ledger (estimated, reconciliation mandatory)

These are planning estimates, not claims of measured savings. `net = added - removed`; the arithmetic balances, but acceptance requires actual `git diff --numstat` and a >2× variance stop/re-rank. Plan C's measured-first P-1 lesson is binding.

| Phase | Production removed | Production added | Production net | Test removed | Test added | Test net | Total net |
|---|---:|---:|---:|---:|---:|---:|---:|
| D1 key PRAGMA | 45 | 35 | -10 | 0 | 25 | +25 | **+15** |
| D2 scenario mutation | 230 | 90 | -140 | 0 | 100 | +100 | **-40** |
| D3 stale-response | 30 | 20 | -10 | 0 | 40 | +40 | **+30** |
| D4 env parsing | 12 | 3 | -9 | 0 | 20 | +20 | **+11** |
| D5 Nostr publish | 190 | 85 | -105 | 0 | 120 | +120 | **+15** |
| D6 MIME mapping | 24 | 14 | -10 | 0 | 20 | +20 | **+10** |
| D7 hex validators | 20 | 23 | +3 | 0 | 20 | +20 | **+23** |
| D8 dispatch case | 6 | 8 | +2 | 0 | 10 | +10 | **+12** |
| D9 schema-test deletion | 0 | 0 | 0 | 30 | 0 | -30 | **-30** |
| D10 media setup | 0 | 0 | 0 | 80 | 20 | -60 | **-60** |
| D11 prompt clause | 30 | 15 | -15 | 0 | 20 | +20 | **+5** |
| **Total** | **587** | **293** | **-294** | **110** | **395** | **+285** | **-9** |

Balance: removed = 587 + 110 = **697**; added = 293 + 395 = **688**; 688 − 697 = **-9**. Every production-bearing phase deletes implementation; D9 and D10 are explicitly test-only and delete test duplication. Test-heavy phases are permitted only because they replace real test duplication or buy behavior coverage.

---

## 10. Operator decision points

1. **Q1 — Graph kernel home (blocks optional D-X1).** `hkask-viz-core` is not a legal home for `hkask-graph-widget` because it already depends on that widget. Choose: defer (recommended until a third consumer/observed drift), approve a new GPUI-only `hkask-graph-core`, or accept composition → graph-widget coupling. Any extraction must preserve fit capping, zoom minima, hit-test order/inclusive bounds, and radius as caller-owned policy.
2. **Q2 — Nostr host/secret semantics (blocks D-X2).** Choose relay `is_public_hostname` (accepts single-label names) or client `is_public_fqdn` (rejects them), and decide whether `is_secret_key_like` remains a redaction superset. No blind merge.
3. **Q3 — Env malformed/bool contract (blocks D4).** Approve the shared `hkask.mcp.env` warning for malformed wallet caps, and choose the bool vocabulary/error contract for wallet mainnet and relay parsing. D4's three numeric sites proceed only after the warning-behavior approval; bool sites remain untouched until the vocabulary ruling. Trimmed/ranged/context-specific curator and corpus parsers are explicitly out of scope.
4. **Q4 — Request digest canonicalization (blocks D-X3).** State whether experimentation digests ever cross process/machine boundaries. If yes, adopt key-sorted canonical form; if no, pin construction order with a test/comment.
5. **Q5 — Scenario mutation generation guard (optional behavior after D2/D3).** Decide whether `dispatch_mutation` should reject stale responses using `RequestGeneration`, as fetch paths already do. This is a behavior change with its own failing test, never mixed into D2.
6. **Q6 — Duplication baseline.** Attribute 3,805 versus 3,798 before refreshing or claiming the refactor improved the gate. Options: owner-led baseline refresh with justification, remove the offending additions, or carry the red baseline explicitly.
7. **Q7 — Vocabulary.** `code reuse`, `adapter pattern`, and `test seam` resolve coarsely. Rule on derived definitions or leave them coarse; no private definitions.
8. **Q8 — NIP-34 predicate (blocks D-X4).** Choose independent construction/signing checks or one canonical syntax predicate with common-mode coupling. Do not reuse the stricter `validate_repo_address`.
9. **Q9 — Case-insensitive experiment dispatch (blocks D8).** Approve case-insensitive `OpenRouter/`, `ollama/`, and `RunPod/` routing or retain exact-prefix behavior.
10. **Q10 — Separate test debt.** Decide whether to run `hkask-tool-invoker` taxonomy tests as a standalone test-hardening task. They are intentionally outside this no-add-only refactor ledger.

---

## 11. Conditional and rejected backlog

| ID | Item | Reason not in the selected critical path | Re-entry condition |
|---|---|---|---|
| D-X1 | Shared graph interaction kernel | Home/cycle decision and policy divergence; C's `hkask-viz-core` suggestion is invalid for the event-graph widget | Q1 approval plus a differential fit/zoom/hit-test matrix |
| D-X2 | Nostr host/secret predicate reconciliation | SSRF-adjacent semantics require Q2 | Q2 ruling and host-set agreement tests |
| D-X3 | Request digest canonicalization | Cross-process intent unknown | Q4 ruling and key-permutation or construction-order tests |
| D-X4 | NIP-34 coordinate predicate | Independent trust-boundary gates; only ten duplicated lines | Q8 approval and differential gate/error tests |
| — | Passphrase generator consolidation | No neutral home; would add CSPRNG deps to `hkask-types` or couple wallet-core to keystore | Approved dependency home and security review |
| — | `hkask-tool-invoker` taxonomy tests | Add-only test work; excluded from this refactor ledger | Separate operator-approved test-hardening task |
| — | Panel tabs / annotation editors | Low-value generic abstraction for four call sites | A concrete repeated behavior/theme change |
| — | Wholesale `embed_with_dimensions` move | Same-named stubs have different semantics | A behavior-identical subset with an independent oracle |
| — | Generic cross-panel steer skeleton / one `ensure_steer` | `hkask_steer::ensure_steer` already is shared; wrappers only supply context | New repeated context behavior, not just prompt prose |
| — | Scenario DTO replacement | Intentional lossy panel projections; no new defect evidence | New evidence that the tolerance caused a defect |
| — | `hkask-won`/interop dedup | Independence is the verification design | Never for protocol-implementation sharing; compile checks only |

---

## 12. Verification log and acceptance checklist

### 12.1 Run in this session

| Check | Result |
|---|---|
| `curator_ping` | ok; regulation store, memory, memory readable |
| `curator_status` | partial/homeostatic; variety deficit 2; no critical alerts; 12 review cards not Done; tool_reliability/context_server_health unmeasured |
| `cargo fmt --all -- --check` | exit 0 |
| `bash kask/scripts/check-clippy.sh` | exit 0 |
| `./script/clippy -p kanban_panel -p media_panel -p nostr_panel -p scenarios_panel -p composition_panel` | exit 0 |
| `bash kask/scripts/test` | exit 0; 4,213 passed, 5 skipped |
| `bash kask/scripts/test -p kanban_panel -p media_panel -p nostr_panel -p scenarios_panel -p composition_panel` | exit 0; 326 passed |
| `bash kask/scripts/check-duplication-ratchet.sh` | exit 1; 3,805 > 3,798, reproduced |
| `cargo metadata --no-deps --offline --format-version 1` | 296 workspace members; 58 scoped packages including the three interop members |
| `cargo nextest list --profile kask --message-format json` over 58 explicit packages | 4,598 discovered tests / 142 suites |
| Scoped jscpd 5.4.0 over the three classes | 585 clones / 7,986 lines; 80 cross-file non-test clones in 41 pairs |
| M1–M6 ancestor checks (`git merge-base --is-ancestor`) | All eight named commits are ancestors of `8369fe5406`; old symbols absent, new symbols present |
| PRAGMA, env, hex/passphrase, graph dependency, dispatch, schema-test, request-generation, and prompt-clause spot-checks | Confirmed as cited in §4–§5; the two plan-C home/count/over-generalization errors were corrected rather than copied |

### 12.2 Not run

Every safety-net pin and mutation check, every per-phase validation command in §7, all post-change clone scans and numstat reconciliations, and every conditional backlog item is **not run**. Baseline green results are not evidence that a proposed refactor compiles or preserves behavior.

### 12.3 Acceptance checklist

| Criterion | Status |
|---|---|
| Scope counts, classes, and exclusions explicit; `wa-read` and the two benchmark crates included | **Pass** — §2 |
| Findings cite `file:line` and anchors; empirical findings cite their oracle | **Pass for the plan** — §3–§5 and the correction evidence in §1.2 |
| Every selected change states behavior preserved/changed, falsifier, and canonical validation command | **Pass as plan; not run** — §5 and §7 |
| Every change names what it replaces/deletes; no add-only production proposal | **Pass as plan** — §5 target map, §9, and D9's explicit test deletion |
| Removal ledger arithmetically balances and requires measured reconciliation | **Pass as estimate** — §9: 780 removed, 730 added, net -50 |
| Test evolution and stale tests are explicit | **Pass as plan** — §6 and D9's named deletions |
| Each phase has a stop condition; structure and behavior are separated | **Pass as plan** — §7; D4/D8/Q5 are explicit behavior changes |
| Honest run/not-run separation | **Pass** — §12.1 and §12.2 |
| Operator decisions surfaced, not silently chosen | **Pass as plan** — §10 Q1–Q10 |

## Appendix A. Scope-unit alignment register

Every active package has one alignment entry; the three named exclusions are listed separately. `K` means "keep: no candidate survived the bounded clone/dependency/depth probes" — it is not a proof of optimal design or a full code review. `S` means supporting Criterion harness; zero unit tests is expected. `D#` points to the selected plan-D phase; `D-X#` points to the conditional backlog. Inspection oracle: root `Cargo.toml:259-322` (kask/MCP), `:292-306` (GPUI), the package paths below, the filesystem census, and nextest discovery.

| Alignment | Packages and inspected paths |
|---|---|
| K — domain/supporting kernel, no selected change | `dme-harness`, `hkask-bridge-ontology`, `hkask-condenser`, `hkask-experimentation`, `hkask-forecast`, `hkask-git-nostr`, `hkask-inference`, `hkask-kanban-nostr`, `hkask-kata-kanban`, `hkask-keystore`, `hkask-lisp`, `hkask-mcp`, `hkask-mcp-test-support`, `hkask-media`, `hkask-memory`, `hkask-nostr-core`, `hkask-regulation`, `hkask-rubric`, `hkask-steer-core`, `hkask-won`, `wa-read` (all under `kask/crates/`) |
| D1 — key PRAGMA constructor | `hkask-storage` (`kask/crates/hkask-storage`), `kask_bridge` (`kask/crates/kask_bridge`) |
| D4 — env parsing | `hkask-mcp-server` (`kask/crates/hkask-mcp-server`, existing helper and its tests); `hkask-mcp-wallet` (`kask/mcp-servers/hkask-mcp-wallet`, three numeric caps only). Bool/context/ranged parsers remain local. |
| D6 / D7 / D9 — wire/hex/schema | `hkask-ipc-wire` (`kask/crates/hkask-ipc-wire`), `hkask-types` (`kask/crates/hkask-types`), `hkask-nostr-signer` (`kask/crates/hkask-nostr-signer`), `hkask-wallet-core` (`kask/crates/hkask-wallet-core`), `hkask-mcp-nostr-client`, `hkask-mcp-nostr-blossom` (`kask/mcp-servers/*`) |
| D8 — experiment dispatch | `hkask-mcp-experimentation` (`kask/mcp-servers/hkask-mcp-experimentation`) |
| D2 / D3 / D11 — panel generation and prompts | `scenarios_panel` (`crates/scenarios_panel`), `kanban_panel` (`crates/kanban_panel`), `media_panel` (`crates/media_panel`), `nostr_panel` (`crates/nostr_panel`), `hkask-panel-ui` (`crates/hkask-panel-ui`) |
| D5 — Nostr publish envelope | `nostr_panel` (`crates/nostr_panel`) |
| D10 — media test setup | `media_panel` (`crates/media_panel`) |
| K — MCP/service, no selected change | `hkask-mcp-corpus`, `hkask-mcp-curator`, `hkask-mcp-kata-kanban`, `hkask-mcp-media`, `hkask-mcp-nostr-relay`, `hkask-mcp-research`, `hkask-mcp-scenarios` (all under `kask/mcp-servers/`) |
| K — GPUI/widget, no selected change | `hkask-viz-core`, `hkask-media-widget`, `hkask-kanban-widget`, `hkask-scenarios-widget`, `composition_panel`, `hkask-steer` (all under `crates/`) |
| D-X1 — conditional graph kernel | `hkask-graph-widget`, `hkask-composition-graph-widget` (`crates/*`); no action before Q1 |
| K — dispatch support, test debt separate | `hkask-tool-invoker` (`crates/hkask-tool-invoker`); Q10 decides a standalone test-hardening task |
| S — Criterion supporting harnesses | `hkask-media-benchmarks`, `hkask-scenarios-benchmarks` (`crates/*`) |
| Named exclusions — independent verification | `won-interop-a`, `won-interop-b`, `won-regtest` (`kask/crates/hkask-won/interop/*`); no production dedup, compile checks only when dependencies change |

Coverage check: 28 top-level library packages (21 K + 2 D1 + 1 D4 + 4 D6/D7/D9) + 11 MCP packages (1 D4 + 2 D6/D7/D9 + 1 D8 + 7 K) + 16 GPUI packages (6 K + 5 panel/UI + 2 D-X1 + 1 tool-invoker + 2 S) + 3 named exclusions = 58. A package appearing in more than one functional row (for example `nostr_panel` in D3 and D5) is one inventory unit, not an extra package.

*End of plan D. Execution requires operator selection, the Q3/Q9 rulings for the affected behavior phases, safety nets, and pathspec commits.*