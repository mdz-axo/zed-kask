# DME model/architecture/site matrix (2026-12-16)

Rolling recency cutoff: **2026-03-16** (nine months before commissioning).
Serving: llama.cpp `b12977` (`1579b0254`). Capture: `dme-capture` on
`llama-cpp-sys-2` 0.1.161. Every runtime result below is format/liveness
evidence; a successful server start or adapter load is not adapter
application to behavior, and an expressible format without a qualified
control is behaviorally unresolved.

Evidence root: `~/Documents/zk-data/skills/direct-model-edit/advancement-2026-12-16/`.
Adapter receipts named below are the canonical, runtime-updated receipts;
their format-only predecessors are retained beside them as
`*.format-receipt.json`.

## Summary matrix

| Model / artifact | Recency | Adapter load / scale | `ffn_swiglu` / `ffn_out` capture | Direct / requantize / adapter route |
|---|---|---|---|---|
| Qwen3.5-0.8B | **Excluded** (2026-03-02) | not run | not run | not used; local files are edited/patched derivatives |
| Nanbeige4.3-3B Q8_0 `ce7e36fe…` | eligible 2026-12-08 | **verified** on `blk.15.ffn_down.weight`, scales 0/1/2 | both at layers 15/19: swiglu 10,752; out 3,072 | Q8_0 direct codec supported but conditional on zero-collateral preflight; adapter verified on unchanged Q8_0; BF16 route available on the BF16 artifact |
| Gemma 4 12B-IT Q8_0 `37309039…` | eligible 2026-06-03 (created 2026-05-23) | **verified** on `blk.0.ffn_down.weight`, scales 0/1/2 | layer 0: swiglu absent; out 3,840 | Q8_0 direct codec has writer-reported nonzero collateral (prior receipts); adapter verified; BF16 artifact not bound |
| Ternary Bonsai 2.5 27B Q2_0 `84496171…` | eligible 2026-11-24; Qwen3.8-27B 2026-08-05 | **verified** on `blk.0.ffn_down.weight`, scales 0/1/2 | layer 0: swiglu 17,408; out 5,120 | direct Q2_0 **unsupported** (`ggml type 42`); dequant/re-ternarize unresolved; adapter load verified; prompt-phase insertion matched; generated trajectories/controls/efficacy unqualified |
| Inkling 2 Mini (Ollama IQ4_NL blob `cbdf3fa9…`) | eligible 2026-12-11 base / 2026-11-20 post | **verified on `blk.0.attn_output.weight`**, scales 0/1/2; `ffn_down_exps` is 3-D and unsupported | **blocked**: capture runtime lacks `inkling2_loop`; server b12977 loads it | direct IQ4_NL/expert edit unsupported; adapter on the alternate 2-D attn tensor verified |
| Ministral 3 8B | **excluded** (2025-12-04) | not run | not run | not used |

## 1. Nanbeige 4.3 3B

- Artifact: `~/Documents/zk-data/private-inference/models/dme-panel/nanbeige-4.3-3b/q8_0/Nanbeige4.3-3B-Q8_0.gguf`,
  SHA-256 `ce7e36fe9782fbe45d960d3dcca0fce46026b7cffdc7c209ddb8b10b75aad097`;
  BF16 `Nanbeige4.3-3B-BF16.gguf`, SHA-256
  `dabbb25b4fb947d991e4a2071fe89216ac7784f0bd6f4058ea75ca8874db350b`.
- Adapter: `adapter/adapter-spec.json` →
  `adapter/nanbeige43-l15-ffn-down.gguf`, SHA-256
  `d094cd7994329320a8b3863b2de8633d318e5d3310a231729a2431b5c8abb19e`,
  `blk.15.ffn_down.weight`, direction dim 3,072, 64 channels, 13,824 F32
  adapter parameters. Runtime receipt:
  `adapter/nanbeige43-l15-ffn-down.adapter-receipt.json`
  (`verification: runtime_verified…`, scales `[0,1,2]`, rows files and
  hashes in `adapter/runtime-verification.json`). Scale 0 is the omitted
  sham; scales 1 and 2 are echoed by the server.
- Capture: `capture/nanbeige43-long/` with
  `--layers 15,19 --sites ffn_swiglu,ffn_out`; prompts 802 and 2,502
  tokens; 16 manifest rows (prompt + step per site/layer), exact file
  bytes. Manifest SHA-256
  `f8b3d06db0aa49334870fbc6f33d55a5ed9dc480936ad2591c839901710c5cf4`.
  `capture/parity/` used probe token ids and produced 520 rows with
  `token_source: probe_token_ids`.
- Route note: Q8_0 `ffn_down` is expressible by the direct writer, but a
  nonzero direct Q8_0 edit is admissible only with zero-collateral
  preflight; runtime LoRA on the unchanged Q8_0 base is the verified
  lower-collateral route. BF16/F16 direct edit is the other admitted
  codec family.

## 2. Gemma 4 12B-IT

- Artifact: `gemma-4-12b/q8_0/gemma-4-12B-it-Q8_0.gguf`, SHA-256
  `3730903965b3e57bcad0a387110322ce66409559c356a1ae1b61701024e5ce60`;
  official revision `43c9d014b231474fa7212dbb48a762566c2b255d`.
