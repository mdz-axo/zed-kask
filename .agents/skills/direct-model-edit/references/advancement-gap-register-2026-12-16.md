# DME Advancement Program — gap register (2026-12-16)

Base: `7cbb7b8628`; applied on top of the current tree (HEAD `f8e4a204ca` at
recording time). The register follows the brief's G1–G10 order. Every probe
below is format/liveness evidence, not efficacy evidence. No
`experiment_propose`, variant registration, seal, fitness record or selection
was called.

Evidence root: `~/Documents/zk-data/skills/direct-model-edit/advancement-2026-12-16/`.
Research run for the recency/Ollama re-check: `843cea6f22d01cd1`.

## Register

| Gap | Disposition | Closure evidence / next falsifier |
|---|---|---|
| G1 serving-mode truth | **closed-with-evidence** | `probe` writes `enable_thinking_requested`, a distinct `enable_thinking_applied` (boolean or `"unresolved"`) and the A/B render hashes. `resolve_applied_mode` is the only derivation; unresolved/mismatched modes refuse mode-sensitive gates (`M1`–`M4` cases plus a jq-derived test). A boolean applied value means the render depends on the flag and the value follows the template's documented `enable_thinking` contract — a named semantic assumption, not a second observation. Live Nanbeige rows show requested false, applied false, `template_sensitive: true` with different requested/alternate hashes. |
| G2 gate integrity | **closed-with-evidence** | `dme-harness gate --gate <g> --input role=path … --out <receipt> [--env-out <env>]` runs `dme-measure.jq` and the Lisp form; `gate --verify` re-hashes inputs, form, measuring module, env and result. Tests fail on a hand-edited env, changed rows, wrong-summary rows, and an unresolved mode. Real DME-0 receipts: `gate/dme0-scale-{0,1,2}.receipt.json`; `gate --verify` returned `verified`. |
| G3 conformance producer / DME-1S | **closed-with-evidence** | `conformance` labels rows from `conformance_arm`, validates same ids/seeds/gold/caps, computes shares, and runs `dme-1s.lisp`. Rule `correct_complete-v1` is explicit, novel/exploratory and provenance-bearing; missing/mismatched arms are refused. Tests cover unlock/present routes and missing labels. |
| G4 capture/runtime verification | **closed-with-evidence** | In-tree tests: 801/2501-token chunk bookkeeping → 802/2502-token live captures with 8 rows per prompt, one prompt+step row per site/layer and exact `rows*row_elements*4` bytes; duplicate ids, unsafe names, callback failure, failed-receipt non-consumability; adapter load/path/scale 0/1/2 receipts; byte-level direct/adapter comparison on F16/BF16/Q8_0. The 2026-12-17 follow-up adds adapter-aware capture with manifest adapter bindings, load-once/free-before-model lifetime, and `verify-adapter-capture` checks for model/prompt/seed/cap/token-source/adapter bindings, byte-identical inputs and the tensor-computed delta; rank-2 layout, wrong hash/scale, mismatched bindings, duplicate rows, failed/incomplete receipts, wrong geometry and vacuous scales are tested. Live long capture: `capture/nanbeige43-long/` (manifest `367632b3…`, status ok, 16 rows, `prompt_binding: unbound_manual`). Runtime receipts: `adapter/nanbeige43-l15-ffn-down.adapter-receipt.json`, `matrix/{gemma4-l0-ffn-down,bonsai-l0-ffn-down,inkling-l0-attn-output}.adapter-receipt.json`; each is `runtime_verified` with scales `[0,1,2]` and scale-0 omission. |
| G5 probe/capture token parity | **closed-with-evidence** | `probe` records `rendered_prompt_tokens`, `rendered_prompt_token_ids` and `rendered_prompt_token_ids_sha256`; `export-prompts` exports them with prompt/seed/cap/config hash (and refuses rows without token ids); `verify-prompts` and capture fail on any changed field/hash. `dme-measure.jq` keeps the token-id arrays out of the run facts and pairs runs on the token-id hash as well as the prompt hash, so a compared run cannot silently use a different token sequence. Capture requires `--probe-rows` for parity rows and re-verifies against the measured rows, so substituting ids and recomputing the hash still fails; manual rows require the explicit `--allow-unbound-prompts` route. Live: `prompts/parity-verification.json` and `capture/parity/` (`token_source: probe_token_ids`, `prompt_binding: probe_rows_verified`, status ok, 520 rows, manifest `7e318357…`). The earlier local-tokenizer mismatch (67 vs 63) is now bypassed by construction and covered by a fail-closed test. |
| G6 `convert` end-to-end | **closed-with-evidence** | Real EmbeddingGemma-2 vectors (`matrix/embeddings.f32`, 2×768, model released 2026-10-06) + the admitted parity capture. Dense path: u/k/covdiag hashes verified, pre-emit refused `DME-2` at 0.792%. Columns path: `columns.txt` sha `7c50363b…`, capture/manifest hashes verified, pre-emit `ACCEPT`, projection 196,608 / 4,169,800,704. Hash ledger: `matrix/convert-hash-verification.txt`; results under `matrix/convert-{dense,columns}-out/`. Format/instrument only. |
| G7 Ollama measurement path | **blocked-with-named-capability-gap** | Ollama 0.40.21: `ollama create` with `ADAPTER` exits 1 with `LoRA adapters are no longer supported`; official Modelfile reference no longer lists `ADAPTER`; `FROM` GGUF import and `/api/chat` work, but the response has no `generation_settings`, adapter id/scale or `/props` equivalent. **Missing capability:** a supported runtime GGUF-adapter load/scale API with per-row parity echo (or a separately qualified merge route with per-model scale identity). **Next falsifier:** a future Ollama release that loads a GGUF adapter with per-request scale and echoes applied settings; re-run the same Modelfile + `/api/chat` probes. Evidence: `matrix/ollama-adapter-create.*`, `matrix/ollama-chat-response.json`, run `843cea6f22d01cd1`. |
| G8 model/architecture/site matrix | **closed for the bound routes; blocked-with-named-capability-gap for Inkling capture and Bonsai basis control** | `references/model-matrix-2026-12-16.md`: recency decisions, adapter load/scale, capture names/shapes, codec routes, exact commands/artifact hashes. Inkling: `llama-cpp-sys-2` 0.1.161 cannot load `inkling2_loop`; llama-server b12977 does. **Next falsifier:** a capture binding whose runtime loads `inkling2_loop`, then capture `ffn_swiglu`/`ffn_out`/`ffn_down_exps` shapes. Bonsai: the authorized scale-1 capture completed; the explicit prompt-only check matches the adapter-tensor delta on 76 common prompt-token rows at layer 0 (relative L2 `3.2983587088714493e-7`, tolerance `1e-4`). The default full-trajectory check fails because generated-step inputs differ. **Next falsifier:** a basis-matched sham/random control; generated-step qualification requires common teacher-forced inputs. Neither result is behavioral efficacy evidence. |
| G9 skill/ontology/provenance hygiene | **closed-with-evidence** | SKILL.md, README and references updated; `dme-1s.lisp` is pinned to the inline form; coarse anchors (`weight space programming`, `knowledge neuron`, `information bottleneck`, `mixture of experts`, `lifelong model editing`, `ternary weight network`) remain coarse/pending operator rulings; `direct model editing` → `llm_editing`, `low-rank adaptation` → `cso:low-rank_adaptation`, `verification` → `dpv:Verification`, `provenance` → `omc:Provenance` (with SEPIO/DC alternatives). Representation/runtime feasibility is kept separate from behavioral effect. |
| G10 paper watch + experiment designs | **closed-with-evidence** | `references/paper-watch.md` specifies the operator-triggered monthly/at-commissioning cadence, exact queries/providers, dedupe against the perturbation KB, storage and `skill-maintenance` handoff (not `listen`). `~/Documents/zk-data/skills/direct-model-edit/dme-advancement-design-refresh-2026-12-16.md` refreshes H1–H5 designs with baselines/challengers/ablations, frozen arm-selection/tie/no-eligible rules, noise bands, rubrics, budgets, held-out resolution and typed `scientific_outcome` vs artifact `verdict`. Unsealed and unrun. |

