<!-- Manual-read orientation and reference, not the binding rules surface.
`.rules` is auto-loaded and wins in RULES_FILE_NAMES (first match). This is a
README for agents: keep action-changing repository guidance here, procedures
in SKILL.md, and explanation/reference in kask/docs/. -->

# Agent Operating Guide — zed-kask

**zed-kask** is a minimal-cost-divergence fork of Zed grown into a
**co-research environment**: the human holds question, judgment, and veto;
agents hold instruments, methods, and memory
(`kask/docs/architecture/core/co-research-environment.md`). The `kask/` tree
holds hKask libraries and MCP servers; `hkask-` is the usual prefix
(`kask_bridge` and `dme-harness` excepted). Version: root `Cargo.toml`.

Read `.rules` first for binding discipline. The grounding charters are
`kask/docs/architecture/core/magna-carta.md` (P1–P4),
`kask/docs/architecture/core/PRINCIPLES.md` (P1–P12), and
`kask/docs/architecture/core/magnifica-humanitas.md` (V1–V8); the values
charter's discernment test is "does this make human life more human?"
Factual claims below are IS (live, checked); intended surfaces are marked OUGHT.

Composition references: [AGENTS.md](https://agents.md/), [AAIF guidance](https://aaif.io/blog/writing-an-effective-agents-md),
[RFC 2119](https://www.rfc-editor.org/rfc/rfc2119.html), [Diátaxis](https://diataxis.fr/).

## Local Settings

Resolve local values before acting: Settings → Kask (`kask` in settings.json)
wins over `HKASK_*` environment variables, which win over platform defaults:

- `kask.data_dir` → `HKASK_DATA_DIR` → `~/.local/share/zed-kask`; skills are
  `{data_dir}/skills/`, databases/agent state under `{data_dir}/`.
- `kask.artifacts_dir` → `HKASK_ARTIFACTS_DIR` → `~/Documents/zk-data` for
  visible artifacts.
- `kask.corpus.template_root` overrides `{data_dir}/skills/registry/` (its
  `templates/` child). Readers: `KaskSettings::resolved_data_dir()`,
  `resolved_artifacts_dir()`, `resolved_template_root()`; `mcp_env()` injects
  `HKASK_DATA_DIR`, `HKASK_ARTIFACTS_DIR`, `HKASK_TEMPLATE_ROOT` per server allowlist.
- `kask.mcp.load_default` + `kask.mcp.overrides` decide the locally loaded MCP
  set; `kask.models.*` decides models.
- `kask.curator.*` (always-on/interaction mode), `kask.memory.*`,
  `kask.private_inference.*`, and the domain section you touch are settings
  too: read them before assuming behavior.

## Skill System

A skill **is** a `SKILL.md` body injected by the `skill` tool; optional `.j2`
templates under `kask/registry/templates/<skill>/` are rendered through
`render_template`. The body is the procedure — do not move procedures here.

- **Create** → `create-skill`. **Validate/edit/audit/prune** → `skill-maintenance`. **Route/acquire** → `skill-discovery`.
- **Project-local:** `.agents/skills/<name>/SKILL.md`. **Global:** `{data_dir}/skills/<name>/SKILL.md` (resolve `kask.data_dir` per Local Settings) — seeded at startup; core skills are always overwritten, non-core skills are seed-if-missing; retired copies are preserved with a warning unless reliable seeder-ownership proof is available.
- **Templates:** `kask/registry/templates/<skill>/*.j2` in dev; in production the effective `kask.corpus.template_root`, or `{data_dir}/skills/registry/templates/` by default.
- `skill-discovery` routes a task to installed skills and detects/evaluates gaps; it does not author skills.
- **Artifact placement:** durable companion resources belong in skill source only when referenced by a live consumer (`SKILL.md`, code, tests, docs, or a receipt fence). Generated run output goes to `{artifacts_dir}/skills/<name>/{date}-{run}/` with `manifest.json`; never into `.agents/skills/`, `{data_dir}/skills/`, or the top level of the artifacts tree. Canonical layout, cleanup, and logging: `kask/docs/architecture/standardized-artifact-storage.md`. Source gate: `bash kask/scripts/check-skill-artifact-hygiene.sh`; local audit: `bash kask/scripts/audit/zk-data-layout-audit.sh`.

## Divergence & Upstream Seam

`zed-kask` is a **minimal-cost divergence** fork: minimize ongoing merge,
maintenance, and cognitive cost, not raw edit count. **`DIVERGENCE.md`** is the
authoritative register of every D-seam and operator-approved elimination.
Everything under `kask/` is additive; outside it, only registered seams, their
supporting files, and the root `Cargo.toml` workspace arrays belong.

- Before touching `crates/` (upstream), consult `DIVERGENCE.md` for the seam and its pins.
- **§13.1:** hKask crates NEVER depend on zed-kask crates; zed-kask depends on hKask. The sole bidirectional seam is `kask_bridge` (D8), enforced by `kask/scripts/check-hkask-no-zed-deps.sh`.
- Upstream sync follows `DIVERGENCE.md` §"Upstream-sync runbook": preflight, merge, resolve the named D-seam and non-D-seam surfaces, then run the full gate. Do not rely on a summary here.

## MCP Servers

hKask's built-in MCP servers are launched by the in-process governed
`McpRuntime` (`kask/crates/hkask-mcp/src/runtime.rs`) as stdio child
processes. Single spawn authority: kask servers are NOT registered with zed's
per-project `ContextServerStore`. `McpRuntime::invoke` meters and dispatches;
it does not authorize.

- **Runtime registry:** `BUILT_IN_MCP_SERVERS` in `kask/crates/kask_bridge/src/mcp_servers/catalog.rs` (re-exported by `mcp_servers.rs`); install roster in `kask/scripts/build/mcp-servers.txt`, CI-matched by `check-mcp-servers.sh`. The `kask/mcp-servers/hkask-mcp-*` directory is the on-disk set.
- **Catalog and behavior:** `kask/docs/reference/mcp-servers/README.md`; exact tool surfaces pinned by `tool_surface_pin!` and `check-mcp-registration.sh`; tool-behavior contracts by `check-mcp-tool-tests.sh`.
- **Authority:** parent-held grant ∩ requested `tool_allowlist` for inference-IPC worktree dispatch, plus per-server env/credential allowlists (D3/D8). The call meter is a runaway-loop breaker, not a capability check.
- **§13.1 at the MCP boundary:** MCP servers do not link `kask_bridge` or zed-kask crates. Host inference/embedding and editor-gated operations cross `HKASK_INFERENCE_SOCKET` to `kask_bridge::InferenceIpcServer` in the editor process.

## Skill Activation

The current catalog is `.agents/skills/` (project) and the effective
`{data_dir}/skills/` (global; resolve per Local Settings).

| Situation | Activate / call |
|---|---|
| Before writing or reviewing code | `coding-guidelines`; for Rust also `idiomatic-rust` |
| Test-first or exploratory quality | `tdd`; `bug-hunt` |
| Hard bug or regression | `diagnose` → `bug-hunt` |
| Low confidence / competing hypotheses | `metacognition` → `falsifiability`; `improv` for divergent exploration |
| Module design / simplification | `code-simplifier` (read-only triage; caller-owned handoffs from `production-readiness`, `refactor-architecture`, and `code-review`) → `essentialist` → `deep-module`; `refactor-architecture` for migration |
| Prompt/scaffold evolution | `metacognition` → `self-improvement` |
| Any variant or efficacy comparison | `experimental-design` → `hypothesis-testing` → experimentation MCP |
| Skill routing / capability gap | `skill-discovery`; decompose first with `task-breakdown` when useful |
| Multi-agent coaching / boards | `kata-improvement`, `improv`, `kanban-task-management` |
| Domain terms and relations | `onto_anchor`; blank/unmatched terms return `resolution: null` — state the limitation, proceed without an ontology tag, and never invent a definition or substitute category; legitimate exact SUMO matches remain traversable |
| Reference-model & pinned API grounding | Follow `kask/docs/architecture/core/source-driven-practice.md` (Stratum 1 `zk-ref-open` / `onto_anchor`; Stratum 2 `Cargo.lock` / local crate source / official versioned docs) |
| Deterministic computation / proof / scaffolding | `lisp_eval`, `lean_check`, `render_template`, `unfold_plan` |

Curator/regulation: `pragmatic-cybernetics`, `pragmatic-semantics`, `metacognition`, `superforecasting`.

## Prohibitions

| # | Prohibition | Principle | Enforcement |
|---|---|---|---|
| 1 | No `todo!()`, `unimplemented!()`, `#[deprecated]`, or stubs | P5 · P3 | Workspace lint profile denies `todo` via `check-clippy.sh`; local `./script/clippy --deny warnings`; review for the rest |
| 2 | No anonymous agency — every action has an accountable host identity | P12 · P1 | Code review; WebID/attribution boundaries |
| 3 | No hidden parameters or admin-gated settings | P3 | Code review |
| 4 | No pass-through abstractions | P5 · P7 | `deep-module` / `essentialist`; code review |

## Key Gates

`.github/workflows/kask-invariants.yml` is authoritative.

| Gate | Script / method |
|---|---|
| No Python under `kask/` or fork workflows | `kask/scripts/check-no-python.sh` |
| No `Result<_, String>` in hkask library code | `kask/scripts/check-string-errors.sh` |
| MCP tool-behavior tests / registration pins / roster | `check-mcp-tool-tests.sh`, `check-mcp-registration.sh`, `check-mcp-servers.sh` |
| Regulation namespace invariant | `kask/scripts/check-reg-canonical.sh` |
| Deleted upstream crates/surfaces stay absent | `check-banned-crates.sh`, `kask/scripts/build/check-zed-isolation.sh` |
| No source-shipped DB passphrase | `kask/scripts/check-no-default-passphrase.sh` |
| Test expectation contract freshness | `kask/scripts/check-test-contract-freshness.sh` |
| Unused crate dependencies | `cargo machete` in `script/clippy` (local) |
| No visual monitoring infra (Grafana/Prometheus) | Review-enforced |

## Build & Test

- Pre-flight & local CI guidance: `bash kask/scripts/check-ci-static.sh --plan` (prints the exact local commands covering every affected `.github/workflows/kask-invariants.yml` job for your diff; `--run-plan` executes them; `--fast` runs the ~25s static/hygiene/citation/duplication battery; `--full` matches the CI `check` job 1:1).
- Build: `cargo build`.
- Kask tests: `bash kask/scripts/test` (nextest, `[profile.kask]`; `--cargo` is the serial cargo fallback). The default package set is `hkask-*`, `kask_bridge`, `dme-harness`, and every server in `kask/scripts/build/mcp-servers.txt`.
- Scoped iteration: run the touched crate's tests; before finishing, run the validation appropriate to the change and report the actual command and result.
- Lint: `bash kask/scripts/check-clippy.sh` (kask CI workspace profile) and `./script/clippy` (local `--deny warnings`, includes kask-scoped `cargo machete`). Format: `bash kask/scripts/check-rustfmt.sh` (zed-kask workspace members; vendored Ardia sources under `vendor/` are excluded per D144).
- Main pushes also run `cargo check -p zed`; the workflow defines every other gate.

## Tooling Policy

Binding language rule: `.rules`; enforcement: `kask/scripts/check-no-python.sh`.
Scripts live in `kask/scripts/`; remove one-off artifacts before commit.

## Maintenance

Update this file in the same change that moves a command, boundary, or
architecture fact; stale instructions are worse than none. Remove guidance
that a gate now enforces. Apply `.rules` rules hygiene; incident traps stay in
`kask/docs/reference/agent-trap-history.md`.

> Docs map: `kask/docs/README.md` · Reference: `kask/docs/reference/` · Architecture: `kask/docs/architecture/` · Diátaxis: `kask/docs/diataxis/`
