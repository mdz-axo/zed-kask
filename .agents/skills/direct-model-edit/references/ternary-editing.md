# Ternary / 1.58-bit model editing — decision note

Date: 2026-12-16. Research run `cf762c5bb1fa0a3f` (completed). Full evidence log and candidate falsifiers: `~/Documents/zk-data/skills/direct-model-edit/ternary-editing-assessment-2026-12-16.md`.

## Decision

**Do not prefer ternary models as the first direct-editing surface.** Bonsai is eligible by recency and valuable as a deployment target and adapter-host stress test, but storage density is not editability. Keep BF16/F16 GGUF and runtime LoRA as the primary edit-research routes. A ternary experiment is admissible only in one of two forms:

1. a runtime adapter on the byte-identical Q2_0 base, if llama.cpp's LoRA path is verified on this architecture/format; or
2. a direct-ternary feasibility study after an exact codec, rotation-aware geometry and zero-collateral gates exist.

Direct Q2_0 writing is unsupported and fails closed. No ternary behavioral edit, adapter run or efficacy experiment has been executed.

## Why the format is not automatically easier

Bonsai stores `w_i = s_g t_i`, `t_i ∈ {-1,0,+1}`, with one FP16 scale per 128-weight group, in a blockwise Hadamard basis (PrismML, 2026a).

- **Trit flips with a fixed scale** are exact and auditable but discrete: one weight can change only by `0`, `±s_g`, or `±2s_g`. This is a different, coarser operator than a continuous rank-one update.
- **Scale edits** change all 128 weights in the group (`Δw_i = t_i Δs_g`) and must count as group-coupled surface, not as a one-weight edit.
- **Float edit followed by re-ternarization** is another quantization pipeline. Small updates can be rounded away; a sham re-ternarization and a per-build noise floor are required.
- **The stored basis is rotated.** The runtime computes `f(x) = W(Rx)`. Under the card's stored-matrix convention, a desired original-basis update `ΔW_orig = u kᵀ` must be stored as `ΔW_orig Rᵀ = u(Rk)ᵀ`; applying an unrotated trigger edits the wrong subspace. This is an additional proof obligation, not a simplification.
- **The runtime is part of the artifact.** Q2_0 runs on stock llama.cpp b11556+; PTQ1_0 is under upstream review and PQ2_0 currently needs PrismML's fork. A result on one does not transfer to another.

There are potential advantages: discrete flips are exactly auditable, group structure makes collateral accounting natural, and a 6–8 GB base makes copies and serving cheaper. Those are reasons to test discrete operators and adapter hosting, not to assume direct ternary editing is superior.

## Verified artifact and probes

| Field | Value |
|---|---|
| Repository revision | `prism-ml/Ternary-Bonsai-2.5-27B-GGUF` @ `28a7093cc25bc151cc2b284c5570f12ce343fdcf` |
| Recency | Bonsai created 2026-11-24; underlying `Qwen/Qwen3.8-27B` @ `37561816e66b5b9153b1b64c10968c18c1e6f4a0`, created 2026-08-05 and `lastModified` 2026-11-07 — both pass the 2026-03-15 cutoff |
| Lineage | `Qwen/Qwen3.8-27B` with `base_model_relation: quantized`; not a base/post-trained pair |
| Verified file | `Ternary-Bonsai-2.5-27B-Q2_0.gguf`, 7,673,194,848 bytes |
| SHA-256 | `84496171ca79d4d33fb45612a2afd8303ec494baf916281023b7dc9cb3b3b9fa` |
| GGUF inspection | `blk.0.ffn_down.weight` is `q2_0`, dims `[17408, 5120]`; 64 blocks; dominant type `q2_0`; selected norm/state tensors remain high precision |
| Serving | llama.cpp `b12977` returned HTTP 200 on `/health`, `/props`, `/completion`; serving only, not quality or efficacy |
| Writer probe | zero-alpha `ffn_down` edit refused with exit 1: `unsupported ggml type 42 for nbytes — add the codec before use (fail-closed, never approximated)`; exact command, input/spec hashes and stderr in `sources/writer-refusal.json` |
| Local artifact | `~/Documents/zk-data/private-inference/models/dme-panel/ternary-bonsai-2.5-27b/` |

The PTQ1_0 and PQ2_0 full artifacts are not bound. Do not infer their serving or edit behavior from Q2_0.

