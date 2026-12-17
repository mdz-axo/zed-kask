# DME model panel — 2026-12-16

This is the dated eligibility and artifact record for the cross-architecture editing program. It replaces the anchor-only panel for new commissions. Re-run the eligibility check at the next commission; do not carry this panel forward by age.

- **Recency rule (operator ruling 2026-12-16):** the underlying official model must have been released or officially updated within the nine months preceding commissioning. On 2026-12-16 the cutoff is 2026-03-15. Use the official creation/release date as the primary evidence. A later `lastModified` is only a refresh signal until a commit diff or vendor release note shows that the model itself was updated — the pinned Nanbeige 4.2-Base revision's 2026-08-02 change is README-only. A third-party quantizer or GGUF upload does not refresh an older model. For a base→post-trained pair, both underlying official revisions must pass and the vendor must state the relation. Every admitted row below also has a passing official `createdAt` date.
- **Model-matching research run:** `9e08d9590aebe730`.
- **Ternary research run:** `cf762c5bb1fa0a3f`; see `ternary-editing.md`.
- **Serving runtime used for the probes:** llama.cpp `b12977`, commit `1579b0254`, `~/Documents/zk-data/dme-runtime/llama.cpp-b12977/llama-b12977/llama-server`.
- **Artifact root:** `~/Documents/zk-data/private-inference/models/dme-panel/`.
- **Meaning of the serving probes:** `/health`, `/props` and `/completion` returned HTTP 200 on the named file. They establish loading/serving only, not behavioral efficacy.

## Eligible panel

| Role | Official model and revision | Official recency evidence | GGUF source revision and local artifact | SHA-256 | Probes |
|---|---|---|---|---|---|
| Nanbeige lineage stage 0: base | `Nanbeige/Nanbeige4.2-3B-Base` @ `4a38e817c14b9f2c4b69b1e05cbda90395872f6b` | created 2026-07-21 (passes); pinned 2026-08-02 commit is README-only and is not used as refresh evidence | `Mungert/Nanbeige4.2-3B-GGUF` @ `ca931d60b3064796744a10adb4b28ecc0c0ea0e5`; `nanbeige-4.2-3b/q8_0/Nanbeige4.2-3B-q8_0.gguf` (4,434,787,424 bytes) | `93f692539b68fc96c150a373883d725e6c9e86b72685ee132ddb3d075eb03fe1` | Q8_0 serving 200 |
| Nanbeige lineage stage 1: post-trained | `Nanbeige/Nanbeige4.2-3B` @ `b82e54bd609793562a75cbf9337970a93369eab5` | created 2026-07-21 (passes); the 2026-09-11 commit updates `modeling_nanbeige.py` (code, not a weight refresh), so it is not used as recency evidence; vendor metadata names the 4.2 base as parent | `bartowski/Nanbeige_Nanbeige4.2-3B-GGUF` @ `17562eefe9752007209148d5f7a6e275fc8d8077`; `nanbeige-4.2-3b/q8_0/Nanbeige_Nanbeige4.2-3B-Q8_0.gguf` (4,434,787,488 bytes) | `837ba713ef3a3b5c9aee82e5dcba07600ea7db36ae392419f982b3bfaec04ef2` | Q8_0 serving 200 |
| Nanbeige lineage stage 2: post-trained endpoint | `Nanbeige/Nanbeige4.3-3B` @ `2840e39d4ab71e0b7fc34c9ee2b3acfcae134a12` | created 2026-12-08 (passes); `lastModified` 2026-12-11; vendor metadata and card name 4.2 as direct parent | `Nanbeige/Nanbeige4.3-3B-GGUF` @ `fe50591c889c2beeb957f0bc39a9bec23783846f`; `nanbeige-4.3-3b/q8_0/Nanbeige4.3-3B-Q8_0.gguf` (4,434,786,912 bytes) and `nanbeige-4.3-3b/bf16/Nanbeige4.3-3B-BF16.gguf` (8,343,845,472 bytes) | Q8_0 `ce7e36fe9782fbe45d960d3dcca0fce46026b7cffdc7c209ddb8b10b75aad097`; BF16 `dabbb25b4fb947d991e4a2071fe89216ac7784f0bd6f4058ea75ca8874db350b` | Q8_0 serving 200; Q8_0 zero-alpha write byte-identical |
| Gemma second architecture: base | `google/gemma-4-12B` @ `1a2c7729392586f5ecddae8807ee2ef741eabb9a` | created 2026-05-23 (passes); `lastModified` 2026-10-30 | `ggml-org/gemma-4-12B-GGUF` @ `15c5280e1271f1c33c6d9176bf9f6b49f6498f06`; `gemma-4-12b/q8_0/gemma-4-12B-Q8_0.gguf` (12,669,623,008 bytes) | `36286d9a33f7c6f47fb85a9bbf6930a61f67a024eed67a5e81cce7077e028962` | Q8_0 serving 200; zero-alpha write byte-identical; nonzero Q8_0 collateral measured |
| Gemma second architecture: post-trained | `google/gemma-4-12B-it` @ `43c9d014b231474fa7212dbb48a762566c2b255d` | created 2026-05-23 (passes); `lastModified` 2026-10-30; vendor metadata names `google/gemma-4-12B` as base | `ggml-org/gemma-4-12B-it-GGUF` @ `501d13dba70e3c02b1b12c78fd9e6b08ad413960`; `gemma-4-12b/q8_0/gemma-4-12B-it-Q8_0.gguf` (12,669,641,920 bytes) | `3730903965b3e57bcad0a387110322ce66409559c356a1ae1b61701024e5ce60` | Q8_0 serving 200 |
| Ternary deployment/adapter candidate | `prism-ml/Ternary-Bonsai-2.5-27B-GGUF` @ `28a7093cc25bc151cc2b284c5570f12ce343fdcf`; quantized derivative of `Qwen/Qwen3.8-27B`, not a base/post pair | created 2026-11-24 (passes); `lastModified` 2026-11-24 | same repository revision; `ternary-bonsai-2.5-27b/q2_0/Ternary-Bonsai-2.5-27B-Q2_0.gguf` (7,673,194,848 bytes) | `84496171ca79d4d33fb45612a2afd8303ec494baf916281023b7dc9cb3b3b9fa` | Q2_0 serving 200; direct writer refuses `ggml type 42`; deferred for direct editing, candidate adapter host |

