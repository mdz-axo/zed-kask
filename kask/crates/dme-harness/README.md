# dme-harness — the Rust direct-model-edit instrument

Operator ruling 2026-11-06: the Python replication workspace is retired and
archived; the live-replication harness is Rust + bash. This crate is that
instrument. The anchor case (MIT CSAIL "Sparks of Weight-Space Programming":
a direction per layer, applied to 64 output columns per layer of Qwen3.5-0.8B,
131,072 weights addressed ≈ 0.017% of the language model) is replicated with our
own measured receipts.

## Modes

| mode | what it does |
|---|---|
| `probe` | measurement leg: N GSM8K-train problems under a card-anchored config, against a llama.cpp server you run (bound to the GGUF by path; per-row sampling-parity verification), emitted as archived-schema JSONL rows + stage summary |
| `contrast` | the contrast-u leg (pure math, engine-free): a failing/progressing capture pair -> per-layer `u-{L}.f32`, the swiglu column ranking `ranked-{L}.txt`, and the S-mass margin receipt |
| `convert` | embedding-to-edit bridge (pure math, engine-free): embedder vectors + capture manifests -> `u.f32` / `k.f32` / `covdiag.f32` + a sha256-bound manifest + the edit spec; the explicit column-list trigger (corrective phase S2) round-trips a ranked column list into the sha-bound `columns.txt` + the `columns` spec instead; the manifest states the DME-2 projection (`projected_weights_touched`, `projected_edited_share` from the config's `total_weights`); the pre-emit lisp gate (`gates/pre-emit.lisp`) runs over the manifest at decision time |
| `edit` | direction-subtraction edit on a GGUF copy through the GGUF writer (Q8_0 minimal-collateral codec; F16/BF16 direct half arithmetic) + edit receipt carrying `tensor_role` (H4 guard: refuses norm tensors unconditionally and I/O embeddings unless `allow_io_surface: true`), `changed_weights_post_codec`, and `max_col_norm_drift_pct` (H5) |
| `lora` | the same rank-one geometry as a runtime LoRA adapter GGUF + attribution receipt, leaving the base GGUF byte-identical; self-parsed, with runtime verification reported separately |
| `compose` | sequential runtime composition of already-written rank-one adapters into one rank-N adapter GGUF + a composition manifest (composite base+member binding, DME-2 projection); same-base only, no training |
| `gguf-info` | GGUF metadata/tensor dump + sha256 |
| `summary` | recompute a stage summary from a JSONL |
| `gate` | run `dme-measure.jq` and a selected Lisp gate together over evidence files, retaining the env and a hash-bound receipt; `gate --verify` refuses a hand-edited env, changed inputs or a changed gate form/result |
| `conformance` | label zero-shot/few-shot probe rows (`correct_complete-v1`), count samples and run the DME-1S gate over the measured shares; rows must carry `conformance_arm` |
| `export-prompts` / `verify-prompts` | export capture prompt rows from probe rows (rendered prompt, seed, cap, server token ids/count and config hash) and verify an existing prompt file against them |
| `lora-verify` | attach a machine-readable runtime receipt only after probe rows show adapter load by path and per-request scales 0/1/2 (scale 0 is the omitted sham) |
| `verify-adapter-capture` | compare a base/scale-0 capture with an adapter capture: enforce model/prompt/seed/cap/adapter bindings and require the observed output delta to equal `scale·alpha/rank·B(Ax)` from the adapter GGUF in GGUF's `ne0`-contiguous layout; a mismatch or zero predicted delta is never a pass |

The DME gate forms live in `gates/` and are evaluated deterministically through
`hkask-lisp` — either via `dme-harness gate` / `conformance` (hash-bound
receipts, preferred) or directly via `lisp_eval`. In addition, DME-2 (the 0.1%
surface cap) and H4 (`TensorRole` guard) are **mechanical** in `edit::run`,
`lora::run`, and `lora::compose` against the parsed GGUF's real `param_count`.

The edit trigger has three spellings: `channels` (the evenly-spread
indicator special case), `dense` (the per-column weight file k, optional
covdiag whitening), and `columns` (the sha-bound explicit column list —
k = indicator(S), the paper-faithful mechanism).

## The gates

`gates/` holds what decides over this instrument's files. The instrument
measures; it decides nothing.

| file | what it is |
|---|---|
| `pre-emit.lisp` | the gate over a `convert` manifest, run before an edit is emitted |
| `dme-measure.jq` | reads probe rows, `summary` output and edit receipts and prints the env for one skill gate: class counts, the table of two runs paired by problem id and seed, the recorded facts that differ between runs, the receipt chain. No thresholds, no verdicts |
| `dme-0.lisp`, `dme-1s.lisp`, `dme-2b.lisp`, `dme-2c.lisp`, `dme-2d.lisp`, `dme-3.lisp` | the direct-model-edit skill's measured gates; each is one complete `lisp_eval` form over the env `dme-measure.jq` (or `conformance`) prints |
| `dme-2-adapter.lisp` | the DME-2 0.1% surface cap over an adapter receipt's projection (`gate_dme2_adapter`); a receipt without a projection is refused |
| `dme-gate-cases.gen.jq`, `dme-gate-fixture.json` | the gates' declared cases: the generator builds each env with `dme-measure.jq` itself; the fixture holds verbatim excerpts of archived harness output |

`cargo test -p hkask-lisp --test dme_gates` builds every case with `jq` (required)
and evaluates it through the
interpreter `lisp_eval` uses. The skill
(`.agents/skills/direct-model-edit/SKILL.md`) gives the `jq` command for each
gate.

## The routes

The default `dme-harness` binary links no inference engine and launches no
server. The optional `dme-capture` binary is the one exception: it links
`llama-cpp-sys-2` for CPU graph-tensor capture and still launches no server.

- **Probe** talks to a llama.cpp server you start yourself. Its slot
  context must hold the generation cap plus 4,096 prompt tokens, and the
  server must have loaded the same file you pass as `--gguf` — the probe
  refuses otherwise, because the rows carry that file's sha256:
  ```
  llama-server -m /path/to/model.gguf -c 8192 -np 1 --port 8080
  dme-harness probe --gguf /path/to/model.gguf --endpoint http://127.0.0.1:8080 \
    --config config-B.json --problems gsm8k-train.jsonl --out rows.jsonl
  ```
  The probe uses llama-server's native `/props`, `/apply-template`,
  `/tokenize` and `/completion` routes; Ollama does not serve them. It
  records requested and applied thinking modes separately (an A/B render
  with `enable_thinking` true/false; `"unresolved"` when the template is
  insensitive), the rendered prompt, the server tokenizer's ids/count and
  hash, and the config hash. If the server was started with an API key,
  export it as `LLAMA_API_KEY`. Ollama 0.40.21 rejects Modelfile
  `ADAPTER` (`LoRA adapters are no longer supported`), and `/api/chat`
  returns no per-row sampling/adapter echo, so the runtime-adapter
  measurement route is a named capability gap, not a llama-server
  equivalent.
- **Edit** and **gguf-info** use the crate's own GGUF reader and writer
  (`src/gguf.rs`, `src/gguf_writer.rs`; single-file GGUFs).
- **Contrast** and **convert** read activation-capture sets
  (`manifest.jsonl` plus per-site `.f32` files). The separate
  `dme-capture` binary produces that exact contract through
  `llama-cpp-sys-2`'s `cb_eval` callback. Each prompt row must carry the
  rendered `prompt`, the probe `seed`, and `n_predict` (the probe's `cap`
  is accepted as an alias); these bindings are written into every
  manifest row. Prompt IDs are unique, prompt decoding is chunked below
  llama.cpp's batch assertion, callback errors abort before publication,
  and the receipt records `status`, `run_error`, model/prompt hashes and
  the manifest hash. `contrast` and `convert` read captures only through
  the shared `capture_manifest` gate: a receipt with `status: "ok"` and
  an exact manifest-SHA-256 binding is required, so a failed or
  partially published run is not consumable. A successful capture is
  format evidence only — not a localization or behavioral result.
  ```
  dme-capture --model /path/to/model.gguf --prompts prompts.jsonl \
    --out-dir capture-a --config config.json --layers 15,19 --ctx 8192
  ```
  `prompts.jsonl` rows look like
  `{"problem_id":"p1","prompt":"<rendered>","seed":42,"n_predict":64}`.
  Rows produced by `export-prompts` additionally carry `prompt_sha256`,
  `prompt_tokens`, the server `token_ids`, `token_ids_sha256` and
  `config_sha256`. Capture of such rows requires
  `--probe-rows <probe.jsonl>`: `dme-capture` runs the same parity
  verification before decoding, so a changed prompt/seed/cap/token-id
  sequence or hash fails closed even if the prompt file was re-hashed.
  It then decodes the exported ids verbatim (`probe_token_ids`). A
  deliberate manual capture must say so with `--allow-unbound-prompts`;
  it records `prompt_binding: unbound_manual` and `local_tokenizer`, and
  is not probe-parity evidence.
  With `--lora-adapter <path> --lora-scale <s>`, `dme-capture` loads the
  adapter once, applies it to every capture context, records its hash and
  scale in every manifest row and in the receipt, and frees it before the
  model. `verify-adapter-capture --base-capture <dir> --adapter-capture
  <dir> --adapter <path> --scale <s> [--base-scale 0] [--out receipt.json]`
  checks that the two admitted capture sets share model, prompt, seed,
  cap, token source and adapter bindings, that input tensors are
  byte-identical, and that the output delta matches the adapter tensors.
  It is format/insertion evidence only, never behavioral efficacy. Prompt rows
  may also carry hash-bound `teacher_forced_token_ids` +
  `teacher_forced_token_ids_sha256` (H3): `dme-capture` steps through those
  exact tokens instead of sampling (keeping generated-step inputs identical
  across base and adapter/edited checkpoints) and writes per-token log-probs
  to `{problem_id}.tf-logprobs.json`.
- **LoRA** writes a new adapter GGUF; it does not modify the base. The
  adapter's self-parse and a llama-server load/scale probe are separate
  claims: verify `/lora-adapters`, the adapter path/hash and the
  per-request scale before any behavioral comparison. `probe
  --lora-adapter <path> --lora-scale <s>` binds the server id, per-request
  scale, adapter hash and composite base+adapter binding into every row;
  `probe --lora-composition <manifest>` applies every member in one
  request. A scale-0 member is omitted from the request (an explicit
  scale-0 entry is not a no-op on llama.cpp b12977). `compose --spec
  <compose.json>` writes the rank-N adapter and its manifest.

## State-dict mapping and decoded-weight writer

`src/hf_map.rs` is the library codec for the Theta harvest path. It maps
GGUF tensor names and `[ne0, ne1]` dimensions to Hugging Face state-dict names
and `[out, in]` shapes and back, emits the LAPE key spellings, and reads
selected or complete state dicts. Mapping is architecture-scoped and currently supports `nanbeige` and
`apertus`; an unknown architecture or tensor name is a refusal, not a guessed
mapping.

`write_decoded_gguf` copies the source GGUF and replaces tensor payloads from a
decoded state dict while preserving metadata, layout, and bytes outside the
tensor data regions. BF16/F16/F32 payloads round-trip exactly. Q8_0 is
explicitly dequantized to F32 for the state dict and re-quantized on write —
the codec is named in the result, never silent. The F32 round-trip is
fixture-pinned; a Q8_0 re-quantization or a resulting behavioral effect is a
separate measurement, not a claim of this mapping.

## Build

`cargo build -p dme-harness --release`

`cargo build -p dme-harness --features capture --bin dme-capture`

The live GGUF gates run against real artifacts when
`DME_HARNESS_ARTIFACT_DIR` names the directory holding
`Qwen3.5-0.8B-BF16.gguf` and `Qwen3.5-0.8B-Q8_0.gguf`, and skip otherwise:
`DME_HARNESS_ARTIFACT_DIR=/path/to/dir cargo test -p dme-harness --test live_gguf_writer_gates -- --nocapture`

## The receipts' contract

Rows follow the archived instrument's JSONL schema verbatim (all archived
keys, none renamed or dropped) plus additive instrument keys only:
`harness`, `backend`, `gguf_sha256`, `penalty_last_n`, `n_ctx`,
`engine_version` (the server's `build_info`), `server_generation_settings`
(the sampling-parity receipt — every knob verified against the server's
echo, per row). The archived `device` and `threads` keys read `"server"`
and `0`: placement belongs to the server you started, and the harness
cannot observe it.
