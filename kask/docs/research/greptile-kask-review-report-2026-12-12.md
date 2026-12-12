# Greptile-assisted comprehensive review report — kask, MCP, GPUI panels

**Date:** 2026-12-12
**Status:** Baseline review complete; remediation not started and requires separate approval.
**Plan:** `kask/docs/research/greptile-kask-review-plan-2026-12-11.md`
**Baseline:** base `b400449a58507cca1fa007197929c2cfd6beabbe`, head `1e4240fe54d72671e413e29fe10e9e1b38b0dbf7` (repository `mdz-axo/zed-kask`, Greptile repository `2969578`).
**Verification tree:** the findings were checked against the full local working tree at `c6270b5c8b`, six commits after the pinned baseline head. A finding is not counted as confirmed merely because Greptile emitted it.

## 1. Executive result

The requested 58-crate review is covered: 14 baseline API reviews plus the CLI real-diff smoke and the API baseline smoke. Every reported finding was normalized through the `code-review` external-review intake and locally verified; CR-4 ran over each unit's verification rows. Only forwarded rows enter the queue.

| Measure | Count |
|---|---:|
| Completed baseline reviews | 14 |
| Smoke reviews (CLI real-diff, API baseline) | 2 |
| Raw provider findings | 138 |
| Locally confirmed | 133 |
| Rejected with local evidence | 5 |
| Unverified | 0 |
| CR-4 forwarded / invalid_confirmed | 133 / 0 |
| Cross-unit duplicates removed | 3 |
| Unique confirmed findings | 130 |
| Scope-adjacent interop finding (recorded, not in production queue) | 1 |
| Confirmed production findings | 129 |
| Already remediated before this report | 5 |
| **Open production remediation items** | **124** |

Provider severity is metadata, not local severity: raw P1 = 85 (80 confirmed), raw P2 = 53 (53 confirmed). After deduplication and the scope exclusion, the open queue is 72 P1 and 52 P2. Full-set local verification confirmed 133 of 138 findings (96.4%); the five false positives all came from baseline add-diffs omitting root manifests or non-code fixtures. This is a complete census of the returned findings, not a sample-based precision claim.

No finding was auto-applied. No provider score or confidence was used as a verdict. No secrets, database files, media, or user data were sent; baseline diffs contain only tracked `.rs` and `Cargo.toml` files.

## 2. Execution shape and cost

The plan's 28-unit shape was consolidated into 14 baseline reviews to reduce latency while preserving every path. C4 was split into C4A/C4B (2,826,760 bytes), C5 into C5A/C5B (2,927,662 bytes), and C6 into C6A/C6B (2,919,871 bytes). The final total is 18,926,775 diff bytes; the largest single review is 2,237,215 bytes, below the 2,500,000-byte split threshold and the API's 3,000,000-byte hard limit. Reviews ran sequentially because concurrent same-head submissions cancel one another; six cancelled attempts were each superseded by a completed review of the same unit and spent no credits. A transient 401 during polling was recovered by the CLI's OAuth refresh and did not lose a review.