## Recency decisions (rolling nine-month rule, cutoff 2026-03-16)

| Candidate | Decision | Evidence |
|---|---|---|
| Qwen3.5-0.8B | **excluded** | Official release 2026-03-02 (Qwen release note; HF repo created 2026-02-28), before the cutoff. The local edited/patched files are not an unedited eligible target and were not used. |
| Nanbeige4.3-3B | **eligible** | Official API `createdAt` 2026-12-08, `lastModified` 2026-12-11, revision `2840e39d…`; parent 4.2 is vendor-declared. Used. |
| Gemma 4 12B / 12B-IT | **eligible** | Official release 2026-06-03 (Gemma releases); API `createdAt` 2026-05-23, revisions `1a2c7729…` / `43c9d014…`; vendor-declared base/IT relation. Used. |
| Ministral 3 8B | **excluded** | Official base/instruct release 2025-12-04/2025-12-02, before the cutoff; a newer quantizer does not refresh it. Not used. |
| Inkling 2 Mini / Base | **eligible, deferred for direct editing** | Base released 2026-12-11; post-trained 2026-11-20; vendor states the lineage. Local artifact is the Ollama IQ4_NL MoE blob, not a bound BF16/Q8_0 pair. Used only for the alternate-target adapter/liveness route. |
| Ternary Bonsai 2.5 27B | **eligible derivative** | Bonsai created 2026-11-24; underlying Qwen3.8-27B created 2026-08-05. Quantized derivative, not a base/post pair. Used for Q2_0 adapter/liveness; direct writer remains unsupported. |
| EmbeddingGemma 2 (embedder only) | **eligible** | Official release 2026-10-06 (Gemma releases); used only to produce the G6 vectors. Not a panel edit target. |