## Literature bearing on the decision

- **Ternary Weight Networks (Li et al., 2016):** trained ternary weights with scales and full-precision shadow parameters. A training formulation, not a post-hoc edit method.
- **BitNet b1.58 (Ma et al., 2024):** native ternary training from scratch with 8-bit activations. Bonsai is instead marked as a quantized derivative; the two should not be conflated.
- **TernaryLLM (Chen et al., 2024):** ternarizing pretrained LLMs needs learnable scales/shifts and feature/logit distillation. Accurate ternarization is an optimization problem, not a container change.
- **Young (2026):** strong low-rank abliteration edits survived GGUF k-quants down to the tested 2-bit settings on three families, while a weak edit moved unpredictably and behavior beyond refusal changed. The paper did not test ternary formats, so this is evidence for per-file measurement, not for Bonsai edit survival.
- **Yang (2026):** answers can be preserved while the information needed for the next edit is lost. Output preservation does not establish editability or re-editability.
- **Wang, Cui & Li (2026):** function-preserving SwiGLU rescalings can rotate edits and increase collateral drift; gauge-aware geometry is needed. Direct packed-INT4 editing and rotated PTQ were left open.

## Route matrix

| Route | Status | Requirement before a behavioral test |
|---|---|---|
| Direct Q2_0 edit | Unsupported; writer fails closed on type 42 | Exact codec, zero-effect byte identity, per-group collateral accounting, rotation-aware transform |
| Direct PTQ1_0 / PQ2_0 | Unsupported and runtime-fragmented | Separate codec and runtime binding; no fallback to another file |
| Dequantize → edit → re-ternarize | Unresolved | Defined quantizer/calibration, sham re-ternarization, edit-survival measurement |
| Runtime LoRA on unchanged Q2_0 | Plausible, unverified on Bonsai | Adapter/base hashes, proof the adapter is active, its graph insertion point and whether it consumes `x` or `Rx`, serving and preservation measurements |
| Merge adapter into ternary base | Not the first route | Separate sham-merged control and comparison with runtime adapter |

## Stop conditions

- A zero-effect write is not byte-identical, changes an unintended group scale/trit, or needs an approximated codec.
- A synthetic rotation-mapped update does not match the original-basis change within the declared tolerance.
- Any efficacy-arm receipt reports `unedited_elements_changed > 0`.
- The edit fails to beat a qualified sham/random control beyond the sealed per-file noise band, or DME-2c/DME-2d/DME-3 refuse or return null.
- llama.cpp cannot load or activate the adapter, or the adapter route has no measured preservation/attribution advantage.

`ternary weight network` returns `resolution: null` under the current resolver; it remains the literature's term and a coverage limitation, with no ontology tag, private redefinition, or substitute category.

## References

Chen, T., Li, Z., Xu, W., Zhu, Z., Li, D., Tian, L., Barsoum, E., Wang, P., & Cheng, J. (2024). *TernaryLLM: Ternarized large language model*. https://arxiv.org/abs/2406.07177

Li, F., Liu, B., Wang, X., Zhang, B., & Yan, J. (2016). *Ternary weight networks*. https://arxiv.org/abs/1605.04711

Ma, S., Wang, H., Ma, L., Wang, L., Wang, W., Huang, S., Dong, L., Wang, R., Xue, J., & Wei, F. (2024). *The era of 1-bit LLMs: All large language models are in 1.58 bits*. https://arxiv.org/abs/2402.17764

PrismML. (2026a, September). *Ternary Bonsai 2 27B: A 27B ternary reasoning model*. https://github.com/PrismML-Eng/Bonsai-demo/blob/main/bonsai-2-27b-whitepaper.pdf

PrismML. (2026b, November). *Ternary Bonsai 2.5 27B — GGUF*. Retrieved December 16, 2026, from https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF

Wang, H., Cui, Y., & Li, B. (2026). *Same function, different edits: Gauge-invariant model editing for SwiGLU language models*. https://arxiv.org/abs/2612.22004

Yang, D. (2026). *Can a weight editor still identify its target after quantization?* https://arxiv.org/abs/2612.23086

Young, R. J. (2026). *Shall I uncensor thee now or later? A tale of abliteration and quantization*. https://arxiv.org/abs/2612.06673
