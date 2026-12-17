# Native LoRA producer and activation-capture assessment (2026-12-16)

Research run: `3a903befc64c356c` (completed). This is format/API evidence, not behavioral efficacy evidence.

## Decision

Use the existing Rust harness plus llama.cpp's native contracts; do not introduce Unsloth, Axolotl, candle-lora, or Burn into the current rank-one slice.

1. **Adapter producer:** emit a rank-one GGUF adapter directly with the harness's GGUF writer. For the harness edit `W ← W − αdkᵀ`, store `A = k` with GGUF dims `[input,1]`, `B = −d` with dims `[1,output]`, `adapter.type = "lora"`, and `adapter.lora.alpha = α`. llama.cpp computes `W·x + request_scale·B(Ax)·adapter_alpha/rank`; request scale 1 reproduces the direct action, and request scale 0 is the sham. The base GGUF remains byte-identical.
2. **Capture producer:** use `llama-cpp-sys-2`'s raw `llama_context_params.cb_eval` and `cb_eval_user_data` in a separate `dme-capture` binary. The safe `llama-cpp-2` `LlamaContextParams` does not expose those fields, so the safe wrapper alone cannot produce graph-tensor captures. Keep the unsafe FFI out of the `forbid(unsafe_code)` library.
3. **Serving:** `llama-server` supports `--lora`, `--lora-scaled`, `--lora-init-without-apply`, `/lora-adapters`, and a per-request `lora` list on `/completion`. Bind base and adapter hashes, verify the loaded adapter ID/path, and record the effective scale. The current Ollama Modelfile reference exposes GGUF `FROM` but no runtime `ADAPTER` instruction, so Ollama remains a separate unresolved route; do not infer it from llama-server.

## Verified package/API comparison

| Candidate | Verified capability | Why it does/does not fit |
|---|---|---|
| `llama-cpp-sys-2` 0.1.161 | Raw `llama_context_params` exposes `cb_eval` and `cb_eval_user_data`; adapter/model APIs available | **Capture route**, with a narrow unsafe binary and explicit tensor-copy checks |
| `llama-cpp-2` 0.1.161 | Safe `LlamaModel::lora_adapter_init` and `LlamaContext::lora_adapter_set`; safe context params omit `cb_eval` | **Serving/loading route**, not sufficient alone for captures |
| `gguf-rs-lib` 0.3.x | Generic Rust GGUF v3 reader/writer; raw F32 and pre-encoded quantized payloads, no codec/inference | Useful reference; the harness already has a smaller exact writer, so no new dependency is required |
| `candle-lora` | Rust/Candle training wrapper; `get_tensors` saves through Candle and its names are documented as not PEFT-compatible | Does not close the GGUF adapter or llama.cpp capture requirements |
| `mistral.rs` | Rust runtime with LoRA/PEFT adapter support and GGUF model support | A different runtime; using it for localization would not establish llama.cpp-serving causality, and it is not the required adapter writer |
| Unsloth | Python training/export; GGUF export is a merge/save path | Outside the language boundary and unnecessary for a specified rank-one edit |
| Axolotl | Python training; GGUF export requires `merge-lora` first and explicitly does not export a standalone LoRA GGUF | Does not meet the runtime-adapter requirement |
| `aprender-train`/Entrenar | Pure-Rust LoRA/QLoRA training framework with PEFT/GGUF-related modules | A training framework, not a verified drop-in llama.cpp adapter writer; keep as a future learned-editor candidate, not a current dependency |

Primary llama.cpp sources read in the run:

- `convert_lora_to_gguf.py`: adapter metadata, `.lora_a`/`.lora_b` pairs, factor orientation, token-embedding exception, output types.
- `src/llama-adapter.cpp` and `.h`: `general.type=adapter`, architecture/`adapter.type` checks, tensor names and shapes, `alpha/rank` scaling, latent-table target refusal.
- `src/llama-graph.cpp`: `build_lora_mm` computes `B(Ax)` and adds it to the base result; a Hadamard-folded base weight consumes transformed input while the LoRA delta consumes the primal `cur`; callback names include `ffn_up`, `ffn_gate`, `ffn_swiglu`, and (where emitted) `ffn_down`.
- `examples/eval-callback/`: current reference for registering `cb_eval` and observing graph tensors.
- `tools/server/README.md`: `--lora`, per-request scale, `/lora-adapters`, and `/completion` fields.

## Format contract and traps