| Unit | Executed scope (original units) | Tier | Review id | Diff bytes | Findings | Confirmed | Rejected | Credits |
|---|---|---|---|---:|---:|---:|---:|---:|
| A1 | `kask_bridge` core (A1) | Apex | `0fd224e2-0714-4e7d-8547-96c98dbfbefc` | 384,716 | 9 | 9 | 0 | 10 |
| A2 | `hkask-won`, wallet core/server (A2) | Apex | `616df4d4-d030-4218-b4ee-c44b90e93fdf` | 641,257 | 11 | 9 | 2 | 10 |
| P1 | remaining `kask_bridge` (P1) | Plus | `fa8b9cb8-b958-45e1-a983-3a9c502fddc5` | 1,755,556 | 11 | 11 | 0 | 3 |
| P2 | `hkask-mcp`, server, test-support (P2) | Plus | `c0b4155d-9e86-45f2-86e3-16d516b98d36` | 465,606 | 8 | 7 | 1 | 3 |
| C1A | keystore/storage/types/ipc-wire/regulation/lisp/rubric (P3+B1) | Plus | `0623cd49-1470-4bf0-af1b-f6fdfaa777cd` | 2,237,215 | 13 | 13 | 0 | 3 |
| C1B | memory/condenser/inference/dme/wa-read/steer-core (B2+B7+B14 part) | Base | `7379db21-89ab-4253-85f7-6f17ace91092` | 1,410,823 | 5 | 5 | 0 | 1 |
| C2 | `hkask-mcp-media` (P4+P5) | Plus | `df4509b1-ce70-4679-916d-54be3d1d0434` | 1,946,153 | 11 | 11 | 0 | 3 |
| C3 | `hkask-mcp-corpus` (P6+P7) | Plus | `25c245b8-7d6a-41b4-8829-483bde2f7abb` | 1,411,156 | 24 | 24 | 0 | 3 |
| C4A | research + curator (P8+P9) | Plus | `cc2ed91f-4c68-45be-b1c4-4eba6aafff11` | 1,638,948 | 9 | 9 | 0 | 3 |
| C4B | Nostr core/signer/git/kanban/client/relay/blossom (P10+B4) | Plus | `a29994dc-a3a6-4e55-81fa-a4740d51d02f` | 1,187,812 | 6 | 6 | 0 | 3 |
| C5A | ontology/forecast/media/experimentation (B3+B6) | Base | `8a6ce0a0-cade-43e0-8fbf-43d840daeaba` | 1,561,192 | 4 | 3 | 1 | 1 |
| C5B | kata-kanban + MCP + scenarios (B5+B15) | Base | `1fc868b0-2f52-45cd-beb3-6b258359ad8f` | 1,366,470 | 3 | 3 | 0 | 1 |
| C6A | media_panel, media-widget, nostr_panel (B8+B10+B9 part) | Base | `9ba88e17-e6e4-48cb-b1fb-fe227176998d` | 1,929,246 | 7 | 7 | 0 | 1 |
| C6B | panel-ui, scenarios/kanban/composition panels and widgets, graph, steer, tool-invoker (B9+B11–B14) | Base | `59e13326-5994-4ccd-8fcf-186d8f20d622` | 990,625 | 7 | 7 | 0 | 1 |
| **Baseline total** | | | | **18,926,775** | **128** | **124** | **4** | **46** |

Smoke reviews: CLI real-diff (7 confirmed, 1 credit; the CLI envelope is `cli-smoke.json` and carries no review id) and API baseline `dbe768c6-0fcb-4b04-a09b-ef67acf925b5` for `crates/hkask-panel-ui` (2 confirmed, 1 rejected, 1 credit). Total campaign spend is **48 of the approved 80 credits**; 32 remain. Cancelled/SKIPPED attempts were not charged.

## 3. Coverage

The frozen manifest contains 28 units and 780 in-scope code files. The executed union matches it exactly: 780 target files, 780 union files, zero omissions and zero extras. `kask/crates/hkask-won/interop/*`, `crates/hkask-media-benchmarks`, and `crates/hkask-scenarios-benchmarks` are inventory/compile-smoke only, not production review targets. A2's parent directory included the interop harness in its diff; its one confirmed finding (`366281387`, valid cooperative settlements rejected) is retained as scope-adjacent evidence but excluded from the production queue.

Uncommitted edits at execution were excluded by construction because diffs came from `git archive` at the pinned head. The six later commits are outside the baseline; every confirmed finding was nevertheless re-read in the current tree before being queued.

## 4. Rejected findings (5)

| Finding | Location | Reason rejected |
|---|---|---|
| `366233938` | `crates/hkask-panel-ui/Cargo.toml:2` | Root workspace declares the crate, inherited version, and `hkask_panel_ui` dependency; `cargo test -p hkask-panel-ui` passed 3 tests. The add-diff omitted the root manifest. |
| `366281379` | `kask/crates/hkask-wallet-core/Cargo.toml:3` | Root `Cargo.toml` workspace members and `[workspace.package]`/`[workspace.dependencies]` supply the inherited values; no `kask/Cargo.toml` is required. |
| `366281380` | `kask/crates/hkask-won/src/schema.rs:4` | All eight referenced schema files and `kask/crates/hkask-mcp-server/build_support/tool_names.rs` exist and are tracked. |
| `366314621` | `kask/crates/hkask-mcp-server/src/nostr_transport.rs:449` | The TLS fixtures exist and are tracked; they were omitted by the `.rs`/`Cargo.toml` diff filter. |
| `366445021` | `kask/crates/hkask-bridge-ontology/build.rs:144` | The pinned baseline tracks 91 files under `sources/`, including `SOURCES.lock` and the vocabularies; they were omitted by the diff filter. |

## 5. Deduplication and prior remediation

