# IBKE — assessment for the DME harness

Date: 2026-12-16. Research run: `0e7ef9d72a98c3fd`. Source:
Chen, Q., Wang, C., Zhang, T., & He, X. (2026). *An information-theoretic
framework for robust large language model editing*. npj Artificial Intelligence
2, 61. DOI `10.1038/s44387-026-00114-1`. Published 2026-05-18; version of
record 2026-08-07. The full article was read. This note separates paper-reported
results from locally verified behavior.

## Verdict

**Directly relevant method evidence, not a component to adopt in the current
GGUF/LoRA slice.** The Information Bottleneck Knowledge Editor (IBKE) edits FFN
output matrices with gradient-derived updates, so its geometry is relevant to
H5 and to any future low-rank experiment. But IBKE is a trained hypernetwork
method: it uses cross-attention, a variational latent representation and
edit-training. The authors also state that the current updates are relatively
high-rank and that combining IB with low-rank/rank-1 updates is future work.

The paper's linked `qizhou000/IBKE` repository is not an implementation source
today: at commit `4af791d7cdb061cd825aa233ad29e2a5967ba782` its only message
is “Code is coming soon.” The article's code-availability statement and the
repository state therefore disagree at the inspection date. No code-level
claims are made here.

The current-integration deletion test (no required caller complexity reappears
without an IBKE module; no required behavior is lost because the existing
contrast/rank-one route remains) yields **DELETE** for a standalone IBKE module
in this plan. Retain the method and evaluation evidence.

## What IBKE actually does

| Aspect | Paper-verified statement | DME implication |
|---|---|---|
| Edit target | Output linear matrices of FFNs in editing-sensitive layers: GPT2-XL layers 15–17, GPT-J layers 6–8, Qwen3-1.7B/8B layers 18–20 | A concrete H5 target family: FFN output projections. It is not evidence that those layers transfer to our models/tasks. |
| Gradient decomposition | For edit request `(q_e,o_e)`, `∇W_i = h_iᵀu_i`, where `h_i` is the input to the linear layer and `u_i = ∂ℓ_s/∂(h_iW_i)`; `s_i = h_i ⊕ u_i` concatenates them | A candidate localization/write geometry. The activation `h_i` is observable, but the output-gradient `u_i` is not produced by the inference-only capture route. |
| Latent editor | Cross-attention maps `s_i` to a Gaussian latent `z_i` with learned length `l_m = 10` and module dimension `d_m = 1920`; a second cross-attention produces a residual and token-wise scale factor | A trained hypernetwork, not a direct formula over a contrast set. The edit-training and inference graphs must be reproduced before an IBKE claim can be tested. |
| Actual write | `Ŵ_i = W_i − η_i ĥ_iᵀû_i`, applied iteratively over requests; `η_i` is trainable | A sum of token outer products is generally higher rank than one. It is not the harness's single `αdkᵀ` operation. |
| Objective | Information-transfer minimization, sufficiency for generality, and independence for locality; the total loss is SG + IL + β·ITM, with β = 0.1 and `l_m = 10` in the main configuration | Useful separation of compression, target generalization and preservation. These are optimization objectives for a trained editor, not gates that can be copied into Lisp without a measurement model. |
| Training | Learning rate 1e-4, max batch 8, early stopping after 50k steps without validation improvement, cap 1M steps; approximately 3–7 days on two A6000 GPUs per training run | A training pipeline, outside the current scope and Rust-only language boundary. It cannot be presented as a lightweight direct edit. |
| Backbones | GPT2-XL (FP32), GPT-J (FP16), Qwen3-1.7B (FP32), Qwen3-8B (FP16) | Paper backbones are not automatically eligible for our panel. Each replacement must pass the nine-month recency gate. |
| Evaluation | Reliability = top-1 target hit; generality = top-5 target hit over related inputs; locality = top-5 hit against the original model's predictions on unrelated inputs; F1 is the harmonic mean of generality and locality | Useful axes and dataset structure, but top-5 hit is weaker than exact generated-answer correctness. DME still needs its own qualified control and task-appropriate grading. |
| Mass editing | Uses a semantic retriever, top-4 entries per prompt, to avoid accumulating all weight updates; reports 3000 mixed-dataset edits | A sequential-edit stress pattern, but the hard-retrieval mechanism is another inference component, not a static adapter. |
| Ablations | Removing IB or the token scale factor hurts generality/locality; 512–1024 augmented samples capture most of the reported gain; larger β improves generality up to a point while excessive β hurts all metrics | These are paper-reported ablations on those backbones/datasets. They are hypotheses to retest, not inherited DME effects. |
| Stated limitations | High-rank updates and hard retrieval for mass editing; low-rank/rank-1 integration is explicitly future work | The decisive surface limitation for this program. |
| Availability | Article says code is public; repository inspection found only a “Code is coming soon” README | Implementation unavailable for source verification at the inspection date. |

