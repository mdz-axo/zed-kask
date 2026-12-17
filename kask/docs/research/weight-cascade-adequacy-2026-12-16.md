# Weight-Cascade Adequacy — Program State (2026-12-16)

## Purpose

Durable in-repo pointer for the Weight-Cascade Adequacy and Curator–LoRA
Research Program. The working artifacts live outside the repository at:

`~/Documents/zk-data/skills/task-breakdown/2026-12-16-weight-cascade-adequacy/`

This note records operator decisions and the current gate state. It is not a
DesignSpec, a preregistration, or evidence of a training/efficacy result.

## Operator decisions (2026-12-16)

1. **Small artifact and trainer:** approved. The 2026-10-17
   parameter-update scope ruling in
   `.agents/skills/self-improvement/SKILL.md:12,62` is superseded for this
   program only. The selected artifact is `Qwen/Qwen3-0.6B` at revision
   `c1899de289a04d12100db370d81485cdf75e47ca` (Apache-2.0; SafeTensors
   SHA-256 `f47f71177f32bcd101b7573ec9171e6a57f4f4d31148d38e382306f42996874b`).
   The training route is the standalone `kask/crates/dme-cascade` workspace
   with `aprender-train =0.78.0`, isolated from the root SQLite stack.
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
  converged: HF-3 reports weak feasibility and `testable = false` pending
  formal calibration and a frozen design.
- The standalone `dme-cascade` instrument now builds, tests, lints, and runs
  end to end. It records LoRA parameter/AdamW-state checkpoints, coupling
  contracts, replay verification, and finite-difference response
  propagators. `cargo check -p dme-harness` still passes after removing the
  conflicting optional training feature from the root workspace.
- Instrument qualification completed one real LoRA AdamW step on
  Qwen3-0.6B (loss `4.35325813293457`, optimizer step 1). Development-only
  shakedown trajectories then established exact reference/repeat/zero-delta
  sham coupling and replay (`max_abs_diff = 0.0`) and two-size signed
  response recovery at `q_a:0:0` (16 target coordinates; max response
  difference `3.6554408e-06` between deltas 0.001 and 0.01).
- These are instrument-qualification and exploratory development results,
  not efficacy or mechanism evidence. A prospective development calibration
  protocol was then frozen as
  `development-calibration-protocol-v1.json` (SHA-256
  `8bcb14010034b0ef9f7bd9b891b756ef55da85e885822ac267ee0734a586748f`).
- Formal calibration v1 ran 33 trajectories on fresh seeds 101/202/303.
  Coupling and replay were exact, but 5 of 12 recovery cases failed: the
  `v_a:0:0` local response is nonlinear at the 0.01 perturbation (one
  coordinate grew about 7.5x between sizes at seed 202), and two `q_a:0:0`
  local cases exceeded tolerance marginally. The frozen stop rule stopped
  calibration. No tolerance was relaxed and no failing coordinate was
  dropped. The report is
  `instrument/calibration-v1/calibration-report.json`.
- Protocol v2 then used per-source sizes (`q`: 0.001/0.002;
  `v`: 0.0001/0.0002), coordinate-aware f32-resolution tolerances, and fresh
  seeds 404/505/606. All `q_a:0:0` local cases passed, but `v_a:0:0` local
  failed at two of three seeds: at `delta=0.0001` the `v_a:0:4` response was
  `0.0210`, `0.0073`, and `0.0811` across seeds, so the v1-derived
  quadratic model did not transport. All next-layer targets were below the
  precision floor. V2 was the third and final attempt; the calibration
  program stops with a partial dossier. The report is
  `instrument/calibration-v2/calibration-report.json`.
- No experiment declaration, variant registration, seal, fitness record,
  final evaluation, selection, Curator-data use, adapter activation, or
  publication has occurred. No confirmatory or final outcome has been
  inspected. The exposure ledger records 74 development-only trajectories
  and no registry writes.
- A separate-session grill review found five principal gaps: no executable
  empirical substrate, no computable primary contrast yet, no precision basis,
  incomplete adjudication semantics, and uninstantiated governance roles.
  The empirical substrate now exists; the other gaps remain open.

## Trainer and artifact reconnaissance

- `aprender-train` 0.78.0 is qualified for frozen-base LoRA training on
  Qwen3-0.6B through the standalone workspace. Version 0.68.2 matches the
  root SQLite stack but its LoRA backward exceeded 180 seconds; 0.78.0
  completed the qualified step in seconds. The 0.78.0 dependency requires
  `rusqlite 0.41` / `libsqlite3-sys 0.39`, so it cannot join the root
  workspace's `rusqlite 0.32` / `libsqlite3-sys 0.30` without a broad,
  unrelated upgrade.
- The local llama.cpp `examples/training/finetune.cpp` is an unbuilt,
  FP32-oriented WIP example. It is not a qualified training route.
- No clean base Qwen3.5-0.8B GGUF was found. The local Qwen3.5-0.8B files are
  edited or patched artifacts. Available base GGUFs are quantized Ollama
  imports whose official identity, license, architecture support, and
  training suitability remain unqualified.
- The 2026-10-17 operator ruling in
  `.agents/skills/self-improvement/SKILL.md:12,62` is superseded for this
  program only. It remains in force elsewhere.

## Current blockers

1. A prospective development calibration protocol (expected signed-response
   scaling, recovery oracle, tolerance formula/inputs, precision target,
   minimum perturbation sizes, replay tolerance, and pass/fail/stop behavior)
   before formal calibration runs.
2. The minimal ontology ruling decision: `murmuration` only if a durable
   derived primitive is wanted; all other terms remain coarse and
   non-primitive.
3. Reconciliation of concurrent uncommitted `dme-harness` changes before any
   later Rust integration; the standalone instrument does not depend on
   those edits.
4. An independent grounding auditor with no S1–S7 authorship or execution
   role before Phase 4 interpretation.

## Commit

Initial research note and index entry: `c7246589e5`. Trainer reconnaissance:
`fb52160fc7`. Phase 1 standalone instrument and state update:
`0d54fa5f25451fa60a4e08ef884933295459591a`. Calibration v1 recovery-failure
record: `dc7f3d36fc29ccd14775dee9e979fadf4820296a`. Calibration v2
attempt-bound stop: `90f696bcbfe100a4093e166008f64058a732ae42`. Each commit
is pathspec-scoped; concurrent `dme-harness` edits remain unstaged and
uncommitted by this program. Operator acceptance and program stop:
`df0386438443d847ba79e37f23a2016f1f64500c`.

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
| `phase-1-receipt.json` | Instrument qualification, exploratory shakedown, recovery, and claim boundary |
| `instrument/` | Qualification, development trajectories, coupling/replay reports, and two-size responses |

## Program stop

On 2026-12-17 the operator accepted the partial dossier and stopped the
program at the instrument attempt bound. The dossier shows that this f32
finite-difference route qualifies `q_a:0:0` local response but not
`v_a:0:0` across seeds, and cannot measure next-layer propagation at this
horizon. A new instrument route — higher-precision (f64) or
analytic/implicit-Jacobian training, plus an optimizer-state diagnostic —
would require new program lineage and operator approval; none is authorized.
No DesignSpec freeze, experiment declaration, confirmatory/final access,
Curator data use, adapter activation, or publication occurred.