Three P1 findings appeared in both A1 and P1 and are counted once (A1's copy retained):

| Duplicate | Canonical finding | Same claim |
|---|---|---|
| P1 `366255431` | A1 `366303081` | `wallet_runtime.rs:385` — queued wallet call loses its grant; also corroborates A1 `366303082` on the closed reply. |
| P1 `366255432` | A1 `366303084` | `wallet_runtime.rs:230` — transient unlock failure is cached as a locked server. |
| P1 `366255433` | A1 `366303083` | `wallet_approval.rs:981` — WoN approval uses the pre-dialog policy. |

SR-2026-001…017 and refactor plan D were supplied as review context, with instructions not to re-report them without new evidence. Local verification against the post-remediation tree is the second filter: findings that merely restated a fixed SR/D item did not reproduce. Residuals are distinct mechanisms, not double-counts — for example A1 `366303085` is the cross-process spend-ledger race after SR-2026-004's restart persistence fix, and A1 `366303083` is the stale post-dialog WoN policy after SR-2026-003's cap enforcement.

Five confirmed findings were already remediated before this report:

| Finding | Remediation |
|---|---|
| `50851638-0` | Tool-specific wallet authority in `wallet_tool_authorized` (`d1b94b21f7`). |
| `50851638-1` | Canonical envelope unwrapping before returning proxied wallet responses (`d1b94b21f7`). |
| `50851638-2` | Spend-ledger persistence and release under one named lock guard (`d1b94b21f7`). |
| `50851638-3` | Store-level `File::lock` serializing Blossom mutation across handles/processes (`d1b94b21f7`). |
| `50840440-2` | Stale plan totals corrected in the concurrent working tree. |

The remediation commit's validation is recorded in `/tmp/greptile-kask/kask-test-final.log` (4,276 passed, 5 skipped) and `/tmp/greptile-kask/check-clippy-final.log` (canonical clippy gate OK); the session also reports `cargo fmt --all -- --check` rc 0. This review pass made no code change and did not rerun the suite.

## 6. Remediation queue — grouped by root cause

Each group names the shared failure mechanism, representative local evidence, the falsifier that would disprove the group's premise, and the validation that would prove a fix. The complete open-item list follows in §7; every item has local verbatim evidence and an observation in its unit's `verification.json`, and all 124 are CR-4 forwarded rows. Remediation is **not** approved by this report.

| Group | Root cause and members | Local evidence / falsifier | Validation that would prove a fix |
|---|---|---|---|
| R1 Wallet authority and spend lifecycle (A1 9, A2 8, CLI smoke 2) | Grants are dropped or widened across queues; spend/recovery state is not atomic or shared. Evidence: `wallet_runtime.rs:385`, `wallet_approval.rs:54`, `settlement.rs:282`, `engine.rs:1623`, `config.rs:71`. **Falsifier:** a queued call after revocation is refused; a failed payment releases its reservation; two editors cannot jointly exceed the cap. | Targeted wallet/settlement suites with revocation, failure, and two-process barriers; `bash kask/scripts/test -p kask_bridge -p hkask-wallet-core -p hkask-mcp-wallet -p hkask-won`. |
| R2 IPC lifecycle, rotation, provenance (P1 8, P2 7) | Reconnect/handshake/shutdown paths lose lifecycle guarantees; rotation and private inference can cross boundaries. Evidence: `runtime.rs:1628`, `inference_embedding.rs:38`, `passphrase_rotation.rs:349`, `memory/ingest.rs:145`, `context_injector.rs:675`, `nostr_dm.rs:512`. **Falsifier:** no duplicate child after a slow start, no public route for private tagging, and rotated credentials invalidate old overrides. | Reconnect/rotation integration tests plus `bash kask/scripts/test -p kask_bridge -p hkask-mcp -p hkask-mcp-server`. |
| R3 Decision semantics and store maintenance (C1A 13, C1B 5) | Fingerprints, thresholds, priorities, and maintenance leases do not preserve their stated semantics. Evidence: `dampener.rs:182`, `validate.rs:408`, `rotation.rs:373`, `maintenance.rs:136`, `hkask_inference.rs:863`, `edit.rs:448`. **Falsifier:** two domains no longer suppress each other, advisory unknowns remain advisory, and a maintenance run cannot race an active writer. | Regulation/rubric/storage/memory suites and targeted mutation tests; `bash kask/scripts/test -p hkask-regulation -p hkask-rubric -p hkask-storage -p hkask-memory -p hkask-inference`. |
| R4 Media admission, cancellation, resource lifetime (C2 11) | Read-root changes are not re-applied; remote/data URL paths bypass their intended loaders; temp files and unbounded reads survive cancellation. Evidence: `hkask_mcp_media.rs:743`, `tools/layers/store.rs:308`, `faces.rs:111`, `tools/audio.rs:280`, `voice_encoder.rs:64`. **Falsifier:** a removed root is unreadable after restart, remote layers use a snapshot, and cancelled operations leave no temp files. | Media tests with root removal, remote fixtures, cancellation, and two-writer races; `bash kask/scripts/test -p hkask-mcp-media`. |
| R5 Corpus publication, identity, parser/embedding fidelity (C3 24) | Ephemeral/durable publication is not atomic; QA identity and source pins are incomplete; parser and embedding paths lose fidelity. Evidence: `index.rs:191`, `tools/corpus.rs:372`, `tools/document.rs:592`, `services/qa_grounding.rs:325`, `backend/xlsx.rs:66`, `compose.rs:310`. **Falsifier:** re-chunking removes stale passages, `output == db_path` is refused, quoted charsets decode correctly, and a nonexistent primary chunk cannot pass grounding. | Corpus pipeline tests including shortened re-chunk, DB alias refusal, quoted-charset fixture, and model-migration fixtures; `bash kask/scripts/test -p hkask-mcp-corpus`. |
| R6 Research/curator concurrency and Nostr correctness (C4A 9, C4B 6) | Status/read checks precede writes; semantic use does not refresh; relay sync advances shared positions and lowercases case-sensitive URLs. Evidence: `research/runs.rs:182`, `tools_write.rs:312`, `hkask_mcp_curator.rs:846`, `nostr-relay/src/sync.rs:62`, `hkask-nostr-signer/src/sign.rs:1141`. **Falsifier:** two concurrent finishes yield one success; an excluded answer_box is omitted; per-relay sync retains outage notes. | Concurrent ledger/memory tests and two-relay sync fixtures; `bash kask/scripts/test -p hkask-mcp-research -p hkask-mcp-curator -p hkask-nostr-signer -p hkask-mcp-nostr-relay`. |
| R7 Experiment, kanban, scenario integrity (C5A 3, C5B 3) | Budget accounting differs between writers; creation bypasses WIP; mermaid directives and project subjects can change identity. Evidence: `experimentation/src/store.rs:982`, `kanban/mermaid.rs:152`, `kanban/service_impl/service.rs:846`, `hkask_mcp_scenarios.rs:248`. **Falsifier:** dispatch plus fitness cannot exceed `max_runs`, task creation honors WIP, newline names cannot alter the Done gate, and a mismatched subject is refused. | Experiment budget/seal tests, kanban capacity/export round-trips, and scenario subject tests; `bash kask/scripts/test -p hkask-experimentation -p hkask-kata-kanban -p hkask-mcp-kata-kanban -p hkask-mcp-scenarios -p hkask-bridge-ontology`. |
| R8 Panel/widget stale state, cancellation, graph integrity (C6A 7, C6B 7, panel smoke 2) | Async responses outlive their target; editors/forms survive selection changes; private text and invented probabilities enter saved graphs; graph algorithms use the wrong direction. Evidence: `nostr_zap_view.rs:259`, `nostr_dm_view.rs:201`, `media_viewer/gallery.rs:140`, `scenarios_panel.rs:375`, `builder.rs:141`, `propagate.rs:31`, `layout.rs:294`, `hkask_panel_ui.rs:45`. **Falsifier:** switching target cancels/ignores old work, A's annotation cannot save against B, private blocks never reach `graph.yaml`, missing marginals stay unknown, and barycenter ordering uses neighbor positions. | Panel lifecycle tests with deterministic stale-response fixtures, privacy round-trips, and graph propagation/layout tests; `bash kask/scripts/test -p media_panel -p nostr_panel -p scenarios_panel -p composition_panel -p kanban_panel -p hkask-graph-widget -p hkask-composition-graph-widget -p hkask-media-widget -p hkask-panel-ui`. |

## 7. Open findings by unit (124)

Severity is the provider's raw severity, retained as metadata. `verification.json` in each unit directory carries the local verbatim evidence and observation; smoke evidence is in `cli-smoke-verification.json` and `baseline-panel-ui/verification.json`.
### A1

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366303081 | P1 | `kask/crates/kask_bridge/src/wallet_runtime.rs:385` | Revoked wallet calls still proceed |
| 366303082 | P1 | `kask/crates/kask_bridge/src/wallet_runtime.rs:318` | Canceled wallet calls still run |
| 366303083 | P1 | `kask/crates/kask_bridge/src/wallet_approval.rs:981` | Confirmation uses outdated limits |
| 366303084 | P1 | `kask/crates/kask_bridge/src/wallet_runtime.rs:230` | Temporary failures keep wallets locked |
| 366303085 | P1 | `kask/crates/kask_bridge/src/wallet_approval.rs:54` | Editors keep separate spend counts |
| 366303086 | P1 | `kask/crates/kask_bridge/src/wallet_runtime.rs:326` | Failed payments consume daily allowance |
| 366303087 | P2 | `kask/crates/kask_bridge/src/wallet_runtime.rs:258` | Secret copies escape wiping |
| 366303088 | P2 | `kask/crates/kask_bridge/src/wallet_runtime.rs:191` | Locked status reports wrong settings |
| 366303089 | P2 | `kask/crates/kask_bridge/src/mcp_servers/env.rs:219` | Fallback repeats timed-out keychain reads |

### A2

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366281381 | P1 | `kask/crates/hkask-won/src/settlement.rs:282` | Invalid signatures pass verification |
| 366281382 | P1 | `kask/crates/hkask-won/src/settlement.rs:105` | One key fills two roles |
| 366281383 | P1 | `kask/mcp-servers/hkask-mcp-wallet/src/engine.rs:1623` | Confirmed tokens can disappear |
| 366281384 | P1 | `kask/mcp-servers/hkask-mcp-wallet/src/engine/recovery.rs:64` | Crashes leave invoices blocked |
| 366281385 | P1 | `kask/mcp-servers/hkask-mcp-wallet/src/engine.rs:719` | One mint blocks all recovery |
| 366281386 | P2 | `kask/mcp-servers/hkask-mcp-wallet/src/engine/recovery.rs:58` | Older payments never get checked |
| 366281388 | P2 | `kask/crates/hkask-won/src/settlement.rs:660` | Panic tests hide panics |
| 366281389 | P2 | `kask/crates/hkask-wallet-core/src/bolt11.rs:72` | Mixed-case invoice prefixes fail |

### P1

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366255427 | P1 | `kask/crates/kask_bridge/src/inference_embedding.rs:38` | Private tagging can leave locally |
| 366255428 | P1 | `kask/crates/kask_bridge/src/passphrase_rotation.rs:349` | Rotation leaves old overrides active |
| 366255429 | P1 | `kask/crates/kask_bridge/src/passphrase_rotation.rs:398` | Missing databases hide rotation backups |
| 366255430 | P1 | `kask/crates/kask_bridge/src/goals.rs:395` | Goals miss store recovery |
| 366255434 | P2 | `kask/crates/kask_bridge/src/memory/ingest.rs:145` | Memory drops embedding producer names |
| 366255435 | P2 | `kask/crates/kask_bridge/src/context_injector.rs:675` | Artifacts become trusted memory |
| 366255436 | P2 | `kask/crates/kask_bridge/src/inference_socket.rs:65` | Socket discovery misses fallback directory |
| 366255437 | P2 | `kask/crates/kask_bridge/src/nostr_dm.rs:512` | Older messages never sync |

### P2

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366314617 | P1 | `kask/crates/hkask-mcp/src/runtime.rs:1628` | Slow starts launch extra children |
| 366314618 | P1 | `kask/crates/hkask-mcp/src/runtime.rs:1061` | Helpers survive server shutdown |
| 366314619 | P1 | `kask/crates/hkask-mcp/src/runtime.rs:1117` | Handshake stalls skip retries |
| 366314620 | P1 | `kask/crates/hkask-mcp/tests/reconnect_integration.rs:842` | Death checks wait for life |
| 366314622 | P1 | `kask/crates/hkask-mcp-server/src/loopback_announcement.rs:100` | Listener announcements race |
| 366314623 | P2 | `kask/crates/hkask-mcp-server/src/server/validation.rs:1110` | Growing files bypass read caps |
| 366314624 | P2 | `kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:238` | Macro example does not compile |

### C1A

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366400767 | P1 | `kask/crates/hkask-regulation/src/dampener.rs:182` | Unrelated concerns get dropped |
| 366400768 | P2 | `kask/crates/hkask-regulation/src/cybernetics_loop/directive.rs:101` | Priority does not change credits |
| 366400769 | P1 | `kask/crates/hkask-rubric/src/validate.rs:408` | Advisory unknowns block acceptance |
| 366400770 | P1 | `kask/crates/hkask-rubric/src/validate.rs:620` | Threshold checks can be skipped |
| 366400771 | P1 | `kask/crates/hkask-rubric/src/validate.rs:366` | Anchored ratings lose partial credit |
| 366400772 | P2 | `kask/crates/hkask-rubric/src/validate.rs:404` | Known failures look unresolved |
| 366400773 | P2 | `kask/crates/hkask-rubric/src/validate.rs:212` | Review history can contradict itself |
| 366400774 | P1 | `kask/crates/hkask-storage/src/rotation.rs:373` | Failed exports block retries |
| 366400775 | P1 | `kask/crates/hkask-storage/src/bin/purge_orphaned_vectors.rs:114` | Maintenance admits active writers |
| 366400776 | P1 | `kask/crates/hkask-storage/src/core/connection.rs:955` | Symlinks split one database pool |
| 366400777 | P1 | `kask/crates/hkask-storage/src/core/connection.rs:510` | Fresh database opens can fail |
| 366400778 | P1 | `kask/crates/hkask-storage/src/embeddings.rs:1058` | Prefix reads mix unrelated records |
| 366400779 | P2 | `kask/crates/hkask-keystore/src/keychain.rs:684` | Credential retries reuse stale sessions |

### C1B

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366341243 | P1 | `kask/crates/dme-harness/src/edit.rs:448` | Invalid triggers poison model weights |
| 366341244 | P1 | `kask/crates/hkask-inference/src/hkask_inference.rs:863` | Direct chat drops tools |
| 366341245 | P2 | `kask/crates/hkask-memory/src/maintenance.rs:136` | Maintenance skips timestamp ties |
| 366341246 | P2 | `kask/crates/wa-read/src/main.rs:363` | Edited messages show old text |
| 366341247 | P2 | `kask/crates/hkask-condenser/src/spillover.rs:261` | Line indexes exceed the budget |

### C2

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366407026 | P1 | `kask/mcp-servers/hkask-mcp-media/src/hkask_mcp_media.rs:743` | Removed roots stay readable |
| 366407027 | P1 | `kask/mcp-servers/hkask-mcp-media/src/tools/voice.rs:465` | Deleted voice matches return |
| 366407028 | P1 | `kask/mcp-servers/hkask-mcp-media/src/transcript_store.rs:329` | Deleted sources keep new links |
| 366407029 | P1 | `kask/mcp-servers/hkask-mcp-media/src/tools/layers/store.rs:308` | Remote recordings cannot open |
| 366407030 | P1 | `kask/mcp-servers/hkask-mcp-media/src/tools/gallery.rs:1025` | Inline images are refused |
| 366407031 | P1 | `kask/mcp-servers/hkask-mcp-media/src/faces.rs:111` | Face scans can exhaust memory |
| 366407032 | P2 | `kask/mcp-servers/hkask-mcp-media/src/transcript_pass.rs:414` | Paragraph breaks cross windows |
| 366407033 | P2 | `kask/mcp-servers/hkask-mcp-media/src/tools/fetch_image.rs:126` | Image cache writers collide |
| 366407034 | P2 | `kask/mcp-servers/hkask-mcp-media/src/tools/audio.rs:280` | Temporary media files accumulate |
| 366407035 | P2 | `kask/mcp-servers/hkask-mcp-media/src/voice_encoder.rs:64` | Downloads hold shared media slots |
| 366407036 | P2 | `kask/mcp-servers/hkask-mcp-media/src/tools/gallery.rs:709` | Search repeats the same photo |

### C3

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366416408 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/tools/document.rs:592` | Selected pages are ignored |
| 366416409 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/tools/document.rs:65` | Failed OCR enters search |
| 366416410 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/index.rs:321` | Removed text stays searchable |
| 366416411 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/index.rs:191` | Failed updates hide passages |
| 366416412 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/tools/semantic.rs:279` | Large corpora cannot embed |
| 366416413 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/services/convert/format.rs:102` | Quoted charsets are ignored |
| 366416414 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/backend/xlsx.rs:66` | Large spreadsheet numbers change |
| 366416415 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/services/assertions.rs:338` | Failed writes look successful |
| 366416416 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/services/prompt_builder.rs:303` | Question types are omitted |
| 366416417 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/services/qa_grounding.rs:325` | QA sources can be wrong |
| 366416418 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/tools/corpus.rs:372` | QA output replaces its database |
| 366416419 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/compose.rs:495` | Style scores mix models |
| 366416420 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/tools/calibration.rs:444` | Export reads outside its roots |
| 366416421 | P1 | `kask/mcp-servers/hkask-mcp-corpus/src/tools/calibration.rs:507` | Exports delete active work |
| 366416422 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/services/convert.rs:425` | Structured output loses native pages |
| 366416423 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/ocr/decimation.rs:192` | Books fill memory before OCR |
| 366416424 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/compose.rs:275` | Available examples are missed |
| 366416425 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/compose.rs:310` | Author names overlap |
| 366416426 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/services/prompt_builder.rs:384` | QA context mixes embedding models |
| 366416427 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/services/qa_grounding.rs:783` | Source version pins are unchecked |
| 366416428 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/services/qa_adjudication.rs:225` | Reviews outlive their passage text |
| 366416429 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/tools/corpus.rs:388` | QA batches reuse entity names |
| 366416430 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/tools/semantic.rs:526` | Failed retries are not counted |
| 366416431 | P2 | `kask/mcp-servers/hkask-mcp-corpus/src/backend/xlsx.rs:24` | Unreadable sheets disappear |

### C4A

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366428379 | P1 | `kask/mcp-servers/hkask-mcp-research/src/research/runs.rs:182` | Runs can finish twice |
| 366428380 | P1 | `kask/mcp-servers/hkask-mcp-curator/src/tools_write.rs:312` | Conflicting memories can both land |
| 366428381 | P1 | `kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:1782` | One memory gets two replacements |
| 366428382 | P1 | `kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:846` | Semantic use never refreshes memories |
| 366428383 | P1 | `kask/mcp-servers/hkask-mcp-research/src/hkask_mcp_research.rs:517` | Blocked sources still supply answers |
| 366428384 | P2 | `kask/mcp-servers/hkask-mcp-research/src/research/page_text.rs:331` | Long pages are silently cut |
| 366428385 | P2 | `kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:758` | Closer memories get skipped |
| 366428386 | P2 | `kask/mcp-servers/hkask-mcp-curator/src/types.rs:47` | Backfill eligibility is misstated |
| 366428387 | P2 | `kask/mcp-servers/hkask-mcp-curator/src/types.rs:227` | Incident identity is misstated |

### C4B

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366439964 | P1 | `kask/mcp-servers/hkask-mcp-nostr-blossom/src/http.rs:634` | Canceled uploads leave files behind |
| 366439965 | P1 | `kask/mcp-servers/hkask-mcp-nostr-relay/src/sync.rs:62` | Full sync pages lose notes |
| 366439966 | P1 | `kask/mcp-servers/hkask-mcp-nostr-relay/src/sync.rs:318` | Recovering relays skip notes |
| 366439967 | P2 | `kask/mcp-servers/hkask-mcp-nostr-relay/src/sync/state.rs:183` | Backfill pages grow unchecked |
| 366439968 | P1 | `kask/crates/hkask-nostr-signer/src/sign.rs:913` | Replies tag the wrong author |
| 366439969 | P1 | `kask/crates/hkask-nostr-signer/src/sign.rs:1141` | Distinct relay paths get merged |

### C5A

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366445022 | P1 | `kask/crates/hkask-experimentation/src/store.rs:982` | Run limits disagree |
| 366445023 | P1 | `kask/crates/hkask-experimentation/src/store.rs:1234` | Closed experiments still accept seals |
| 366445024 | P2 | `kask/crates/hkask-bridge-ontology/src/disambiguation.rs:212` | Unrelated words earn matching points |

### C5B

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366450048 | P1 | `kask/crates/hkask-kata-kanban/src/kanban/mermaid.rs:152` | Board verification rule disappears |
| 366450049 | P1 | `kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:846` | New tasks bypass capacity |
| 366450050 | P1 | `kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs:248` | Project subjects get mixed |

### C6A

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366455172 | P1 | `crates/nostr_panel/src/nostr_viewer/lists.rs:75` | Event mutes disappear |
| 366455173 | P1 | `crates/nostr_panel/src/nostr_zap_view.rs:259` | Payments outlive their target |
| 366455174 | P1 | `crates/nostr_panel/src/nostr_dm_view.rs:201` | Wrong conversation stays visible |
| 366455175 | P1 | `crates/media_panel/src/media_viewer/gallery.rs:140` | Annotations reach the wrong asset |
| 366455176 | P2 | `crates/nostr_panel/src/nostr_viewer.rs:788` | Late threads change tabs |
| 366455177 | P2 | `crates/nostr_panel/src/nostr_viewer.rs:898` | Images block the editor |
| 366455178 | P1 | `crates/hkask-media-widget/src/video_decoder.rs:1226` | Stalled video cannot stop |

### C6B

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366460306 | P1 | `crates/scenarios_panel/src/scenarios_panel.rs:375` | Confirmation targets the wrong project |
| 366460307 | P2 | `crates/composition_panel/src/builder.rs:171` | New aliases reject valid builds |
| 366460308 | P2 | `crates/composition_panel/src/composition_panel.rs:753` | Resume copies the wrong decision |
| 366460309 | P2 | `crates/hkask-graph-widget/src/propagate.rs:31` | Unknown forecasts become zero |
| 366460310 | P2 | `crates/kanban_panel/src/fetch.rs:404` | Task comments stop updating |
| 366460311 | P2 | `crates/composition_panel/src/builder.rs:141` | Private metadata reaches saved graphs |
| 366460312 | P2 | `crates/hkask-composition-graph-widget/src/layout.rs:294` | Graph ordering ignores connected nodes |

### CLI-SMOKE

| Finding | Severity | Location | Title |
|---|---|---|---|
| 50840440-1 | P2 | `kask/crates/kask_bridge/src/mcp_servers/tests.rs:1442` | Wallet reads escape the check |
| 50840440-0 | P2 | `kask/mcp-servers/hkask-mcp-wallet/src/config.rs:71` | Disabled mainnet triggers warnings |

### PANEL-SMOKE

| Finding | Severity | Location | Title |
|---|---|---|---|
| 366233939 | P1 | `crates/hkask-panel-ui/src/hkask_panel_ui.rs:45` | Actions miss other splits |
| 366233940 | P2 | `crates/hkask-panel-ui/src/hkask_panel_ui.rs:87` | Test matches its own assertions |


## 8. Residual risk and verification limits

- **Static, source-verified baseline.** Every finding was checked against local source, but no exploit, fund movement, network stall, or UI race was executed for this report. The queue's validation column names the tests that would settle each mechanism. Dynamic behavior remains `not_checked` until those tests exist and run.
- **Baseline-diff context is incomplete by construction.** Five false positives were all artifacts of omitted manifests/fixtures. Other findings could still depend on files outside the slice; the local whole-tree read is the control, and no provider claim was accepted without it.
- **Pinned head is not current HEAD.** The baseline is `1e4240fe…`; the working tree is six commits later at `c6270b5c8b`. Findings were verified in the current tree, but new defects introduced after the pinned head are outside this review's coverage.
- **Interop is recorded, not queued.** The one interop finding (`366281387`) is outside the production review target and needs the protocol-conformance harness, not a production fix task.
- **Severity adjudication remains.** Raw P1/P2 labels are not the `code-review` Blocker/Should-fix classes. Each group must pass local adjudication, including the critical-path and waiver rules, before a fix is scheduled.
- **No efficacy claim.** No provider-vs-provider or tier-vs-tier comparison was made; the counts describe this run only.

## 9. Artifacts

- Frozen manifest and coverage: `/tmp/greptile-kask/manifest.json`, `batch-manifest.json`, `remaining-manifest.json`, `target-code.txt`, `union-code.txt`.
- Per-unit requests, diffs, reviews, verification rows, and CR-4 environments: `/tmp/greptile-kask/units/<unit>/`.
- Smoke artifacts: `/tmp/greptile-kask/cli-smoke.json`, `cli-smoke-verification.json`, `baseline-panel-ui/`.
- Deduplicated open set: `/tmp/greptile-kask/open-findings.json` (124 rows) and `open-findings-table.md`.
- Queue runner and logs: `/tmp/greptile-kask/run_unit.sh`, `queue.log`, `queue2.log`, `queue3.log`.

The skill-level reification is the provider-neutral external-review intake in `.agents/skills/code-review/SKILL.md` and `kask/registry/templates/code-review/code-review-external-intake.j2`; no separate `grep-greptile` skill is needed for this run.