- Adapter metadata: `general.architecture`, `general.type="adapter"`, `adapter.type="lora"`, `adapter.lora.alpha`; each base tensor `blk.L.<stem>.weight` maps to `<base>.lora_a` and `<base>.lora_b`.
- Runtime validation expects A dims `[input,rank]`, B dims `[rank,output]`, and `A.ne1 == B.ne0`. Rank 1 uses `[input,1]` and `[1,output]`.
- The adapter output basis is the primal `cur`, not a Hadamard-rotated input. A Bonsai/Prism adapter must be constructed and probed in that basis; `--lora` loading alone does not prove correct insertion or effect.
- `alpha = 0` is not a safe sham in llama.cpp: the runtime treats it as unscaled. Use request scale 0 and retain a nonzero adapter alpha.
- F32 adapter tensors are sufficient for rank-one construction. No trainer or quantizer is needed. The direct Q8_0 base remains unchanged; this is why runtime LoRA avoids the direct-Q8_0 block-rewrite collateral.
- The existing harness `contrast`/`convert` contract is `manifest.jsonl` plus per-site little-endian `.f32` files. A capture producer must reproduce that exact schema and phase/step naming, then pass a byte-level fixture through `contrast`/`convert` before any real-model claim.

## Implementation state and validation (2026-12-16)

The working tree contains the `lora.rs` producer and the optional `dme-capture` binary. Both are format/capture instruments only; neither is efficacy evidence.

- **Adapter producer:** `cargo test -p dme-harness --lib` passed 57 tests, including rank-one materialization and direct-formula scaling at runtime scale 0/1/2. A generated qwen35 `ffn_down` adapter for the pinned Qwen3.5-0.8B artifact loaded in the pinned llama-server; `/lora-adapters` returned its id/path/scale, and `/completion` echoed request scales 0 and 1. The four-token outputs did not differ on the probe prompt, which is not an efficacy result. The adapter receipt remains `format_only` until a runtime receipt is attached.
- **Capture producer:** `cargo test -p dme-harness --features capture --bin dme-capture` passed 3 unit tests; the long-prompt regressions were then exercised on the same qwen35 artifact. A synthetic prompt of 800 words (801 tokens with BOS) and one of 2500 words (2501 tokens) each produced 8 manifest rows: one prompt-phase and one step-phase row per site/layer, with the expected `rows * row_elements * 4` bytes. `contrast` consumed the two capture directories and produced unit-norm directions and rankings. A context-overflow case failed before publication with a `failed` receipt naming the error and no capture files.
- **Capture contract:** prompt rows require `problem_id`, `prompt`, `seed`, and `n_predict` (`cap` is accepted as an alias). IDs must be unique; every manifest row carries the model hash, prompt hash, seed and cap. Decoding uses one 512-token ubatch per call, accumulates chunks before publication, and stops on callback errors. The receipt carries `status`, `run_error`, `completed_prompts`, prompt bindings and the manifest hash. `contrast` and `convert` share a `capture_manifest` reader that requires `status: "ok"` and an exact manifest-SHA-256 binding; a failed run's partial files remain diagnostic but are not consumable.

Remaining checks before an efficacy experiment: a byte-level direct-vs-adapter comparison on the F16/BF16 or Q8_0 direct-edit codecs (the current synthetic check is formula-level because the direct editor does not accept F32); adapter load and activation-capture coverage on each target architecture/site; `convert` end-to-end with embedder vectors; probe/capture token parity on the same rendered prompts; and an Ollama measurement path. None of these is implied by the format probes above. Only after the per-model controls qualify may the comparisons be registered through the experimentation MCP.

## Advancement verification (2026-12-16, later HEAD)

The remaining checks named above were closed or bounded as follows; none is
an efficacy result.

- **Runtime adapter verification:** `lora-verify` attaches
  `runtime_verification` only when probe rows bind the adapter path/hash,
  the base hash and per-request scales 0/1/2 (scale 0 is the omitted sham).
  Verified receipts: Nanbeige 4.3 layer-15 `ffn_down`, Gemma 4 12B-IT
  layer-0 `ffn_down`, Bonsai Q2_0 layer-0 `ffn_down`, and Inkling
  `attn_output`. Inkling's 3-D `ffn_down_exps` remains unsupported.
- **Byte-level codec comparison:** `lora::tests::direct_and_adapter_bytes_agree_on_f16_bf16_and_q8_0_codecs`
  compares the direct writer's bytes with the materialized adapter
  re-encoded through the same F16/BF16/Q8_0 codecs at scales 0/1/2,
  asserting zero unedited changes and byte identity for the constructed
  representable values.
- **Long-prompt capture:** in-tree tests cover 512/2048-token chunk
  boundaries, exact row/byte counts and one row per site/layer; a live
  Nanbeige capture produced 802- and 2,502-token prompt rows with 8 rows
  per prompt and exact bytes.
- **Probe/capture token parity:** `export-prompts` carries the server
  tokenizer's ids/count and hash plus the prompt/seed/cap/config hash;
  `verify-prompts` checks them, and `dme-capture` decodes the exported ids
  verbatim. A live capture used `token_source: probe_token_ids`; the prior
  67-vs-63 local-tokenizer mismatch is no longer silently admissible.
