# RustingStrata — deep-module assessment for the DME harness

Date: 2026-12-16. Research run: `acdd9fec3e335006`. Repository snapshot:
`RustingStudio/RustingStrata` commit `2f8684a96857e5d52502c19657110c1a51706c18`
(package version 1.8.5). This was source inspection, not a build or benchmark of
RustingStrata; no RustingStrata tests were run and no efficacy claim follows.

## Verdict

**Do not adopt RustingStrata as an inference engine or a GGUF-editing dependency.
Deepen `dme-harness`'s existing producer/probe modules instead.** RustingStrata
contains useful implementation and test patterns, but its LoRA path is an
inference-time loader/applier, its GGUF writer is a private conversion helper,
its Q2_0 support stops at dequantization, and no activation-capture interface
was found in the inspected tree/source. A second inference engine would
duplicate the llama.cpp route rather than replace it.

The deletion test for the proposed integration, evaluated as
`complexity_reappears=true` (adapter parsing/validation, runtime checks and
exact-codec accounting would still have to be implemented) and
`behavior_lost=false` (the existing llama.cpp + `dme-harness` route already
supplies the required serving behavior), yields **DEEPEN** (`guideline`), not
EXTRACT. `dme-harness` is the module to deepen.

## What the source actually provides

| Candidate | Source-verified behavior | Assessment for zed-kask |
|---|---|---|
| `src/gguf.rs` | Memory-mapped GGUF v2/v3 metadata/tensor reader; private `write_gguf_file` emits conversion output via a temporary file and rename | The local `gguf.rs`/`gguf_writer.rs` already cover the required single-file surface. Do not import the engine for its container code. The temp-write/atomic-publish pattern is worth keeping. |
| `src/model.rs` LoRA loading | `load_lora` pairs `NAME.lora_a`/`NAME.lora_b`, derives rank/in/out/expert dimensions, validates rank and expert-count agreement, and reads optional `adapter.lora.alpha` | A useful independent description of the llama.cpp adapter contract; not a writer and not an edit-localization method. |
| `src/model.rs` / `src/weights.rs` application | `W' = W + mBA`, with `m = scale*alpha/rank` when alpha is present; dense targets are baked to F32, while `--fast-cpu` applies the delta at runtime. `apply_lora` loads all adapters before replacing current overlays. `bake_lora` checks available host RAM before making F32 copies | Useful validation/accounting patterns. Baking is not the edit surface we need, and the F32 host-memory cost is a reason not to use it as the primary measurement route. |
| `src/main.rs` and `docs/LORA.md` | Only `qwen3`, `qwen3moe`, `qwen3next`, `qwen35`, `qwen35moe`, and `qwen4exp` apply LoRA. Other architectures warn and continue with `--lora` ignored. Missing/mismatched targets are skipped with warnings. `calibrate` accepts and ignores the flag. The docs explicitly say output is not compared against llama.cpp with the same adapter | Disqualifying as an experiment runtime: an ignored or partially applied adapter must fail closed in a DME gate. It is also not independent runtime evidence for llama.cpp. |
| `src/quant/mod.rs` | Broad scalar dequantization, including Q2_0 and PTQ1_0; `repack_ptq1_0` changes PTQ1_0 to the runtime PTQ1_0R layout. No Q2_0/PTQ1_0 edit encoder was found | Useful as a reference decoder, not as a direct-edit codec. Dequantization is only the first half of dequantize → edit → requantize. |
| `tests/quant.rs`, `tests/quant_ggml.rs` | Exact fixture comparisons against independent C/ggml decoders. `ptq1_0_decodes_as_the_q2_0_file` checks that PrismML's two Bonsai 2B containers decode to identical floats for selected tensors | **Best reusable pattern:** generate independent runtime-derived fixtures for any future ternary codec; never validate an encoder only against our own decoder. |
| Activation capture | No `cb_eval`, activation-capture, or activation-dump interface was found in the inspected source/tree | Does not close H5's capture-producer requirement. |

A mechanical interface count on `src/quant/mod.rs` (54 public/`pub(crate)`
items, including submodules, and 589 nonblank/non-comment implementation lines
before its test module) gives 10.9 lines/item, the kask `Very Shallow` band. That
score is not a quality verdict; it confirms that this is a broad decoding
surface, not a deep module to import wholesale. Any future reuse should be a
narrow, independently specified codec with its own oracle fixtures.

## Consequences for the DME plan

1. **Keep the llama.cpp serving route.** RustingStrata's own unsupported-
   architecture behavior is a concrete warning: adapter presence, target
   coverage and effective scale must be measured. A server that starts, or a
   runtime that warns and continues, is not evidence that an edit was applied.
2. **Keep the local rank-one producer.** It already writes the adapter and a
   hash/attribution receipt. The source review added three hardening moves:
   atomic no-clobber artifact/receipt writes, duplicate-layer refusal, and
   explicit `format_only` versus runtime-verification wording.
3. **Do not use RustingStrata to claim ternary editability.** Its Q2_0 decoder
   and PTQ1_0 runtime repack are useful evidence about representation, not a
   writer. The existing `ternary-editing.md` decision stands: direct Q2_0
   editing remains unsupported; runtime LoRA on a byte-identical base is the
   plausible route, but llama.cpp support and rotated-basis behavior must be
   probed per artifact.
4. **Adopt independent fixtures, not the dependency.** For a future codec, the
   acceptance oracle should be llama.cpp/ggml-derived bytes and expected
   floats, plus zero-effect byte identity, intended-trit/scale changes only,
   per-group collateral accounting and rotation-aware geometry.
5. **No activation localization is inherited.** The H5 trace still requires
   `dme-capture` (or another named producer) for activations and a separate
   gradient/localization producer where the method needs one.

## Reuse boundary

RustingStrata uses its own `RustingStrata License 1.0` (attribution and
same-license terms for substantial copies, with a non-resale restriction), not
an MIT license. The quant comments also identify llama.cpp's MIT-licensed
`ggml-quants.c` as upstream. This assessment therefore relies on source-level
patterns and cites the upstream sources rather than copying substantial
RustingStrata code into zed-kask. Any future decision to vendor or depend on it
needs a separate license review and an operator ruling.

## Sources

Run `acdd9fec3e335006` records the repository, pinned tree, documentation and
source extracts. Load-bearing pages:

- `docs/LORA.md` (supported architectures, warning/skip behavior, alpha/rank
  formula, F32 baking cost, and the explicit lack of llama.cpp comparison)
- `docs/MODELS.md` (Qwen3.5/Bonsai architectures, Q2_0 and PTQ1_0 support)
- `src/model.rs` (`Lora`, `load_lora`, `Model::apply_lora`, runtime delta)
- `src/weights.rs` (`Weights::bake_lora`, PTQ1_0 repack)
- `src/quant/mod.rs` (Q2_0/PTQ1_0 dequantization and layouts)
- `src/gguf.rs` (`write_gguf_file` temp + rename)
- `tests/quant.rs`, `tests/quant_ggml.rs` (independent decoder fixtures and
  PTQ1_0/Q2_0 equivalence)
- `LICENSE.md`

Vasyl Trefilov. (n.d.). *RustingStrata: Pure-Rust GGUF inference engine*. GitHub.
Retrieved December 16, 2026, from https://github.com/RustingStudio/RustingStrata