No Nanbeige 4.2 artifact was substituted for a 4.3 route.

## Residual blocked items and exact next action

1. **Ollama runtime adapter + parity route (G7).** Next action: when a
   supported runtime adapter API exists, implement the `/api/chat` backend
   with per-row parity and rerun scales 0/1/2; until then keep the
   capability gap and do not infer coverage from llama-server.
2. **Inkling capture (G8).** Next action: bind a capture runtime that loads
   `inkling2_loop` (server b12977 does) and capture the expert graph names;
   the 3D `ffn_down_exps` tensor also needs an adapter/edit surface before
   it can be a target.
3. **Bonsai controls and generated trajectories (G8).** The authorized
   scale-1 capture and prompt-only insertion check now qualify the captured
   common prompt inputs at layer 0. The full-trajectory check remains a
   failure because generated-step inputs differ. Next: a basis-matched
   sham/random control; generated-step qualification requires a common
   teacher-forced token sequence. No efficacy experiment is authorized.
   The pre-adapter-binary report remains invalid and must not be cited.
4. **Real-model efficacy (all).** No direction is behaviorally established
   by this program. Next action is an operator-authorized
   `experimental-design` → `hypothesis-testing` lifecycle on a qualified
   model/control/preservation baseline, not a hand-rolled comparison.

## Validation and independent review

Logs are in `validation/` under the evidence root.

| Command | Result |
|---|---|
| `cargo fmt -p dme-harness -- --check` | rc 0 |
| `cargo clippy -p dme-harness --features capture --all-targets -- -D warnings` | rc 0 |
| `cargo test -p dme-harness --no-fail-fast` | rc 0: 80 lib + 7 integration/doc tests (1 live + 1 mt + 5 probe-guard) |
| `cargo test -p dme-harness --features capture --bin dme-capture --no-fail-fast` | rc 0: 7 tests |
| `cargo test -p hkask-lisp --test dme_gates` | rc 0: 7 tests |
| `DME_HARNESS_ARTIFACT_DIR=…/qwen35-0.8b cargo test -p dme-harness --test live_gguf_writer_gates -- --nocapture` | rc 0; **skipped explicitly**: `Qwen3.5-0.8B-BF16.gguf` is not on disk (only edited/patched derivatives exist) |

Live format/liveness probes are retained in the evidence root (adapter
rows/summaries/receipts, long captures, parity capture, convert outputs,
Ollama rejection). They are not efficacy evidence.

Independent bounded review (one question, ordered file list, 12-tool-call
bound): the first pass returned four blockers (mode-unresolved failed open
on missing/non-boolean values; token-id parity self-asserted; conformance
allowed mixed config/model bindings; the pre-emit test bypassed the gate
runner). All four were fixed and focused tests were re-run. The second
pass returned **NO_BLOCKERS**.

A post-commit audit then caught two integration smells and fixed them
before the follow-up commit: (1) the new token-id fields were still part
of `fact`, so multi-row probes would report `run-facts-mixed-within-a-run`
(now per-row, with a regression fixture and live `fact_sets: 1`), and the
token-id hash was not a pairing check (now `token_hash_mismatch` in
DME-2c/2d/3, with case M5); (2) `export-prompts` could emit a prompt row
that capture would reject, so export now requires the token ids/count/hash
and refuses old rows, and unknown gate input roles are refused instead of
silently ignored. `cargo machete` reports no unused dependencies.

