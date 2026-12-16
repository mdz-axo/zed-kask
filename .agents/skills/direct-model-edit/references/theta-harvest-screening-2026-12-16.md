# Theta harvest target screening and runtime gate (2026-12-16)

Reified from the weight-space harvest thread. Use this before commissioning
any Theta-style round-trip measurement. It is a screening/runtime gate, not
a fidelity result.

## 1. Eligibility is commit-level, not `lastModified`

The nine-month rule applies to the **underlying official model's** release
or substantive update. A third-party GGUF/quantizer timestamp never
refreshes it, and neither does a metadata-only commit.

- Check `createdAt` and the commit history
  (`/api/models/<id>/commits/main`), not just `lastModified`.
- Worked example: `Qwen/Qwen3.5-0.8B-Base` shows `lastModified`
  2026-04-23, but that commit is "Upload LICENSE"; the weights are from
  2026-02-28/03-01 and remain outside the window.
- Record model id, official `sha`, release evidence, license, parameter
  count, GGUF source revision, and file SHA-256 before any weight read.

## 2. LAPE coverage is checkable without downloading weights

Fetch the safetensors header with an HTTP Range request (first 8 bytes give
the header length, then the JSON header). Generate the exact
`name: {name}, shape: {shape}` keys and check them against the bundled
`lape_index.json` (1,589,944 entries). For a GGUF target, map GGUF names to
HF names first and check the mapped keys.

Measured on 2026-12-16:

| Target | HF coverage | GGUF mapped coverage | Disposition |
|---|---|---|---|
| `Nanbeige/Nanbeige4.2-3B` | 153/201 | 153/201 | 48 misses; R4 needed |
| `LiquidAI/LFM3-1.7B-Base` | 136/286 | not checked | not clean |
| `swiss-ai/Apertus-v1.1-1.5B-Instruct` | 227/227 | 163/163 | clean; no R4 |

The 64 HF `mlp.act_fn.*` scalars per Apertus model are not GGUF tensors;
the decoded-weight writer copies every non-tensor byte, so they are
preserved without passing through Theta.

## 3. Servability is a liveness check, not fidelity

`dme-harness gguf-info` gives architecture, block count, tensor count, and
parameter count. Start the pinned llama-server, require `/health` and one
completion, then stop. Record the result as liveness only. A format or
load probe never establishes behavioral fidelity.

## 4. Time one tensor before any full round trip

A model can be eligible, in-range, fully LAPE-covered, and GGUF-servable
and still be unmeasurable because the Rust Theta path is too slow. Time
one representative tensor on the target backend before commissioning a
full model.

Measured on `model.layers.0.mlp.down_proj.weight` (25,165,824 weights,
Apertus-v1.1-1.5B-Instruct, theta-200M):

| Backend | Result |
|---|---|
| CPU `flex` | did not complete in 65 min; stopped |
| `wgpu` (`THETA_WGPU=1`) | did not complete in 20 min; stopped |

The wgpu run was not GPU-bound: the AMD GPU was ~14% busy while the
process used ~372% CPU. At the 20-minute lower bound, 163 tensors would
take ≥54 hours; on CPU, days. Neither run produced a fidelity number.

**Rule:** no full-model round trip is commissioned until a single-tensor
run completes and its per-tensor cost extrapolates to a feasible total.

## 5. Probe constraints for 4K-context models

- The probe's headroom guard requires `cap + 4096` context. A model with
  `max_position_embeddings = 4096` cannot run any positive cap without a
  larger allocated context.
- For short prompts, `--override-kv <arch>.context_length=int:8192` only
  enlarges the KV cache; positions stay inside the trained range. Record
  the override and use it identically for source and decoded runs.
- Cap selection matters: cap 64 produced 2/2 `hit_limit` on the Apertus
  DME-0 smoke rows. An all-`hit_limit` floor is degenerate. Choose a cap
  that lets the source answer, then hold it fixed across source/decoded.

## 6. Receipt identity and experiment discipline

- A receipt chain must link the base to the same composite identity the
  probe writes to `model_files`. Single-adapter receipts carry
  `model_binding_sha256 = binding_sha256(base, [adapter file sha])`;
  `dme-measure.jq` prefers it and falls back to
  `input_sha256 // base_sha256`. AD9/AD10 pin the behavior.
- Seeded adapters are format probes. A practical-equivalence result on one
  task/model is not learned-adapter efficacy and does not authorize a
  harvest build.
- Selection is human-gated: `selection_record` takes the ED-2
  `scientific_outcome` and the algedonic review card as
  `algedonic_reference`.

## Disposition

t6 stopped on runtime cost; the t8 no-build decision stands. Reopen only
with a materially faster Theta execution path and a fresh commissioning
decision.