Bonsai's underlying base also passes recency: `Qwen/Qwen3.8-27B` @ `37561816e66b5b9153b1b64c10968c18c1e6f4a0`, created 2026-08-05 and `lastModified` 2026-11-07. Bonsai itself is not a base/post-trained pair and cannot supply lineage-atlas evidence. The Nanbeige 4.2-Base and 4.2 commit histories are saved at `nanbeige-4.2-3b/sources/Nanbeige4.2-3B-Base-commits.json` and `Nanbeige4.2-3B-commits.json`.

The Nanbeige 4.2 BF16 download was interrupted by the operator and is not a bound artifact. Do not resume it without direction. It is not required for the Q8_0 serving record, but it is required before a common-representation weight-delta atlas across 4.2-Base, 4.2 and 4.3.

## Excluded or deferred candidates

| Candidate | Disposition | Evidence |
|---|---|---|
| `mistralai/Ministral-3-8B-Base-2512` and `Ministral-3-8B-Instruct-2512` | **Excluded as a pair by recency.** The instruct revision is recent (`lastModified` 2026-11-24), but the official base revision was last modified 2026-01-15, before the cutoff. A newer instruct/quantizer repository does not refresh the base. | Official API metadata for both models, research run `9e08d9590aebe730` |
| `thinkingmachines/Inkling-2-Mini-Base` and `Inkling-2-Mini` | **Eligible but deferred.** The base was created 2026-12-09 and the post-trained model 2026-11-17; both pass, and the post-trained metadata names the base. The model is about 26.4B total parameters; the Q8_0 artifacts are roughly 28 GB and the available base/post GGUFs use different quantizers, adding a lineage-atlas confound. Revisit after the two primary pairs. | Official API metadata, research run `9e08d9590aebe730` |
| Bonsai PTQ1_0 / PQ2_0 | **Not bound.** Q2_0 is the verified stock-runtime artifact. PTQ1_0 and PQ2_0 have separate formats/runtime requirements; do not infer their behavior from Q2_0. | Model card and pinned tree; Q2_0 direct-write refusal |

## Q8_0 collateral finding — why direct Q8_0 is not the default edit surface

On the verified Gemma 4 12B base Q8_0 file, a one-column, one-layer `ffn_down` edit was used only as a writer-reported format probe:

- zero-alpha write: the full output file was independently compared with `cmp` and was byte-identical to input;
- `alpha = 0.01`: the writer reported 41 of 3,840 touched blocks rescaled and **1,196 unedited elements changed** (`sources/nonzero-smoke.edit-receipt.json`);
- `alpha = 0.001`: the writer reported 41 blocks rescaled and **832 unedited elements changed** (`sources/small-nonzero-smoke.edit-receipt.json`).