- **Convert:** ran on EmbeddingGemma-2 vectors and an admitted live capture
  set; u/k/covdiag/capture/column hashes verified, the column-list
  manifest passed pre-emit, and the dense over-cap manifest was refused
  by DME-2.
- **Ollama:** 0.40.21 rejects `ADAPTER`; `/api/chat` has no per-row
  sampling/adapter echo. This is a capability gap, not a transferred
  llama-server result.
- **Adapter-aware capture (2026-12-17 follow-up):** `dme-capture` loads a
  LoRA once, applies it to every capture context, records its hash/scale
  in the manifest and receipt, and frees it before the model. The shared
  `capture_manifest` gate now refuses incomplete or mixed adapter
  bindings. `verify-adapter-capture` requires matching model, prompt,
  seed, cap, token source and adapter bindings, byte-identical inputs, and
  an observed output delta equal to `(scale-base_scale)·factor·B(Ax)` in
  GGUF's `ne0`-contiguous layout (`factor=alpha/rank` for nonzero alpha,
  otherwise 1, following llama.cpp). A rank-2 fixture catches the transposed-layout
  defect that rank-1 adapters cannot expose; wrong adapter hash/scale,
  model/prompt/trajectory mismatch, duplicate rows, failed/incomplete
  receipts, wrong geometry and vacuous scales all fail closed. A fresh
  Bonsai scale-0 capture (`matrix/bonsai-adapter-capture-s0-v2/`, 260
  rows, `status: ok`, manifest
  `566bc84c6efccd978061d13bd9a719edb10653005904e73e0d7e67fa5e71bda9`)
  has payload bytes identical to the prior scale-0 capture and differs
  only in `ts`. The subsequently authorized scale-1 run completed with
  260 manifest rows, exit 0, manifest
  `2b0636a45fd219f5a89c9e0d3f5dfbe41abcd493a7eaa1d4840750973e82f157`.
  Its default full-trajectory check remains a mismatch (exit 1): generated
  inputs differ starting at step 1. The explicit `--prompt-only` mode
  checks all captured `problem_id.prompt.0` rows at the selected site/layer,
  reports `prompt_only: true` and `adapter-prompt-insertion-verified`, and
  does not relax any selected-row binding, byte or numerical check. It
  passes the 76 common prompt-token rows at unchanged tolerance `1e-4`
  (`relative_l2: 3.2983587088714493e-7`, exit 0). Both original manifests
  are consumed unchanged; the intended two-prompt/site inventory and
  token row counts were separately reconciled against both receipts.
  The verifier itself still trusts the producer for intended inventory.
  Full-run failure and prompt-only success reports are both retained;
  neither qualifies generated trajectories or behavioral efficacy.
  A common teacher-forced token sequence is needed for generated-step
  qualification, and a basis-matched sham/random control remains unrun.
  The pre-adapter-binary report remains invalid and retained under its
  `invalid-pre-adapter-binary` filenames. Evidence and commands:
  `validation/2026-12-17-bonsai-s1/` and the model matrix.
- **Model matrix:** `references/model-matrix-2026-12-16.md` and
  `references/advancement-gap-register-2026-12-16.md` carry the current
  recency decisions and per-model evidence.

## Sources

Run `3a903befc64c356c` holds the extractions and resolved LoRA paper (`arXiv:2106.09685`, `cso:low-rank_adaptation`). Key URLs:

- https://raw.githubusercontent.com/ggml-org/llama.cpp/master/convert_lora_to_gguf.py
- https://raw.githubusercontent.com/ggml-org/llama.cpp/master/src/llama-adapter.cpp
- https://raw.githubusercontent.com/ggml-org/llama.cpp/master/src/llama-adapter.h
- https://raw.githubusercontent.com/ggml-org/llama.cpp/master/src/llama-graph.cpp
- https://raw.githubusercontent.com/ggml-org/llama.cpp/master/examples/eval-callback/eval-callback.cpp
- https://raw.githubusercontent.com/ggml-org/llama.cpp/master/tools/server/README.md
- https://docs.rs/llama-cpp-2/latest/llama_cpp_2/context/params/struct.LlamaContextParams.html
- https://docs.rs/llama-cpp-sys-2/latest/llama_cpp_sys_2/struct.llama_context_params.html
- https://docs.rs/llama-cpp-2/latest/src/llama_cpp_2/model.rs.html
- https://docs.rs/llama-cpp-2/latest/src/llama_cpp_2/context.rs.html
- https://github.com/ThreatFlux/gguf
- https://github.com/EricLBuehler/candle-lora
- https://docs.axolotl.ai/docs/export.html
- https://unsloth.ai/docs/basics/inference-and-deployment/saving-to-gguf
- https://docs.ollama.com/modelfile