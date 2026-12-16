<p align="center">
  <img src="kask/assets/zk-icon.svg" alt="Zed-Kask" width="128" height="128" />
</p>

# Zed-Kask

[![Zed](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/zed-industries/zed/main/assets/badge/v0.json)](https://zed.dev)

**Current release:** [`v0.42.3`](https://github.com/mdz-axo/zed-kask/releases/tag/v0.42.3) (Linux x86_64). The archive carries its own SHA-256 checksum, and the matching `zk-ref-open` corpus run is `80afd001ac95ef1f3bea17cdbdb3828c9824b1db887933e475a49e18ad0a13ed`.

**Zed-Kask** is a **minimal-cost divergence** fork of [Zed](https://zed.dev) grown into a **co-research environment**, with the hKask platform compiled in-process: one clone, one build, one CI. The editor and inference surfaces are Zed's (with unused upstream subsystems — real-time collab/calls/LiveKit, Jupyter/journal, Zed-Pro onboarding/feedback, Copilot/Codestral, unused cloud LLM providers, Sentry crashes, Zed Cloud search, and outbound telemetry uploads — cleanly removed or silenced under D90, D114, and D116–D123, and third-party/external agent harnesses removed under D129). The research platform — skills, an 11-server MCP tool fleet, the Curator, native steer panels, media and Nostr research workspaces, sovereign memory, and sealed experimentation — is Kask's, delivered as native editor surfaces rather than a separate daemon or hosted service.

See [`kask/docs/architecture/core/co-research-environment.md`](./kask/docs/architecture/core/co-research-environment.md) for the platform thesis and [`kask/docs/architecture/core/magnifica-humanitas.md`](./kask/docs/architecture/core/magnifica-humanitas.md) for its values charter.



`DISCLAIMER: The Kask side of the code has been built using agents as a tool for me in my research work.  I am not a professional coder, and am not trying to become one.  I am just using tools and sharing what I have found / built for others to use and learn from as well if it's useful to them.  I do not pretend to have come up with any unique solutions to anything -- which is why I have tried to be careful to track the reference models or design patterns which components of the code are built on, and also why I am sure there are better ways to build each individual component on the Kask side of the code.`



## The contract

- **Local, single-user, human-chaired.** Not a cloud platform, not an autonomous agent framework. The human is the principal investigator — holding the question, the judgment, and the veto — while agents hold the instruments, methods, and memory. There is no unattended autonomous loop by default: skills and the Curator escalate _to the user_, and privacy-marked threads (D100) lock model routing to local providers while disabling external-network MCP servers.
- **Sovereign data.** Memory, ledgers, goals, experiment registries, and galleries live in local SQLCipher databases under a single passphrase (`hkask_db_passphrase`) held in your OS keychain; rotating it re-keys every managed database, with rollback on partial failure. Server infrastructure lives under a single rooted data tree (`{kask_data_dir}/`, including local Nostr relay and Blossom archives), and visible content outputs land in `~/Documents/zk-data/`. External services — inference providers (OpenRouter, DeepInfra, RunPod serverless endpoints), web research providers, and Nostr seed relays — are integrations you configure with your own credentials, not a host.
- **Minimal-cost divergence.** Everything Kask lives under [`kask/`](./kask/) (additive — `git merge upstream/main` never touches it). Outside `kask/`, zed-kask minimizes ongoing upstream-merge, maintenance, and cognitive cost rather than raw edit count: every integration seam and every operator-approved elimination of an unused upstream subsystem is documented in [`DIVERGENCE.md`](./DIVERGENCE.md) (D1–D129; 85 active seams plus 11 removal records; 33 retired) and pinned by tests. Clean, low-coupling removals can cost less to carry than unused dependencies or brittle workarounds, while high-churn invasive edits remain discouraged. The current workspace release is **0.42.3**, tracking upstream Zed `7abc5cfe`.

## What you get

### Skills

**68 skills** execute inside the agent panel. A skill is a _process_, not a prompt: its `SKILL.md` body is injected into the conversation via the `skill` tool, and the model — the executor — self-iterates against the convergence criteria the body describes using built-in host instruments:

- `lisp_eval` — a sandboxed Lisp interpreter (no I/O, no network, bounded steps and depth) for deterministic checks and arithmetic.
- `render_template` — renders **254 Jinja2 templates across 63 namespaces** under [`kask/registry/templates/`](./kask/registry/templates/) for structured prompt scaffolding, with `context_path` support for large payloads.
- `onto_anchor` — resolves domain terms (and optional directed relation paths) along the published ontology fallback ladder (W3C RDF Data Cube, OMC, PKO/P-Plan/PROV, SEPIO, GOLEM/CIDOC-CRM, ML-Schema, derived concepts, SUMO, schema.org, Dublin Core/BIBO/CiTO, 5W1H).
- `unfold_plan` and `lean_check` — deterministic DAG fan-out/reconsolidate planning and approval-gated local Lean/Lake proof checking.

Skills are authored in-repo under [`.agents/skills/`](./.agents/skills/) and seeded **once** to the global skills directory (`~/.local/share/zed-kask/skills/`); the disk copy is the runtime source of truth, and edits to non-core skills take effect immediately without recompilation. The **9 core skills** (quality gates, curator methodologies, task coordination) are the exception: re-seeded on every startup, locked against hand-weakening, and unshadowable by a project-local skill of the same name. See [`kask/docs/reference/skills/README.md`](./kask/docs/reference/skills/README.md) for the registry and [`kask/docs/diataxis/`](./kask/docs/diataxis/) for per-crate documentation.

### The Curator

The **Curator** is a native in-process agent — an `Agent::Curator` variant selectable alongside the Zed coding agent in the Agent Panel. It is the system's cybernetic regulator, not an autonomous agent: a background loop (sense → compare → compute → act) monitors regulation health, memory, and experimentation health, coalesces persistent signals, raises algedonic alerts when the system drifts, and escalates _to the user_ via the **Algedonic review** kanban board rather than acting unilaterally. It carries its own sovereign memory store (`agents/curator/curator.db`), federated search over sealed reference corpora, an operator-configured interaction mode (`kask.curator.interaction_mode`), and full coding capabilities plus regulatory context and tools. Its `curator_status` readback distinguishes per-metric sensor coverage — measured, legitimately quiet (`no_data`), and unreadable (`unavailable`) — so a quiet sensor cannot mask a live defect. External and custom agent harnesses were removed under D129, so the Agent Panel's native surface is the Z-K agent and the Curator only.

### Steer panels

Four native GPUI panels extend the steering surface:

- **Kanban panel** (`kanban_panel`) — persistent, auto-refreshing kata-kanban boards with create/edit/spawn/delete actions alongside a Steer conversation.
- **Media panel** (`media_panel`) — Library and Asset workspace viewer over a Steer curator conversation driving `hkask-mcp-media`, with structural extraction of tool-returned `display_hint` assets.
- **Nostr panel** (`nostr_panel`) — read-first event timeline, conversation, and local-relay state viewer over a Steer curator conversation driving the Nostr MCP servers. No key ever reaches the panel or servers; publishing tools (notes, articles, profiles, highlights, Rust-native NIP-34 Git, NIP-100 Kanban, replaceable lists, reactions/replies/reposts, and NIP-57/NIP-61 zaps) request editor-side signing with per-post operator approval (high-impact operations and zaps always require approval and are never bypassed by `kask.nostr.autopublish`).
- **Scenarios panel** (`scenarios_panel`) — center-pane workspace for building, maintaining, and evolving scenario projects backed by `hkask-mcp-scenarios`. Three synchronized views of one project: a WIP-limited **Scenario Kanban** (active work columns vs. clock-driven Live Monitoring / Due / Resolved bands, with linked kata-kanban board drift detection), an **Event-Tree DAG** (probability deltas, plain-language If-Then conditional rules, one-click Commit Update into `scenario_propagate` / `scenario_recompute_posteriors`), and a chronological **Timeline** (Tactical/Strategic/Long-Term lanes, decision-deadline bar, overdue alerts, early-warning signposts, belief-update history). Steer mode advertises the scenarios server's tools; human-gated inline forms cover `scenario_declare`, `scenario_score`, and signpost creation. D115.

Each panel attaches a per-context system-prompt overlay via `hkask_steer`, with advertised tool lists generated mechanically from each server's `TOOL_NAMES` and verified by tests so renames degrade loudly rather than silently. Outside the panels, fenced `media`, `graph`, `kanban`, and `scenarios` blocks also render inline as native widgets in any agent conversation (D18). The View menu also carries an **Extensions** item for the extension surface.

### Media research

The `media` MCP server is the fleet's largest (**81 tools**): research-evidence ingestion, audio/video transcription with word-level timings, the **educt** transcript layer system (corrections, paragraphs, speakers, highlights, realignments, EDL reel rendering, SRT/WebVTT/Web Annotation/OTIO/corpus exports), time-keyed **media layers** (ffmpeg shot detection, bounded vision semantic/object/OCR passes, audio-event passes, deterministic object track stitching, and approved visual redaction renders), gallery annotation and search, opt-in face and voice identification, content-addressed image fetch, and source-linked excerpt/reel cutting. The **Media panel** pairs the Library and Asset workspace viewer with a Steer curator conversation, and media results render **inline in the conversation** via the editor's `media` block renderer.

### MCP servers

**12 built-in MCP servers** (**270 registered tools** fleet-wide, every count and generated `TOOL_NAMES` set pinned by `tool_surface_pin!` and CI-checked) are launched by the in-process governed `McpRuntime` (D3 — single spawn authority) as child processes over stdio and exposed as agent tools through `rmcp`. Each is a thin surface over in-process domain crates — the binary entrypoint is a one-line wrapper around a library `run()`. The fleet:

| Server | Surface | Tools |
| --- | --- | ---: |
| `corpus` | Document conversion, chunking, ontology-anchored tagging/embedding, grounded QA pipeline, style replicas, bundle export | 20 |
| `curator` | Curator memory, federated corpus search, regulation query, algedonic signals, skill-use issue reporting | 18 |
| `experimentation` | Experiment registry: pre-registered predictions, variant lineages, typed inquiry continuation, derived measurement stages, budget-enforced fitness records, held-out final evaluations, selection fossils, and a deterministic review snapshot | 10 |
| `kata-kanban` | Toyota Kata task boards, offline NIP-100 export/import behind a privacy/path leak gate, Improvement/Coaching Kata state, and canonical functional goals | 29 |
| `media` | Research-evidence ingestion, gallery annotation, transcription, educt transcript layers, time-keyed video/audio layers, reels, redactions | 81 |
| `nostr-blossom` | Local Blossom media sidecar (`BUD-01`/`BUD-02`/`BUD-06`/`BUD-11`) storing allowlisted authors' content-addressed blobs | 3 |
| `nostr-client` | Read Nostr across the local relay and seed relays, plus editor-signed publishing (notes, articles, profiles, highlights, NIP-34 Git, NIP-100 Kanban, lists, zaps) and Blossom archive/mirror | 31 |
| `git-nostr` | Managed Rust-native Git-on-Nostr operations: durable lifecycle, idempotent retry, repository/PR/patch workflows, and independent backup/restore | 24 |
| `nostr-relay` | Loopback Nostr relay archiving allowlisted authors' public events over LMDB (pull-only sync, admission log, NIP-34/NIP-100 admitted) | 4 |
| `research` | Web search, extraction, evidence scoring, APA citation, server-ledgered research runs, paper identity resolution | 11 |
| `scenarios` | Event-tree forecasting (Tetlock/Schwartz/Chermack) with prospective declaration, posterior recomputation, equity forecast persistence, EQM rationale scoring, and MCDA weighting | 29 |
| `wallet` | Cashu e-cash (CDK SQLCipher) + Lightning (editor-side NWC) with mandatory native GPUI spend approval, hard editor caps, and append-only audit ledger | 11 |

All eleven servers auto-load by default (`load_default: true`) unless disabled in Settings → AI → MCP Servers (D45); `list_mcp_tools` lets any session inspect hidden registered tools on demand (D44), and external-network servers (including the Nostr trio and `wallet`) are refused on privacy-marked threads by default (D100). See [`kask/docs/reference/mcp-servers/README.md`](./kask/docs/reference/mcp-servers/README.md) for the full registry, architecture, and per-server pins.

### The discovery loop

The platform's question-throughput capability. Research questions live on an **Open Questions** kanban board — you file them, or the machine files them from regulation signals. One invocation of the `eureka-cycle` skill runs one full human-chaired cycle: orient on the question's lineage and curator memory, route it (research-resolvable, experiment-requiring, or forecasting), generate cited candidate hypotheses, and bring you a **funding brief — you fund what runs**; nothing routes to spend unconfirmed. Funded work executes through the delegated lifecycles (`hypothesis-testing` + `experimental-design`, `self-improvement`, research runs) under sealed, pre-registered predictions in the `experimentation` registry, and resolves at the `algedonic-review` gemba walk with a study report whose memory candidates go to your review. Functional goals carry their own native lifecycle (`kanban_goal_create` → `kanban_goal_judge` → human-gated `kanban_goal_close` with fresh blinded assessment, D58), keeping worker claims, machine evidence, and human acceptance separate.



## Installation

Zed-Kask installs into your home directory (`~/.local`) by default — no
administrator access is needed for the install itself, only for the system
packages each route lists in its step 1. Choose one of two routes:

- **Prebuilt binary (recommended).** Download the release archive that CI has
  built and smoke-installed. Nothing is compiled on your machine.
- **Source build.** Compile the pinned release yourself — for example to modify
  the code, or when the prebuilt binary does not match your distribution.

Both routes install the same things: the `zed-kask` editor, all 11
`hkask-mcp-*` MCP server binaries, the application icon and desktop entry, the
pinned Lean/Lake proof-checking toolchain, and (by default) the `zk-ref-open`
reference corpus.

### Prebuilt binary (Linux x86_64)

The current published release is `v0.42.3`. Tagged releases publish a
`zed-kask-<version>-x86_64-unknown-linux-gnu.tar.gz` archive and its `.sha256`
checksum on the [GitHub Releases](https://github.com/mdz-axo/zed-kask/releases)
page. For `v0.42.3`:

#### 1. Install the system prerequisites

Do this **before** the download. The installer downloads the program and
immediately starts it once to confirm it runs, so the shared libraries it
loads must already be present.

On Debian/Ubuntu, this is the package set the release's CI smoke install uses:

```bash
sudo apt-get update
sudo apt-get install curl ca-certificates ffmpeg poppler-utils \
  libasound2-dev libssl-dev libx11-xcb-dev libxkbcommon-x11-dev libzstd-dev
```

The `lib*-dev` packages pull in the runtime libraries Zed-Kask loads at
startup. `ffmpeg`/`ffprobe` and `poppler-utils` (`pdftotext`, `pdftoppm`,
`pdfimages`) provide media and PDF processing; the installer checks for them
and warns if any are missing — the editor still installs, but media and PDF
features will not work until they are present. On other distributions,
install the equivalents; on Arch, the media/PDF tools are:

```bash
sudo pacman -S ffmpeg poppler
```

#### 2. Download and install

The recommended one-liner pins both the bootstrap script and the installed
release to `v0.42.3`:

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.3/script/install.sh | HKASK_VERSION=0.42.3 bash -s -- --binary
```

The installer downloads the release archive, verifies it against the
published SHA-256 checksum (a corruption/tamper check), then installs
`zed-kask` and all 11 `hkask-mcp-*` MCP server binaries to `~/.local/bin`,
along with the application icon/desktop entry and the pinned Lean/Lake
toolchain. NIP-34 Git operations are Rust-native; no Go toolchain or external
Git transport helper is installed.

To inspect the bootstrap before running it:

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.3/script/install.sh -o /tmp/zed-kask-install.sh
less /tmp/zed-kask-install.sh
HKASK_VERSION=0.42.3 bash /tmp/zed-kask-install.sh --binary
```

To verify the release assets manually before installation:

```bash
version=0.42.3
target=x86_64-unknown-linux-gnu
base="https://github.com/mdz-axo/zed-kask/releases/download/v${version}"
curl -fLO "${base}/zed-kask-${version}-${target}.tar.gz"
curl -fLO "${base}/zed-kask-${version}-${target}.tar.gz.sha256"
sha256sum -c "zed-kask-${version}-${target}.tar.gz.sha256"
```

The `zk-ref-open` reference corpus installs by default. To skip it:

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.3/script/install.sh | HKASK_VERSION=0.42.3 bash -s -- --binary --skip-corpora
```

#### 3. Make sure the commands are on your PATH

`~/.local/bin` is the standard per-user directory for programs. The installer
adds it to your shell configuration (or links `zed-kask` into `/usr/local/bin`
when that is writable). Start a new terminal for that to take effect, or
update the current shell:

```bash
export PATH="$HOME/.local/bin:$PATH"
```

#### 4. Verify the install

```bash
zed-kask --help
ls ~/.local/bin/hkask-mcp-*
```

The first command prints the editor's command-line help; the second lists the
installed MCP servers.

If you installed the corpus, verify it and its sealed run identity:

```bash
ls ~/.local/share/zed-kask/agents/curator/zk-ref-open/
jq -r '.run_id' ~/.local/share/zed-kask/agents/curator/zk-ref-open/run-identity.json
```

(`jq` is a small JSON reader — `sudo apt-get install jq` on Debian/Ubuntu.)
For `v0.42.3`, the expected run id is
`80afd001ac95ef1f3bea17cdbdb3828c9824b1db887933e475a49e18ad0a13ed`, matching
`kask/registry/zk-ref-open/bundle.json` shipped with the release.

### Source build (Linux)

The zed-kask installer is `kask/scripts/build/install.sh`; run it from a
checkout. The shorter `script/install.sh` is the bootstrap wrapper used by
the curl one-liners: from a checkout it hands off to the installer, and
over a pipe it clones the pinned tag and then runs the installer. The
installer handles the ordering for you: it clones the pinned tag (or builds
from your local checkout), installs system dependencies via `script/linux`,
installs the Rust toolchain if needed, provisions the pinned Lean/Lake
toolchain via verified Elan (plain `cargo build` remains offline), builds
`zed` and all 11 `hkask-mcp-*` MCP server binaries with `cargo` (using
`[profile.release-mcp]` for the servers), and installs everything to
`~/.local/bin`.

#### 1. Prerequisites

You need `git`, `curl`, and a terminal with `sudo`, `doas`, or root available
for the package installation. For full media and PDF functionality, also
install the media/PDF packages from step 1 of the binary route (`ffmpeg`
and `poppler-utils` on Debian/Ubuntu; `ffmpeg` and `poppler` on Arch):
`script/linux` installs build dependencies, not those runtime tools.
Run the build from a plain terminal, not from inside an upstream Zed
integrated terminal: the installer refuses that environment so the build
cannot link against Zed's own bundled libraries.

#### 2. Build and install

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.3/script/install.sh | bash -s -- --source
```

To build from an existing checkout, run the installer directly:

```bash
bash kask/scripts/build/install.sh --source
# or, for a quicker rebuild when dependencies are already installed:
bash kask/scripts/build/install.sh --source --fast --skip-deps
```

(`bash script/install.sh --source` from a checkout is equivalent: the wrapper
hands off to the same installer.)

`--fast` uses the `release-fast` profile (no LTO, debug symbols kept).
`--skip-deps` skips `script/linux` when you have already installed the
system dependencies yourself — for example after running `./script/linux` in
the checkout — and `--skip-rust` skips the Rust toolchain step. Verify with
the same commands as step 4 of the binary route above.

#### Optional developer tools

`script/linux` installs the build and canonical-gate dependencies, including
the `mold` linker, `ripgrep`, and Node/npm for the pinned `npx` structural
analysis tools. Tools used only by optional workflows stay opt-in:

- `script/setup-miri` installs the nightly Miri component for undefined-behavior
  checks of `unsafe` code. It is not part of the default install.
- `script/setup-sccache` installs the shared build cache used by the installer
  and `script/clippy` when present.
- `cargo-nextest`, `cargo-machete`, `cargo-kani`, `cargo-mutants`, `cargo-deny`,
  and `buf` are used by their respective test, lint, proof, mutation, and
  protocol workflows; install them separately when running those workflows.

### Installer options (both routes)

Environment variables the installer honors:

| Variable | Default | Purpose |
| --- | --- | --- |
| `HKASK_VERSION` | `0.42.3` (the bootstrap wrapper) | Pin a release tag (e.g. `0.42.3`) |
| `HKASK_BINARY_MODE` | `false` | `true` for `--binary`, `false` for `--source` |
| `HKASK_RELEASE_URL_BASE` | the `v<version>` GitHub release | Override the release archive directory |
| `HKASK_CORPUS_URL_BASE` | GitHub releases; each corpus reads its manifest's `release_tag` (`corpus-<id>-<run_id>`; legacy manifests use the frozen rolling `corpus-<id>`) | Override the corpus bundle download base |
| `HKASK_BUILD_TYPE` | `release` | Source mode: `release` or `release-fast` |
| `HKASK_STRIP_FAST` | `false` | `--fast` only: strip the installed `--fast` binaries (`.dwo` sidecars keep the symbols) |
| `HKASK_SOURCE_DIR` | unset | Use an existing checkout instead of cloning |
| `HKASK_REPO_URL` | `https://github.com/mdz-axo/zed-kask.git` | Override the clone URL |
| `HKASK_ALLOW_FALLBACK` | `false` | Set to `true` to fall back to `main` if the tag is missing |
| `INSTALL_DIR` | `$HOME/.local` | Install prefix; binaries land in `$INSTALL_DIR/bin` |
| `HKASK_SYSTEM_INSTALL` | `false` | Set to `true` to symlink into `/usr/local/bin` |
| `HKASK_REMOVE_CONFIG` | `false` | Set to `true` to remove config and data on uninstall |

Flags: `--binary` (download the published release), `--source` (build from
source, the default), `--install` (default), `--uninstall`, `--build-only`,
`--fast` (release-fast profile — parity flags, no LTO, debug symbols kept),
`--system` (system-wide symlink), `--skip-deps` (skip `script/linux`),
`--skip-rust`, `--skip-checks`, `--skip-corpora` (skip reference corpus
bundles), `--install-dir DIR`, `--help`.

### Updating

To update a binary install to `0.42.3`, rerun the pinned binary installer:

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.3/script/install.sh | HKASK_VERSION=0.42.3 bash -s -- --binary
```

To update from a local checkout, rebuild from source with
`bash script/install.sh --source`. There is no in-app updater.

## License

Zed-Kask inherits Zed's licensing: GPL-3.0-or-later primarily, with Apache-2.0 components where marked. License information for third-party dependencies must be correctly provided for CI to pass; see [`script/licenses/zed-licenses.toml`](./script/licenses/zed-licenses.toml) and the [`cargo-about`](https://github.com/EmbarkStudios/cargo-about) configuration for details.