- Adapter: `matrix/gemma-adapter-spec.json` →
  `matrix/gemma4-l0-ffn-down.gguf`, SHA-256
  `ca9d5c1f83a1bbe2ecc10512b74d6366f8b311b27397561839d36a131b36673a`,
  `blk.0.ffn_down.weight` dims `[15360,3840]`, 19,200 F32 parameters;
  runtime receipt `matrix/gemma4-l0-ffn-down.adapter-receipt.json`,
  scales `[0,1,2]`.
- Capture: `matrix/gemma4-capture/`, sites
  `ffn_swiglu,ffn_out,ffn_down`, layer 0. Only `ffn_out` matched
  (prompt rows 11, step rows 1, width 3,840); `ffn_swiglu` and
  `ffn_down` were not graph names on this build.
- Direct route: the prior Gemma Q8_0 one-column writer probes reported
  1,196 unedited elements changed at α=0.01 and 832 at α=0.001; those
  nonzero outputs were deleted after their receipts were read, so the
  counts are writer-reported. A BF16 artifact is not bound for this pair;
  it is required before a common-representation delta atlas.

## 3. Ternary Bonsai 2.5 27B

- Artifact: `ternary-bonsai-2.5-27b/q2_0/Ternary-Bonsai-2.5-27B-Q2_0.gguf`,
  SHA-256 `84496171ca79d4d33fb45612a2afd8303ec494baf916281023b7dc9cb3b3b9fa`;
  architecture `qwen35`, 64 blocks, `ffn_down` dims `[17408,5120]`.
- Adapter: `matrix/bonsai-adapter-spec.json` →
  `matrix/bonsai-l0-ffn-down.gguf`, SHA-256
  `8e0bc0b903106f086d5827aa5e70b7d48b2e1da81394936908c3ab454362340d`,
  22,528 F32 parameters; runtime receipt
  `matrix/bonsai-l0-ffn-down.adapter-receipt.json`, scales `[0,1,2]`.
- Capture: `matrix/bonsai-capture/`, layer 0. `ffn_swiglu` width 17,408
  and `ffn_out` width 5,120 were present; `ffn_down` was not a graph
  name.
- Basis: llama.cpp's adapter graph adds the delta on the primal `cur`
  (`build_lora_mm` in the native-capture run `3a903befc64c356c`), while a
  rotated/Hadamard-folded base may consume transformed input. Loading and
  scaling the adapter does not establish that its input basis matches the
  original-basis edit. The prompt-only result below qualifies the captured
  input basis at layer 0, not behavioral effect or generated trajectories.
- Adapter-aware capture (2026-12-17 follow-up): `dme-capture` now loads the
  adapter once, applies it to each capture context, and records its hash
  and scale in every manifest row and in the receipt. A fresh scale-0
  capture, `matrix/bonsai-adapter-capture-s0-v2/`, completed with 260 rows,
  `status: ok`, and manifest SHA-256
  `566bc84c6efccd978061d13bd9a719edb10653005904e73e0d7e67fa5e71bda9`;
  its payload files are byte-identical to the earlier scale-0 capture and
  the manifests differ only in `ts`. `dme-harness verify-adapter-capture`
  now checks model/prompt/seed/cap/token-source/adapter bindings and the
  observed delta against `scale·alpha/rank·B(Ax)` in GGUF's
  `ne0`-contiguous layout. The rank-2 unit fixture fails under the
  transposed layout, so rank-1-only probes no longer hide that defect.
  The operator subsequently authorized the scale-1 run: it completed with
  260 manifest rows, `status: ok`, exit 0, manifest SHA-256
  `2b0636a45fd219f5a89c9e0d3f5dfbe41abcd493a7eaa1d4840750973e82f157`.
  The new `bonsai-insertion-report.json` retains the default full-run
  mismatch (exit 1): all 128 generated-step input files differ starting
  at step 1, so its byte-identical-input prerequisite fails. Both prompt
  input files are identical. The explicit `--prompt-only` check consumes
  the original admitted manifests and passes all 76 prompt-token rows:
  `adapter-prompt-insertion-verified`, exit 0, `relative_l2`
  `3.2983587088714493e-7`, max absolute error `2.3699467102200958e-7`,
  unchanged tolerance `1e-4`. Report: `bonsai-prompt-insertion-report.json`,
  SHA-256 `5995f78bf275496931ce6d2db08f3cfcf143e6be6cd3fe054f5ec64b1dc1f715`.
  This qualifies only the captured common prompt phase at layer 0;
  generated trajectories, controls and efficacy remain unqualified.
  The pre-adapter-binary report remains invalid under its retained
  `bonsai-insertion-report.invalid-pre-adapter-binary.*` filenames.
  **Next falsifier:** a basis-matched sham/random control; generated-step
  insertion additionally requires a common teacher-forced token sequence,
  not independently sampled inputs. Logs: `validation/2026-12-17-bonsai-s1/`
  and `matrix/bonsai-adapter-s1-authorized-2026-12-17.log`.

