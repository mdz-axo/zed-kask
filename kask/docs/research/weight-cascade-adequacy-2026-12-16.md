# Weight-Cascade Adequacy — Program State (2026-12-16)

## Purpose

Durable in-repo pointer for the Weight-Cascade Adequacy and Curator–LoRA
Research Program. The working artifacts live outside the repository at:

`~/Documents/zk-data/skills/task-breakdown/2026-12-16-weight-cascade-adequacy/`

This note records operator decisions and the current gate state. It is not a
DesignSpec, a preregistration, or evidence of a training/efficacy result.

## Operator decisions (2026-12-16)

1. **Small artifact and trainer:** approved in principle. The exact artifact
   and training route remain unselected. The approval must explicitly
   supersede the 2026-10-17 parameter-update scope ruling in
   `.agents/skills/self-improvement/SKILL.md:12,62` before training work
   begins.
2. **Ontology rulings:** the minimal path is requested. Only `murmuration`
   needs a ruling if it is to become a durable derived primitive; the other
   coarse terms may remain non-primitive while the program uses published
   equations as external mathematics.
3. **Plan shape:** accepted — seven top-level graph nodes with session-sized
   subordinate tasks and Rust behind a fresh planning gate.
4. **Later-binding governance:** role holders, source-specific retention,
   task/retention suites, quality/retention margins, compute ceilings, and
   detailed rollback behavior may be resolved as work proceeds. They become
   binding when frozen in the relevant DesignSpec, dataset manifest, or
   activation request. They do not block Phase 0 or instrument qualification,
   but no Curator data use, candidate registration, or activation may occur
   until the applicable items are resolved.
5. **Publication/scraping boundary:** no publication or scraping happens
   autonomously. Listening is read-only and occurs only at the user's
   direction or under explicit broad user authorization. Speaking/publication
   occurs only at the user's direction for a destination or under an explicit
   broad authorization such as the Nostr auto-publishing setting.
   Authorization must be explicit, scoped, revocable, and logged; it is never
   inferred. Adapter activation does not imply publication authorization.
6. **Commits:** work is double-checked and committed as it proceeds, using
   pathspec-scoped commits that preserve concurrent sessions' edits.

## Current state

- Phase 0 semantic/baseline dossier, ontology-ruling register, source
  register, task plan, preliminary discriminating design, and separate
  Curator–LoRA governance/evaluation drafts are complete.
- The preliminary design is admissible and internally aligned but not
  converged: HF-3 reports weak feasibility and `testable = false` pending the
  small artifact, real trainer, and Phase 1 calibration.
- No model run, training run, intervention trajectory, experiment
  declaration, efficacy claim, or Rust implementation has been produced.
- No confirmatory or final outcome has been inspected. The exposure ledger
  records reserved partitions and the absence of registry writes.
- A separate-session grill review found five principal gaps: no executable
  empirical substrate, no computable primary contrast yet, no precision basis,
  incomplete adjudication semantics, and uninstantiated governance roles.

## Trainer and artifact reconnaissance

- `aprender-train` 0.78.0 is available on crates.io (MIT, Rust 1.87). It
  advertises autograd, LoRA/QLoRA, GGUF export, and Qwen-family code. GGUF
  export and Qwen-family support do not establish GGUF-as-training-input or
  Qwen3.5-0.8B compatibility; both remain unverified.
- The local llama.cpp `examples/training/finetune.cpp` is an unbuilt,
  FP32-oriented WIP example. It is not a qualified training route.
- No clean base Qwen3.5-0.8B GGUF was found. The local Qwen3.5-0.8B files are
  edited or patched artifacts. Available base GGUFs are quantized Ollama
  imports (Qwen3-Reranker-0.6B Q8_0, PapersRAG-1.5B Q4_K_M,
  MiroThinker-1.7-mini Q4_K_M, Bonsai-8B Q4_K_M, Fortytwo-14B Q4_K_M), whose
  official identity, license, architecture support, and training suitability
  remain unqualified.
- The 2026-10-17 operator ruling in
  `.agents/skills/self-improvement/SKILL.md:12,62` makes parameter updates
  out of scope and records removal of the training server, `lora-training`
  skill, and adapter lifecycle. The 2026-12-16 approval in principle must
  explicitly supersede that ruling before training work begins.

## Current blockers

1. Explicit confirmation that the 2026-10-17 parameter-update scope ruling is
   superseded for this program, plus selection of a clean small artifact and a
   qualified training route.
2. The minimal ontology ruling decision: `murmuration` only if a durable
   derived primitive is wanted; all other terms remain coarse and
   non-primitive.
3. Reconciliation of concurrent uncommitted `dme-harness` changes before
   Phase 1 freezes its instrument baseline.
4. An independent grounding auditor with no S1–S7 authorship or execution
   role before Phase 4 interpretation.

## Commit

Initial research note and index entry: `c7246589e5`.

## Artifact map

| Artifact | Role |
|---|---|
| `semantic-baseline-dossier.md` | Operational semantics, propagator, coupling contract, baselines, candidate coarse-graining, claim register |
| `ontology-rulings.md` | Anchor register and minimal ruling recommendation |
| `source-register.json` | Source identities, verification states, and limits |
| `plan.md`, `todo.md` | Seven-node plan with session-sized subordinate tasks |
| `hypothesis-spec.md` | Preliminary HypothesisSpec and claim labels |
| `rival-counterfactual-matrix.md` | Rivals, counterfactuals, discriminating tests, auxiliary failures |
| `candidate-designs.md` | Four candidate designs and selection rationale |
| `design-spec-v0-draft.json` | Development-only DesignSpec draft; not frozen |
| `executor-schema.json` | Real executor report contract |
| `exposure-ledger.json` | Partition and outcome-access record |
| `curator-lora-governance.md` | Consent, provenance, privacy, activation, rollback, publication boundary |
| `curator-lora-evaluation-design.md` | Separate offline evaluation lifecycle |
| `grill-review.md` | Independent separate-session gap examination |
| `phase-0-receipt.json`, `preliminary-design-receipt.json` | Gate and validation receipts |

## Next gate

Explicit scope-ruling supersession and selection of a clean small artifact plus
a qualified training route, followed by development-only calibration. No
training or activation work is authorized before that gate.
