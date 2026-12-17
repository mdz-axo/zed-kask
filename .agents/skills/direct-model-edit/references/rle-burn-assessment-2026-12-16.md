# RLEdit, Burn, AlphaEdit, NSE and AnyEdit — assessment

Date: 2026-12-16. Research run: `cdca4615b19bd915` (completed). This note was
restored from the run ledger after the earlier working-tree copy went missing;
the claims below are the run's verified source assessments, not new checks.

## Decision

Do not adopt RLEdit or Burn as current DME components. Keep the llama.cpp
serving route and the harness's small, exact rank-one GGUF/LoRA producer. Use
the method literature as design evidence only; reference implementations are
not Python dependencies for this Rust-only program.

## RLEdit — reinforced lifelong editing

RLE (Li et al., 2025; arXiv:2502.05759v4; ICML 2025) formulates lifelong
editing as an MDP and trains a hypernetwork from fine-tuning gradients with
reward components. It is not a training-free localized edit, and its reported
evaluation is factual-knowledge editing. The method may inform a future
learned sequential-edit executor, but it does not supply a GGUF/LoRA edit
surface, a random-direction control, or evidence for the current reasoning-
behavior target. Do not route the DME skill through it.

## Burn — Rust training framework

Burn 0.22 provides tensors, autodiff, modules, optimizers, runtime backend
selection and LoRA training primitives. `Lora` is a training-oriented
`Reparameterizer` that freezes rank-2 base weights and attaches trainable
adapters scaled by `alpha/rank`; `LoraAdapter` stores `a`, `b` and `scale` and
computes `base + scale*(a@b)` with optimizer/record integration. These are
useful training abstractions, not evidence of llama.cpp adapter compatibility.

Burn is not a drop-in base for this program because:

- the GGUF import issue `tracel-ai/burn#1187` remained open in the inspected
  record; a Burn model architecture must be constructed before weights can be
  imported, and no native GGUF import was verified;
- `Lora`/`LoraAdapter` do not emit the GGUF `NAME.lora_a`/`NAME.lora_b` contract
  or prove llama.cpp graph insertion, adapter scale, or activation capture;
- `Burn-LM` was archived on 2026-09-04 and cannot be the capability base;
- `tracel-ai/models` has Rust examples but also Python tooling and its own
  model-construction path, so adopting it would create a second model/runtime
  stack rather than replace the existing llama.cpp route.

Burn remains a possible future Rust training executor if a learned editor is
authorized. It is not needed for a specified rank-one edit and does not close
the capture/serving measurement gaps.

## AlphaEdit — null-space preservation

AlphaEdit (Fang et al.; arXiv:2410.02355) projects updates into a null space
constructed to preserve existing knowledge, then applies a closed-form update.
The projection is independent of the new knowledge and can be computed once.
That is relevant to preservation, but the paper does not establish the
harness's proposed mapping to a rank-one trigger or the 0.1% surface cap.

The current disposition is **blocked pending a support-preserving
construction**: an AlphaEdit-style projection generally touches the full
matrix support, while DME-2 admits at most 0.1% of weights. A sparse/support-
preserving construction and zero-collateral gates are required before any
behavioral test; a dense projection cannot be smuggled in under the cap.

## NSE — neuron-level sequential editing

NSE (Jiang et al., 2025; DOI `10.18653/v1/2025.acl-long.815`) uses weight
rewinding, activation-ranked neuron selection and iterative multi-layer
updates, with optimized target hidden states and least-squares parameter
updates. It is the next H5 localization candidate because it names a
localization signal and a candidate edit, but it is not a drop-in rank-one
producer. The H5 trace must bind: activation/gradient capture → neuron
selection → least-squares edit → matched random-neuron/sham control →
sequential preservation measurement.

## AnyEdit — long-form knowledge

AnyEdit (Jiang et al.; arXiv:2502.05628) chunks long-form knowledge
autoregressively, optimizes target hidden states with gradients, and applies
least-squares parameter updates. The authors state that it is not explicitly
optimized for lifelong editing. It belongs to a future long-form edit track,
not the current localized reasoning-behavior slice.

## Consequence for the next experiment designs

- Keep the current direct/LoRA producer; do not add a training framework or a
  second runtime to obtain a rank-one edit.
- Treat AlphaEdit-style preservation projection as a blocked design candidate
  until a support-preserving construction exists.
- Treat NSE as the next H5 trace, with its capture and gradient/least-squares
  producers named before execution.
- Any learned-editor track requires a separate operator-authorized design and
  experiment-MCP registration; unit tests and these method comparisons are not
  efficacy evidence.

## Sources

Run `cdca4615b19bd915` records the full papers and source pages, including
`https://arxiv.org/html/2502.05759v4`, `https://burn.dev/docs/burn/module/struct.Lora.html`,
`https://burn.dev/docs/burn/module/struct.LoraAdapter.html`,
`https://github.com/tracel-ai/burn/issues/1187`,
`https://github.com/tracel-ai/burn-lm`, `https://arxiv.org/html/2410.02355`,
`https://arxiv.org/html/2410.04045`, and `https://arxiv.org/html/2502.05628`.