## 4. Inkling 2 Mini

- Artifact: Ollama blob
  `/usr/share/ollama/.ollama/models/blobs/sha256-cbdf3fa9dc50a4124977980f37da4f1fa764b0cfe800d275cd43d26ce2a81af4`,
  SHA-256 `cbdf3fa9…`, architecture `inkling2_loop`, IQ4_NL, 26.07B
  params, 24 blocks. `ffn_down_exps.weight` is 3-D
  `[1152,2304,128]`; `ffn_gate_up_exps.weight` is 3-D
  `[2304,2304,128]`; there is no dense 2-D `ffn_down.weight`.
- Adapter: `matrix/inkling-adapter-spec.json` targets the alternate 2-D
  `blk.0.attn_output.weight` `[3072,2304]` →
  `matrix/inkling-l0-attn-output.gguf`, SHA-256
  `90beb43ee7a8b2c887eccfbc03526e01bcc3595316fcd81cb16d75f422bb5079`,
  5,376 F32 parameters; runtime receipt
  `matrix/inkling-l0-attn-output.adapter-receipt.json`, scales `[0,1,2]`.
  The 3-D expert surface is not supported by the harness adapter writer.
- Capture: `dme-capture` (llama-cpp-sys-2 0.1.161) fails with
  `unknown model architecture: 'inkling2_loop'`
  (`matrix/inkling-capture.log`). llama-server b12977 loads the same
  blob and serves it (`matrix/inkling-server.log`). **Capability gap:**
  the capture runtime must gain `inkling2_loop`; a graph-name/shape
  capture is the next falsifier. Do not infer the expert graph names
  from the GGUF tensor names.

## 5. Commands (representative)

```bash
# adapter writer + runtime verification (Nanbeige; same shape for the others)
./target/debug/dme-harness lora --spec advancement-2026-12-16/adapter/adapter-spec.json
llama-server -m <base.gguf> -c 4608 -np 1 --port 8080 \
  --lora <adapter.gguf> --lora-init-without-apply
./target/debug/dme-harness probe --gguf <base.gguf> --endpoint http://127.0.0.1:8080 \
  --config probe-config.json --problems short-arithmetic-7473.jsonl \
  --out rows-scale-0.jsonl --summary summary-scale-0.json \
  --count 2 --cap 64 --seed 20261216 \
  --lora-adapter <adapter.gguf> --lora-scale 0   # repeat for 1 and 2
./target/debug/dme-harness lora-verify --receipt <adapter-receipt.json> \
  --rows rows-scale-0.jsonl --rows rows-scale-1.jsonl --rows rows-scale-2.jsonl \
  --out <runtime-receipt.json>

# capture site/shape probe
./target/debug/dme-capture --model <base.gguf> --prompts site-prompt.jsonl \
  --out-dir <capture-dir> --config probe-config.json --layers 0 \
  --sites ffn_swiglu,ffn_out,ffn_down --ctx 4096

# Recorded Bonsai commands; captures/reports already exist: do not overwrite.
# Working directory: advancement-2026-12-16/matrix/
/home/mdz-axolotl/Clones/zed-kask/target/debug/dme-capture \
  --model /home/mdz-axolotl/Documents/zk-data/private-inference/models/dme-panel/ternary-bonsai-2.5-27b/q2_0/Ternary-Bonsai-2.5-27B-Q2_0.gguf \
  --prompts bonsai-prompts.jsonl \
  --out-dir bonsai-adapter-capture-s1 --config ../probe-config.json --layers 0 \
  --sites ffn_swiglu,ffn_out --ctx 4096 --probe-rows bonsai-rows-scale-0.jsonl \
  --lora-adapter bonsai-l0-ffn-down.gguf --lora-scale 1
# Full trajectories: exit 1, generated inputs differ (retained, not replaced).
/home/mdz-axolotl/Clones/zed-kask/target/debug/dme-harness verify-adapter-capture \
  --base-capture bonsai-adapter-capture-s0-v2 \
  --adapter-capture bonsai-adapter-capture-s1 \
  --adapter bonsai-l0-ffn-down.gguf --scale 1 --base-scale 0 \
  --out bonsai-insertion-report.json
# Common prompt tensors only: exit 0, explicitly narrower qualification.
/home/mdz-axolotl/Clones/zed-kask/target/debug/dme-harness verify-adapter-capture \
  --base-capture bonsai-adapter-capture-s0-v2 \
  --adapter-capture bonsai-adapter-capture-s1 \
  --adapter bonsai-l0-ffn-down.gguf --scale 1 --base-scale 0 \
  --prompt-only --out bonsai-prompt-insertion-report.json

# Ollama route
ollama create dme-ollama-adapter-probe -f ollama-adapter.Modelfile
# -> Error: LoRA adapters are no longer supported
ollama create dme-ollama-from-probe -f ollama-from.Modelfile   # FROM GGUF works
curl -s http://127.0.0.1:11434/api/chat --data-binary @ollama-chat-request.json
# -> no generation_settings / adapter scale echo
```

Logs, probe rows, summaries and runtime receipts are retained in the
evidence root. No efficacy comparison was run.