A separate grill-me examiner asked three mechanism/rationale questions.
Q2 (gate integrity) and Q3 (token parity/runtime receipts) graded Solid;
Q1 (applied-mode semantics) graded Partial because the documentation
claimed more than the A/B evidence showed. The fix is this revision:
the boolean applied value now explicitly carries the template-contract
assumption in `receipt.rs`, `serving.rs`, SKILL.md and this register.
The essentialist pass found no artifact to remove: G1 complexity
reappears without the gate runner (the model would again carry the env),
G2 public functions stay within the seven-function guideline, and G3
found no one-implementor trait, pass-through wrapper or single-type
generic. Logic routing used LOG-1 for claim labels: gate/verdict claims
are deductive only relative to their files, runtime generalizations are
inductive/probable, and no efficacy claim is certain.

## Adapter-aware capture follow-up (2026-12-17)

The blocked status and stopping points below are historical; the later
**Authorized Bonsai scale-1 outcome** section supersedes them.

Implementation commit: `ab8c7ed764` (13 files, +1290/-28).

Scope: finish the uncommitted adapter-aware capture work, audit it, and
remove the invalid insertion evidence. No efficacy experiment was
registered or run. The interrupted Bonsai scale-1 probe was **not**
retried: it requires operator authorization first.

### Closed with evidence

- **Rank-generic insertion math.** `adapter_capture` now indexes A as
  `k*input_dim + j` and B as `r*rank + k`, matching GGUF's `ne0`-contiguous
  layout and llama.cpp's `B(Ax)`. The previous `[j*rank+k]`/`[k*output_dim+r]`
  indexing is equivalent only when rank or the output width is 1, so the
  Bonsai rank-1 adapter could not expose it. The rank-2 fixture computes
  `[52.5,61]` under alpha/rank and fails under a transposed reader.
- **Runtime scaling semantics.** A missing `adapter.lora.alpha` is zero,
  matching llama.cpp's `get_scale` (`alpha ? scale*alpha/rank : scale`);
  zero alpha is therefore not a sham. Non-finite scales and zero predicted
  delta cannot pass.
- **Capture lifetime.** `dme-capture` loads the adapter once, applies it to
  every context, frees each context before the adapter, and frees the
  adapter before the model. The earlier per-prompt load/free and
  adapter-before-context free are gone. Each manifest row and the receipt
  carry the adapter hash/scale.
- **Binding and false-pass paths.** The shared `capture_manifest` gate
  refuses incomplete or mixed adapter bindings. `verify-adapter-capture`
  requires equal model/prompt/config/token-source/seed/cap bindings,
  byte-identical inputs, matching row key sets, and the tensor-predicted
  delta. It fails on wrong adapter hash/scale, model/prompt/trajectory
  mismatch, duplicate rows, failed/incomplete receipts, wrong geometry,
  equal scales and vacuous zero delta. The CLI prints the report and then
  exits nonzero unless `verified` is true.
- **Consolidation.** `gguf_writer::read_f32_tensor` is the one named-tensor
  dequantizing reader; `lora.rs` and `adapter_capture.rs` use it. The
  duplicate private reader in `lora.rs` was removed.
- **Live format/liveness evidence.** A fresh scale-0 capture with the
  rebuilt binary, `matrix/bonsai-adapter-capture-s0-v2/`, has 260 rows,
  `status: ok`, and manifest SHA-256
  `566bc84c6efccd978061d13bd9a719edb10653005904e73e0d7e67fa5e71bda9`.
  All payload files are byte-identical to the earlier scale-0 capture;
  the manifests differ only in `ts`. Logs: `matrix/bonsai-adapter-s0-v2.log`.

### Blocked / not run

- **Bonsai scale-1 capture and insertion verdict.** The only remaining
  falsifier is an admitted scale-1 capture produced by the rebuilt
  binary, followed by `verify-adapter-capture` against
  `bonsai-adapter-capture-s0-v2`. It is blocked on operator authorization
  to resume the interrupted probe, not on a missing implementation. The
  exact commands are in `references/model-matrix-2026-12-16.md`.
