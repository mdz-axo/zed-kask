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
| G4 capture/runtime verification | **closed-with-evidence** | In-tree tests: 801/2501-token chunk bookkeeping → 802/2502-token live captures with 8 rows per prompt, one prompt+step row per site/layer and exact `rows*row_elements*4` bytes; duplicate ids, unsafe names, callback failure, failed-receipt non-consumability; adapter load/path/scale 0/1/2 receipts; byte-level direct/adapter comparison on F16/BF16/Q8_0. Live long capture: `capture/nanbeige43-long/` (manifest `367632b3…`, status ok, 16 rows, `prompt_binding: unbound_manual`). Runtime receipts: `adapter/nanbeige43-l15-ffn-down.adapter-receipt.json`, `matrix/{gemma4-l0-ffn-down,bonsai-l0-ffn-down,inkling-l0-attn-output}.adapter-receipt.json`; each is `runtime_verified` with scales `[0,1,2]` and scale-0 omission. |
| G5 probe/capture token parity | **closed-with-evidence** | `probe` records `rendered_prompt_tokens`, `rendered_prompt_token_ids` and `rendered_prompt_token_ids_sha256`; `export-prompts` exports them with prompt/seed/cap/config hash (and refuses rows without token ids); `verify-prompts` and capture fail on any changed field/hash. `dme-measure.jq` keeps the token-id arrays out of the run facts and pairs runs on the token-id hash as well as the prompt hash, so a compared run cannot silently use a different token sequence. Capture requires `--probe-rows` for parity rows and re-verifies against the measured rows, so substituting ids and recomputing the hash still fails; manual rows require the explicit `--allow-unbound-prompts` route. Live: `prompts/parity-verification.json` and `capture/parity/` (`token_source: probe_token_ids`, `prompt_binding: probe_rows_verified`, status ok, 520 rows, manifest `7e318357…`). The earlier local-tokenizer mismatch (67 vs 63) is now bypassed by construction and covered by a fail-closed test. |
| G6 `convert` end-to-end | **closed-with-evidence** | Real EmbeddingGemma-2 vectors (`matrix/embeddings.f32`, 2×768, model released 2026-10-06) + the admitted parity capture. Dense path: u/k/covdiag hashes verified, pre-emit refused `DME-2` at 0.792%. Columns path: `columns.txt` sha `7c50363b…`, capture/manifest hashes verified, pre-emit `ACCEPT`, projection 196,608 / 4,169,800,704. Hash ledger: `matrix/convert-hash-verification.txt`; results under `matrix/convert-{dense,columns}-out/`. Format/instrument only. |
| G7 Ollama measurement path | **blocked-with-named-capability-gap** | Ollama 0.40.21: `ollama create` with `ADAPTER` exits 1 with `LoRA adapters are no longer supported`; official Modelfile reference no longer lists `ADAPTER`; `FROM` GGUF import and `/api/chat` work, but the response has no `generation_settings`, adapter id/scale or `/props` equivalent. **Missing capability:** a supported runtime GGUF-adapter load/scale API with per-row parity echo (or a separately qualified merge route with per-model scale identity). **Next falsifier:** a future Ollama release that loads a GGUF adapter with per-request scale and echoes applied settings; re-run the same Modelfile + `/api/chat` probes. Evidence: `matrix/ollama-adapter-create.*`, `matrix/ollama-chat-response.json`, run `843cea6f22d01cd1`. |
| G8 model/architecture/site matrix | **closed for the bound routes; blocked-with-named-capability-gap for Inkling capture and Bonsai basis control** | `references/model-matrix-2026-12-16.md`: recency decisions, adapter load/scale, capture names/shapes, codec routes, exact commands/artifact hashes. Inkling: `llama-cpp-sys-2` 0.1.161 cannot load `inkling2_loop`; llama-server b12977 does. **Next falsifier:** a capture binding whose runtime loads `inkling2_loop`, then capture `ffn_swiglu`/`ffn_out`/`ffn_down_exps` shapes. Bonsai: adapter loads and scales, but source-level primal-`cur` insertion is not a basis-qualified behavioral control. **Next falsifier:** an adapter-aware capture showing whether the adapter consumes `x` or `Rx`, plus a basis-matched control. |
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
3. **Bonsai rotated basis (G8).** Next action: add adapter-aware capture to
   determine whether the LoRA delta consumes `x` or `Rx`, then qualify a
   basis-matched control. Adapter load and scale are verified; behavioral
   insertion is not.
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