The nonzero outputs were deleted after their receipts were read; the collateral counts are therefore **writer-reported, not independently byte-diffed**. `weights_touched` is the addressed count, not a count of realized targeted changes; the receipt does not say how many of the 3,840 selected elements actually changed. Both strengths rescaled 41 blocks, but the receipts do not identify them; the counts alone do not show they were the same blocks. The unedited changes follow from re-quantizing all 32 values in each rescaled block. An independent per-block/selected/unselected element ledger is required before an efficacy claim.

The receipts live beside the Gemma artifact under `gemma-4-12b/sources/`. The gate module counts any `unedited_elements_changed > 0` as `collateral-change-reported`, so these direct Q8_0 geometries are not admissible for behavioral inference. This is a representation result, not a behavioral result: an expressible Q8_0 edit must not be relabeled infeasible after a null behavioral test, but it must be redesigned or rejected by the collateral gate before such a test. BF16/F16's `unedited_elements_changed: 0` means only selected values were deliberately changed; `edit_half_weighted` dequantizes, edits those values, then requantizes the whole tensor. Zero collateral depends on round-trip fidelity and fixture tests, not on selectively writing only some bytes, and it is not an independent full-tensor byte diff on these new artifacts.

**Design consequence:** prefer BF16/F16 direct edits or a runtime LoRA on an unchanged quantized base. Admit a direct Q8_0 edit only when its preflight receipt proves zero collateral for the exact geometry.

## Lineage and causal-analysis rules

1. Nanbeige's vendor-declared sequence is `4.2-3B-Base → 4.2-3B → 4.3-3B`. The arrows are **not proof of exact checkpoint descent**: vendor tags name parent model IDs, not parent revisions. Do not invent `4.3-Base`; 4.3 is the candidate endpoint, while 4.2 is scientifically relevant as its named parent. The 4.3 card also describes on-policy distillation from `Nanbeige4.3-33B`, an additional training input that a two-parent delta cannot capture.
2. Gemma's vendor-declared pair is `gemma-4-12B → gemma-4-12B-it`; it carries the same revision-level and observational limits.
3. Weight deltas across those stages are descriptive, observational candidate generators for columns/layers. They are not exact training lineage, causal "key neuron" evidence, or a behavioral edit result.
4. A causal edit claim requires a within-model intervention against that model's own sham re-save, repeat runs, seeded random-direction/column control, and preservation set. Noise bands do not transfer across models, quantizers, or runtimes.
5. The current Q8_0 files come from different quantizers in the Nanbeige lineage. A weight-delta atlas needs a common representation (BF16/F16 or explicitly verified equivalent values) and a same-representation gate before column deltas are interpreted. Do not compute a behavioral conclusion from those deltas.

## Advancement re-check (2026-12-16, later HEAD)

The rolling nine-month rule was re-applied at cutoff **2026-03-16** before
any model was used in the advancement probes (research run
`843cea6f22d01cd1`; exact evidence in
`references/advancement-gap-register-2026-12-16.md` and
`references/model-matrix-2026-12-16.md`):

- **Qwen3.5-0.8B is excluded**: the official release was 2026-03-02
  (repository created 2026-02-28), before the cutoff. The local
  `Qwen3.5-0.8B-BF16.edited15.gguf` / `Q8_0.patched15.gguf` artifacts are
  edited derivatives, not an eligible unedited target, and were not used.
- **Ministral 3 8B remains excluded**: the official base/instruct release
  was 2025-12-04/2025-12-02, before the cutoff. A newer quantizer does not
  refresh it.
- **Inkling 2 Mini Base is confirmed eligible** (released 2026-12-11;
  post-trained 2026-11-20). The local artifact is Ollama's IQ4_NL MoE
  blob; it was used only for the alternate-target `attn_output` adapter
  liveness route, not for a direct expert edit.
- **Nanbeige 4.3, Gemma 4 12B/12B-IT and Bonsai 2.5 remain eligible** and
  are the only models used for the new direct/adapter/capture probes.
  Nanbeige 4.2 was not substituted for any 4.3 route.
- **EmbeddingGemma 2** (released 2026-10-06) was used only as the G6
  embedder, not as an edit target.

Adapter receipts for those four architectures are now runtime-verified
(load by path, per-request scales 0/1/2). The Inkling capture runtime and
the Bonsai rotated-basis behavioral insertion remain explicit capability
gaps; adapter load is not behavioral validation. The 2026-12-17 follow-up
adds an adapter-aware capture verifier and a byte-stable Bonsai scale-0
capture; the scale-1 Bonsai insertion probe remains unrun pending
operator authorization after the interruption.