## H5 trace: from gradient decomposition to a possible edit

1. **What it localizes.** Prior localization evidence selects FFN output
   matrices `W_i` in chosen layers. For an edit request, the method computes
   the layer input `h_i` and output gradient `u_i` rather than a
   failing-vs-progressing activation contrast.
2. **Candidate edit.** The learned editor maps the gradient signal to a
   token-wise residual/scale and writes the dense update `ΔW_i = −η_i
   ĥ_iᵀû_i`. A low-rank variant would require a separately defined
   approximation and is not the published operation.
3. **Capture/producer requirement.** `dme-capture` can produce `h_i` candidates
   such as `ffn_swiglu`. It cannot produce `u_i`: that requires a backward
   pass through the target model for the edit loss. A gradient producer is a
   named capability gap. The trained cross-attention/latent editor is a second
   gap. No capture-only implementation of IBKE is admissible.
4. **Matched control.** Any future low-rank/direct IBKE comparison needs a
   norm/surface-matched sham or random-direction control at the same layer and
   surface budget, plus the qualified seeded control required by the DME
   contract. The IB and scale-factor ablations are additional mechanism
   controls, not substitutes for the sham.
5. **Measurement.** Reliability, paraphrase/alias/multi-hop generality,
   unrelated-behavior locality, sequential-edit retention, and per-model
   quantization/serving noise. The target answer must be graded at the task
   level; top-5 probability membership alone is insufficient.

**Disposition: blocked for execution.** The format/geometry trace is clear, but
the gradient and trained-editor producers are unbound and the low-rank surface
is unresolved. This is a capability gap, not a negative efficacy result.

## Surface classification for H1/H3

- **Direct GGUF:** unresolved, not proven unsupported. GGUF can hold the
  resulting dense F16/BF16 tensor values, but no source-verified IBKE producer
  or exact-write/collateral gate exists here. The representation is not the
  same question as the training implementation.
- **Dequantize → edit → requantize:** unresolved and likely confounded by the
  per-file quantization floor; it would need a defined quantizer and a
  sham-requantization control.
- **Static LoRA adapter:** unresolved and presently unverified. The paper's
  high-rank limitation is an explicit warning against assuming a rank-one
  adapter expresses the operation. A rank-r factorization would be a new
  hypothesis with its own approximation-error and preservation measurements.
- **Ollama:** no measurement path is supplied by the paper.

## What to adopt in the plan

1. **Evaluation design.** Use separate reliability, semantic-equivalent
   generality and unrelated locality sets; include alias, multi-hop and
   relation-reverse slices when a task supports them, and cross-domain
   train/test splits when a learned editor is ever authorized.
2. **Mechanism ablations.** For a future IB-derived method, compare full
   editor, no-IB and no-scale-factor variants under one sealed eval contract.
   These are artifact/mechanism comparisons, not efficacy claims by unit test.
3. **Sequential stress.** Use 1/1000/3000-edit retention as a future
   multi-edit stressor only after a single-edit control qualifies.
4. **Low-rank candidate, blocked.** If an IBKE implementation becomes
   available, a discriminating first study is: compute the dense update,
   approximate it at the same surface budget, and test whether the low-rank
   form retains reliability/generality/locality beyond the sealed noise band.
   The falsifier is that the low-rank form fails that comparison or the
   localization fails to beat the qualified random-direction control. A null
   result blocks the edit; it is not explained away.

## Falsifiers and reopening conditions

- **Code availability:** a substantive implementation commit replacing the
  “coming soon” placeholder would reopen source-level module assessment.
- **Low-rank expressiveness:** if an independently measured rank-r
  factorization of IBKE's update matches the dense update's target and
  preservation behavior at equal surface budget, the static-LoRA route can be
  reclassified; otherwise it remains unresolved/unsupported as measured.
- **Localization necessity:** if the gradient-derived direction does not beat a
  qualified norm/surface-matched random-direction control, the H2/H5 candidate
  is rejected for that model and surface.
- **IB mechanism transfer:** if no-IB and full-IB variants are tied within the
  sealed noise band on a recent model/task, the paper's IB benefit does not
  transfer to that setting.

## Ontology

`direct model editing` is anchored to derived `llm_editing`; `low-rank
adaptation` to `cso:low-rank_adaptation`. `information bottleneck` resolves
only to a coarse 5W1H anchor at present; it is used here as the paper's named
method, not as a privately defined load-bearing design term. An operator ruling
is required before using it as one.

## Reference

Chen, Q., Wang, C., Zhang, T., & He, X. (2026, May 18). An information-
theoretic framework for robust large language model editing. *npj Artificial
Intelligence, 2*, 61. https://doi.org/10.1038/s44387-026-00114-1