- **Behavioral effect.** Still unclaimed and unauthorized. A format-level
  insertion match would not establish a behavioral effect; a mismatch
  would be a basis/insertion finding, not a null behavioral result.

### Cleanup

- The pre-adapter-binary `bonsai-insertion-report.json` and its stdout are
  renamed `bonsai-insertion-report.invalid-pre-adapter-binary.*`; they are
  retained only as evidence of the invalid run and must not be cited as
  an insertion result.
- The empty `bonsai-adapter-capture-s1/` directory left by the
  interruption and the stray empty `{adapter,capture,gate,prompts}/`
  directory were removed.

### Validation (2026-12-17 final tree)

Logs are in `validation/2026-12-17-final-*`.

| Command | Result |
|---|---|
| `cargo fmt -p dme-harness -- --check` | rc 0 |
| `cargo clippy -p dme-harness --features capture --all-targets -- -D warnings` | rc 0 |
| `cargo test -p dme-harness --no-fail-fast` | rc 0: 88 lib + 0 main + 1 live (explicit skip) + 1 mt + 5 probe-guard |
| `cargo test -p dme-harness --features capture --bin dme-capture --no-fail-fast` | rc 0: 7 tests |
| `cargo test -p hkask-lisp --test dme_gates` | rc 0: 7 tests |
| `DME_HARNESS_ARTIFACT_DIR=… cargo test -p dme-harness --test live_gguf_writer_gates -- --nocapture` | rc 0; **skipped explicitly**: `Qwen3.5-0.8B-BF16.gguf` is not on disk |

Independent bounded review (one question, ordered file list, 12-tool-call
bound): the first pass returned **BLOCKED** on one real integration
issue — `verify-adapter-capture` printed `verified: false` but exited 0.
The CLI now fails closed after emitting the report; the reviewer
re-checked the fix and returned **NO_BLOCKERS**. No reviewer timeout or
non-return occurred.

### Stopping point (2026-12-17)

The operator declined the Bonsai scale-1 probe for this session. It remains
**not run pending explicit authorization**; no substitute probe was run, and
the blocked record and exact falsifier above are unchanged.

Cleanup commit: `519ea2bd44` (2 files, +8/-6). Audit fixes:
- `adapter_tensor` requires the exact GGUF-geometry length. The previous
  `>= expected` plus `truncate` was dead code that could only hide a future
  reader change.
- The capture shape check now requires adapter-side `row_elements` to match
  the adapter geometry, symmetric with the base-side check.
- The `seen` duplicate-graph-node comment now matches the code: repeats
  across separate `llama_decode` calls accumulate into one capture; a repeat
  within one call is refused.

Validation (this session; logs in `validation/2026-12-17-cleanup-*`):

| Command | Result |
|---|---|
| `cargo fmt -p dme-harness -- --check` | rc 0 |
| `cargo clippy -p dme-harness --features capture --all-targets -- -D warnings` | rc 0 |
| `cargo test -p dme-harness --no-fail-fast` | rc 0: 88 lib + 0 main + 1 live + 1 mt + 5 probe-guard |
| `cargo test -p dme-harness --features capture --bin dme-capture --no-fail-fast` | rc 0: 7 tests |
| `cargo test -p hkask-lisp --test dme_gates` | rc 0: 7 tests |

Independent bounded review (one question, ordered file list, 12-tool-call
bound) over the cleanup and the adapter-capture surface returned
**NO_BLOCKERS**: no false-pass path to `verified: true` or exit 0, and no
use-after-free in the context/adapter/model free ordering.

Next: a continuation prompt carries the Bonsai scale-1 capture forward. The
exact commands remain in `references/model-matrix-2026-12-16.md`; the
scale-0 evidence is `matrix/bonsai-adapter-capture-s0-v2/` (260 rows,
`status: ok`, manifest
`566bc84c6efccd978061d13bd9a719edb10653005904e73e0d7e67fa5e71bda9`).

### Continuation audit (2026-12-17)

Audited on `e7ad8b449a`, a descendant of the handoff HEAD `5e66dc4d26`.
The intervening DME test-contract hash refresh was preserved. No new
scale-1 authorization was received; no live or substitute probe, or efficacy
experiment, was run. The blocked record and Bonsai falsifier above stand.

Two synthetic regressions reproduced admission defects (each rc 101 before
fixes, rc 0 after): mixed bound/unbound adapter rows were admitted, and
surplus input rows could return `verified: true` on an output subset.
The existing binding set now includes the unbound state; insertion checks
require equal input/output trajectory keys and all four row counts. The
fixture also covers surplus trajectories. The formula comment now states
base-scale subtraction and missing/zero-alpha runtime semantics.
Lesson: cross-capture equality alone does not establish input/output coverage.
No unused import/field or duplicate production helper was identified in the
three requested source files by inspection and the scoped clippy check.

Logs, exact commands and exit files: `validation/2026-12-17-continuation-audit/`.

| Command | Result |
|---|---|
| `cargo fmt -p dme-harness -- --check` | rc 0 |
| `cargo clippy -p dme-harness --features capture --all-targets -- -D warnings` | rc 0 |
| `cargo test -p dme-harness --no-fail-fast` | rc 0: 89 lib, 1 mt, 5 probe-guard; live-writer fixture explicitly skipped (confirmed with `--nocapture`, `DME_HARNESS_ARTIFACT_DIR` unset) |
| `cargo test -p dme-harness --features capture --bin dme-capture --no-fail-fast` | rc 0: 7 tests |
| `cargo test -p hkask-lisp --test dme_gates` | rc 0: 7 tests |

Independent read-only review `dd0ac5b4-f60c-4c8e-9943-9ed58c43d42c`
returned **NO_BLOCKERS** within 12 tool calls. Static review only: no second
execution or live-model qualification. Required logs/receipts and both
invalid-report files were retained; only the empty Inkling failed-start
capture directory was removed, retaining `matrix/inkling-capture.log`.
Inkling runtime, Ollama adapter/echo, Bonsai basis and efficacy gaps remained
at that stopping point; see the subsequently authorized outcome below.

### Authorized Bonsai scale-1 outcome (2026-12-17)

The operator clarified that running the probe and fixing implementation
issues was the task; this superseded the earlier scale-1 authorization hold.
No efficacy experiment was authorized or run. Rebuilt capture completed
with exit 0, two prompts and 260 manifest rows, `status: ok`:
`matrix/bonsai-adapter-capture-s1/`, manifest SHA-256
`2b0636a45fd219f5a89c9e0d3f5dfbe41abcd493a7eaa1d4840750973e82f157`.

The exact original verifier command exited 1 (`adapter-insertion-mismatch`,
relative L2 `9.769489772178794`, `input_files_identical: false`), retained
as the new `matrix/bonsai-insertion-report.json`. Both prompt input files
are byte-identical; all 128 generated-step input files differ, starting at
step 1 for each problem. Thus this full-run result does not isolate basis
mismatch: the capture producer freely samples each arm's continuation.

The fix is explicit `--prompt-only` scope, default full-run behavior unchanged.
It reads the original admitted manifests, checks every selected prompt
row, and emits `prompt_only: true` with a distinct success label. The new
regression failed before the fix (rc 101), then passed, including changed
prompt-input refusal and absent-prompt refusal. Full-run CLI still exits 1.
The prompt-only check exits 0 (`adapter-prompt-insertion-verified`):
76 prompt-token rows, predicted L2 `9.779279635851235`, maximum absolute
error `2.3699467102200958e-7`, relative L2 `3.2983587088714493e-7`, unchanged
tolerance `1e-4`. Report: `matrix/bonsai-prompt-insertion-report.json`, SHA-256
`5995f78bf275496931ce6d2db08f3cfcf143e6be6cd3fe054f5ec64b1dc1f715`.
Both receipts' intended prompt/site inventories and token row counts were
separately reconciled; the verifier still trusts producer completeness.

Commands, exits, hashes, logs and static-review receipt:
`validation/2026-12-17-bonsai-s1/`. Five requested checks all exit 0:
fmt; capture-feature clippy; harness tests (90 lib, 1 mt, 5 probe-guard;
optional live-writer fixture remains a skip, not model evidence); capture
binary (7); DME gates (7). Independent review
`b2d9613e-ebef-4deb-beb9-c8d19acd4985` returned **NO_BLOCKERS** in 12 calls;
static only, not a second runtime measurement. Old interrupted logs and
invalid-pre-adapter-binary reports remain intact.

Lesson: common prompt inputs and independently generated trajectories are
different verification scopes. The captured prompt basis is qualified at
this site/layer; generated trajectories, basis-matched controls and efficacy
are not. Next falsifiers remain the common-token generated-step check and
a basis-matched sham/random control; efficacy needs its separate lifecycle.
