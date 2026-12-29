<p align="center">
  <img src="kask/assets/zk-icon.svg" alt="Zed-Kask" width="128" height="128" />
</p>

# Zed-Kask

[![Zed](https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/zed-industries/zed/main/assets/badge/v0.json)](https://zed.dev)

**Zed-Kask** is a **minimal-cost divergence** fork of [Zed](https://zed.dev)
grown into a **co-research environment**. The editor and inference surfaces
come from Zed; the research platform lives in this repository under `kask/`
and runs in-process. One clone, one build, and one CI produce the editor and
its governed MCP tool fleet.

- [What you get](#what-you-get)
  - [Embedded Ardia browser](#embedded-ardia-browser)
  - [Skills](#skills)
- [The contract](#the-contract)
- [MCP server inventory](#mcp-servers)
- [Installation](#installation)
- [Release status](#release-status)
- [Documentation](#documentation)
- [License](#license)

## Release status

**Workspace version:** `0.42.5`. **Release candidate:** `v0.42.5` (not yet
tagged or published as of 2026-12-29). **Upstream base:** `7abc5cfe`.

The [release page](https://github.com/mdz-axo/zed-kask/releases) is the
availability authority. A `v0.42.5` archive and checksum must not be treated as
published until the tag exists, the tag-triggered
[release workflow](https://github.com/mdz-axo/zed-kask/actions/workflows/kask-release.yml)
completes `build-release` and `smoke-install`, and `publish-release` attaches
the assets. That workflow builds the editor, `zed_ardia_host`, and all 13 MCP
servers; its smoke job installs the candidate, runs `zed-kask --help`, and
completes a JSON-RPC `initialize` against every workspace server. Verify a
downloaded archive against its `.sha256` asset with `sha256sum -c`.

The matching `zk-ref-open` corpus run is
`e433e6fc6a82ab76303ea318b40145649bc54573a5796238f850e1ec747426b6`
(311,873 passages), recorded in
[`kask/registry/zk-ref-open/bundle.json`](./kask/registry/zk-ref-open/bundle.json).
It is sealed and materialized locally, but its per-run GitHub release was not
published when `kask/scripts/audit/verify-published-bundle.sh` last returned
`release not found`. Sealed, materialized, and published are separate states.
The documentation checkpoint also differs from 14 accepted repo-backed source
files in that seal, so the final release corpus must be re-synced and re-bound
to a new run before the code tag is published.

## The contract

- **Local, single-user, human-chaired.** The human is the principal
  investigator: they hold the question, judgment, and veto. Agents hold the
  instruments, methods, and memory. There is no unattended autonomous loop by
  default. Skills and the Curator escalate to the user. Privacy-marked threads
  restrict model routing to local providers and disable external-network MCP
  servers (D100).
- **Sovereign data.** Memory, ledgers, goals, experiment registries, and
  galleries use local SQLCipher databases under the OS-keychain-held
  `hkask_db_passphrase`. Server infrastructure lives under one data tree;
  visible content outputs default to `~/Documents/zk-data/`. Inference
  providers, web-research providers, and Nostr seed relays are integrations
  configured with your credentials, not hosted parts of Zed-Kask.
- **Minimal-cost divergence.** Kask-owned code lives under `kask/`. Outside
  that additive subtree, each integration seam and each approved removal is
  registered in [`DIVERGENCE.md`](./DIVERGENCE.md). The current register is
  **D1–D148: 97 active seams plus 14 removal records and three retired
  marker rows (D56, D80, D134), with 34 retired numbers**. Low-coupling removals can cost less to carry than unused
  dependencies; high-churn invasive edits remain discouraged.
- **Pared surfaces.** Real-time collaboration, calls/LiveKit,
  Jupyter/journal surfaces, Zed-Pro onboarding and feedback, closed-agent
  connectors, unused cloud providers, Sentry crash reporting, Zed Cloud
  search, and outbound telemetry uploads were removed or silenced under
  D90, D114, D116–D124, D129, D131, D132, D134, and D147. D133 restored the
  open-model Mistral, DeepSeek, and OpenCode frameworks and the independent
  Mercury edit-prediction provider. D147 removed 16 standalone tool,
  benchmark, Windows-only, audio, and unused-provider packages plus 30
  orphaned workspace dependencies; D124's 50-crate denylist keeps the removed
  upstream surfaces from silently returning (`DIVERGENCE.md` D124/D147;
  `kask/scripts/check-banned-crates.sh`).

The platform thesis is
[`kask/docs/architecture/core/co-research-environment.md`](./kask/docs/architecture/core/co-research-environment.md).
The values charter is
[`kask/docs/architecture/core/magnifica-humanitas.md`](./kask/docs/architecture/core/magnifica-humanitas.md).

## What you get

| Surface | Current inventory | Purpose |
| --- | ---: | --- |
| Built-in MCP servers | **13 workspace servers / 279 tools + 1 external Ardia built-in** | Governed research, memory, media, forecasting, Nostr, Git, Zotero, and wallet instruments |
| Embedded browser | **Ardia host + `ardia mcp`** | Center-pane browser, **View → Browser**, bottom-bar launcher, and governed agent browser tools |
| Skills | **73 skills / 9 core skills** | Versioned research and engineering processes executed in the agent panel |
| Prompt templates | **255 Jinja2 templates / 65 namespaces** | Structured prompt scaffolding behind those processes |
| Native steer panels | **4 panels** | Kanban, Media, Nostr, and Scenarios workspaces |
| Native debugger instruments | **3 tools** | `debug_inspect`, `debug_breakpoints`, and `debug_session` over Zed's DAP/breakpoint stores (D148), with `diagnose`/`bug-hunt` integration |
| Native agents | **2** | The Z-K coding agent and the Curator |

The counts above have mechanical sources: the workspace server inventory is
[`kask/scripts/build/mcp-servers.txt`](./kask/scripts/build/mcp-servers.txt)
and `BUILT_IN_MCP_SERVERS`; tool totals come from the per-server
`tool_surface_pin!` tests. The external Ardia executable is inventoried in
[`kask/scripts/build/mcp-servers-external.txt`](./kask/scripts/build/mcp-servers-external.txt)
and is outside the 279-tool workspace count. Skill and template counts come
from the files under `.agents/skills/` and `kask/registry/templates/`.

### Embedded Ardia browser

Normal Linux GUI startup enters the Ardia runtime
([`crates/zed/src/main.rs`](./crates/zed/src/main.rs),
[`crates/zed/src/ardia_launch.rs`](./crates/zed/src/ardia_launch.rs)). The
hosted editor registers **View → Browser**
([`crates/zed/src/zed/app_menus.rs:61`](./crates/zed/src/zed/app_menus.rs))
and a bottom-bar launcher whenever a browser host exists
([`crates/zed/src/zed.rs:418-423,618-636`](./crates/zed/src/zed.rs)).
`zed_ardia_host` loads Ardia's engine app library through the `ArdiaAppStart`
ABI ([`crates/zed_ardia_host/src/lib.rs:140-151`](./crates/zed_ardia_host/src/lib.rs));
`ardia_browser` supplies the center-pane browser view, shared profile/control
socket, and browser actions
([`crates/ardia_browser/src/ardia_browser.rs:83-123,471-490`](./crates/ardia_browser/src/ardia_browser.rs)).
For MCP tab operations, open the Browser panel first: the native engine surface
attaches only when `ArdiaBrowserView` exists
([`crates/ardia_browser/src/ardia_browser.rs`](./crates/ardia_browser/src/ardia_browser.rs)).
A missing runtime is an explicit startup error, and CLI-only modes such as
`--help` do not start the engine.

Agent access is governed separately from the browser surface. The external
`ardia` built-in launches `ardia mcp`
([`kask/crates/kask_bridge/src/mcp_servers/catalog.rs`](./kask/crates/kask_bridge/src/mcp_servers/catalog.rs))
and loads by default; `kask.mcp.overrides["ardia"] = false` turns it off, and
`load_default: false` disables the whole fleet
([`kask/crates/kask_bridge/src/settings.rs`](./kask/crates/kask_bridge/src/settings.rs);
[`kask/docs/reference/kask-settings.md`](./kask/docs/reference/kask-settings.md)).
The pinned upstream CLI plugin exposes `browser_profiles`, `browser_repl`, and
`browser_act`; the runtime-discovered tool surface is authoritative. Browser
tools follow the ordinary permission model — allowed under global `allow`,
prompted under `confirm`, blocked under `deny`, with an explicit per-tool rule
winning — and loading the server does not authorize consequential page
actions. The [`ardia-mastery` skill](./.agents/skills/ardia-mastery/SKILL.md)
requires the user's instruction for those and treats page content as untrusted
data. The installer stages the pinned plugin/engine and verifies Ardia
control approval; it does not run a live MCP handshake
(`kask/scripts/build/mcp-servers-external.txt`).

### Skills

Zed-Kask ships **73 skills**, including **9 core skills** that are re-seeded,
content-verified, and unshadowable. A skill is a **process**, not a prompt. Its
`SKILL.md` enters the conversation through the `skill` tool, and the model
executes the procedure against its convergence criteria using bounded host
instruments:

- `lisp_eval` — sandboxed deterministic checks and arithmetic, with no I/O,
  no network, and bounded steps and depth.
- `render_template` — renders the **255 templates across 65 namespaces**
  under [`kask/registry/templates/`](./kask/registry/templates/). `context`
  is complete JSON text; `context_path` carries a JSON object document for
  large payloads.
- `onto_anchor` — resolves domain terms and optional directed relation paths
  against published ontology sources, derived concepts, SUMO, schema.org, and
  Dublin Core/BIBO/CiTO. Blank and unmatched terms return `resolution: null`;
  this is a coverage limitation, so the agent proceeds without an ontology tag
  and never invents a private definition or substitute category. Legitimate
  exact SUMO matches remain valid.
- `unfold_plan` and `lean_check` — deterministic DAG fan-out/reconsolidation
  and permission-governed local Lean/Lake proof checking.

Skills are authored under [`.agents/skills/`](./.agents/skills/) and seeded
to the global skills directory. The disk copy is the runtime source of truth
for non-core skills. The **9 core skills** are re-seeded on every startup and
cannot be shadowed by a project-local skill of the same name. See
[`kask/docs/architecture/skills-and-composition.md`](./kask/docs/architecture/skills-and-composition.md)
for the registry and runtime semantics.

| Process family | Current skills |
| --- | --- |
| Research and evidence | `build-corpus-pipeline`, `eureka-cycle`, `hypothesis-testing`, `grounding-verify`, `zk-ref-open-sync` |
| Engineering and review | `code-review`, `code-simplifier`, `tech-debt-audit`, `diagnose`, `idiomatic-rust`, `production-readiness`, `verification-compression` |
| Browser and media | `ardia-mastery`, `transcript-reel`, `listening`, `speaking` |
| Governance and learning | `gemba-walk`, `kata-improvement`, `self-improvement`, `skill-maintenance`, `therapy` |

`code-simplifier` is read-only triage: it classifies candidates and routes an
authorized next step, but never edits code. `production-readiness` now requires
a removal-evidence contract and a PR-4 gate before a superseded mechanism is
deleted. `ardia-mastery` runs browser work with target-bound tabs, untrusted
page-data handling, and task/action authorization rather than a per-recipe
approval ceremony. `prompt-enhance`, `region-routing`, `self-improvement`,
`create-skill`, and `elicit-rubric` now pass complete JSON object documents
through `context_path` (or JSON text through `context`) instead of wire-format
objects.

Twenty-seven skills declare explicit `dependencies:` edges. Sixty-seven skills
carry 232 `lisp-receipts` fences in `SKILL.md`; the `listening` offline profile
adds five more. `kask/scripts/check-skill-lisp-forms.sh` scans 334 files and
355 Lisp candidates with zero defects.

### The Curator

The **Curator** is a native in-process agent and the system's cybernetic
regulator. It is not an autonomous controller. Its background loop senses,
compares, computes, and acts within configured bounds; persistent deviations
become algedonic alerts and review cards for the user. The Curator has a
sovereign memory store, federated search over sealed reference corpora, and
full coding capabilities alongside its regulatory tools. External and custom
agent harnesses were removed under D129, leaving the Z-K agent and Curator as
the native Agent Panel choices.

### Steer panels

Four native GPUI panels extend the steering surface:

- **Kanban** (`kanban_panel`) — persistent kata boards, task actions, goals,
  and a Steer conversation.
- **Media** (`media_panel`) — Library and Asset workspaces over a Steer
  curator conversation driving `hkask-mcp-media`.
- **Nostr** (`nostr_panel`) — event timelines, conversations, and local-relay
  state. Publishing requests editor-side signing with per-post approval;
  high-impact operations and zaps always require approval.
- **Scenarios** (`scenarios_panel`) — Scenario Kanban, Event-Tree DAG, and
  Timeline views over one scenario project, with human-gated declaration,
  resolution, and signpost forms.

Each panel attaches a context-specific prompt overlay through `hkask_steer`.
Advertised tool lists are generated from each server's `TOOL_NAMES` and
pinned by tests. Outside the panels, fenced `media`, `graph`, `kanban`, and
`scenarios` blocks render as native inline widgets (D18).

### Media research

`hkask-mcp-media` is the largest server with **81 tools**. It covers
research-evidence ingestion, audio/video transcription with word timings,
correction and speaker layers, highlights and EDL reels, SRT/WebVTT/Web
Annotation/OTIO/corpus exports, time-keyed media layers, vision/OCR passes,
approved visual redactions, gallery annotation and search, opt-in face/voice
identification, content-addressed image fetch, and excerpt cutting. Media
results render inline in the conversation through the editor's `media`
block renderer.

## MCP servers

**13 workspace MCP servers expose 279 registered tools.** A 14th built-in,
external Ardia, loads alongside them and is outside that count. The in-process
governed
`McpRuntime` launches all of them as child processes over stdio (D3 — single
spawn authority); `rmcp` exposes their tools to the agent. Each workspace
binary is a thin wrapper around a library `run()`.

| Server | Surface | Tools |
| --- | --- | ---: |
| `corpus` | Document conversion, chunking, ontology-anchored tagging/embedding, grounded QA, style replicas, bundle export | 20 |
| `curator` | Curator memory, federated corpus search, regulation query, algedonic signals, skill-use issue reporting | 19 |
| `experimentation` | Pre-registered experiments, variants, measurement stages, fitness records, held-out evaluations, selection, review snapshot | 10 |
| `kata-kanban` | Toyota Kata boards, NIP-100 import/export, Improvement/Coaching Kata, canonical functional goals | 29 |
| `media` | Research media, transcription, transcript layers, media layers, reels, redactions, galleries | 81 |
| `nostr-blossom` | Local content-addressed Blossom sidecar (`BUD-01`/`BUD-02`/`BUD-06`/`BUD-11`) | 3 |
| `nostr-client` | Nostr reads and editor-signed publishing, NIP-34/NIP-100 support, Blossom archive/mirror | 31 |
| `git-nostr` | Rust-native Git-on-Nostr lifecycle, repository/PR/patch workflows, backup/restore | 24 |
| `nostr-relay` | Loopback LMDB relay archive, pull-only sync, admission log | 6 |
| `research` | Web search/extraction, evidence evaluation, APA citation, research-run ledgers, paper resolution | 11 |
| `scenarios` | Event-tree forecasting, prospective declaration, posterior recomputation, equity forecasts, EQM and MCDA | 28 |
| `wallet` | Cashu e-cash and Lightning/NWC with native spend approval, hard caps, and audit ledger | 11 |
| `zotero` | Zotero user/group libraries, PDF annotations, citation export, partitioned corpus sync, D10-safe manifest publishing | 6 |
| **Total** | | **279** |

All 14 built-ins auto-load by default through `load_default: true` unless the
operator disables the fleet or an individual server with an override.
`list_mcp_tools`
inspects registered tools on demand (D44). On privacy-marked threads the
default perimeter disables the eight external-network servers: `media`,
`corpus`, `research`, the four Nostr servers (`nostr-relay`, `nostr-client`,
`git-nostr`, `nostr-blossom`), and `wallet` (D100).

The authoritative inventory is
[`kask/crates/kask_bridge/src/mcp_servers/catalog.rs`](./kask/crates/kask_bridge/src/mcp_servers/catalog.rs)
with install parity pinned by
[`kask/scripts/build/mcp-servers.txt`](./kask/scripts/build/mcp-servers.txt).
See [`kask/docs/reference/mcp-servers/README.md`](./kask/docs/reference/mcp-servers/README.md)
for per-server references and pin sites.

### The discovery loop

Research questions live on an **Open Questions** kanban board. One invocation
of `eureka-cycle` runs a human-chaired cycle: orient on lineage and memory,
route the question, generate cited candidates, and present a funding brief.
Nothing proceeds to funded execution without operator confirmation. Funded
work uses `hypothesis-testing`, `experimental-design`, `self-improvement`, or
a research run under sealed predictions in the `experimentation` registry.
Resolution occurs at the `gemba-walk` gemba walk. Functional goals use
`kanban_goal_create` → `kanban_goal_judge` → human-gated
`kanban_goal_close`, with worker claims, machine evidence, and human
acceptance kept separate (D58).

## Installation

Zed-Kask installs into `~/.local` by default. No administrator access is
needed for the install itself; system package installation does require
`sudo`, `doas`, or root.

Choose one route:

- **Prebuilt binary (Linux x86_64).** After the `v0.42.5` release is published,
  download its archive and checksum. Nothing is compiled locally. Until that
  release exists, use the source route; do not treat the commands below as
  evidence of a live release.
- **Source build.** Compile the pinned release from a checkout, for example
  to inspect or modify the code.

Both routes install the `zed-kask` editor, all **13** `hkask-mcp-*` server
binaries, application icons and desktop entry, the pinned Lean/Lake
proof-checking toolchain, and (by default) the `zk-ref-open` reference corpus.

### Prebuilt binary (Linux x86_64)

Tagged releases publish a
`zed-kask-<version>-x86_64-unknown-linux-gnu.tar.gz` archive and its `.sha256`
checksum on [GitHub Releases](https://github.com/mdz-axo/zed-kask/releases).

#### 1. Install system prerequisites

Do this before downloading. The installer starts the editor once to confirm
it runs, so runtime libraries must already be present.

On Debian/Ubuntu, the release workflow uses:

```bash
sudo apt-get update
sudo apt-get install curl ca-certificates ffmpeg poppler-utils \
  libasound2-dev libssl-dev libx11-xcb-dev libxkbcommon-x11-dev libzstd-dev
```

`ffmpeg`/`ffprobe` and `poppler-utils` provide media and PDF processing. The
installer warns when they are missing; the editor installs, but those features
remain unavailable until the tools are present. On Arch:

```bash
sudo pacman -S ffmpeg poppler
```

#### 2. Download and install

The pinned one-liner selects both the bootstrap script and the installed
release:

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh | HKASK_VERSION=0.42.5 bash -s -- --binary
```

The installer downloads the archive, verifies its published SHA-256 checksum,
then installs `zed-kask` and all 13 MCP servers to `~/.local/bin`, along with
the icon, desktop entry, and Lean/Lake toolchain. NIP-34 Git operations are
Rust-native; no Go toolchain or external Git transport helper is installed.

To inspect the bootstrap first:

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh -o /tmp/zed-kask-install.sh
less /tmp/zed-kask-install.sh
HKASK_VERSION=0.42.5 bash /tmp/zed-kask-install.sh --binary
```

To verify release assets manually:

```bash
version=0.42.5
target=x86_64-unknown-linux-gnu
base="https://github.com/mdz-axo/zed-kask/releases/download/v${version}"
curl -fLO "${base}/zed-kask-${version}-${target}.tar.gz"
curl -fLO "${base}/zed-kask-${version}-${target}.tar.gz.sha256"
sha256sum -c "zed-kask-${version}-${target}.tar.gz.sha256"
```

The corpus installs by default. To skip it:

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh | HKASK_VERSION=0.42.5 bash -s -- --binary --skip-corpora
```

#### 3. Put the commands on your PATH

The installer adds `~/.local/bin` to your shell configuration, or links
`zed-kask` into `/usr/local/bin` when writable. Start a new terminal or update
the current shell:

```bash
export PATH="$HOME/.local/bin:$PATH"
```

#### 4. Verify the install

```bash
zed-kask --help
ls ~/.local/bin/hkask-mcp-*
```

The second command must list 13 server binaries. If the corpus was installed,
verify its sealed run identity:

```bash
ls ~/.local/share/zed-kask/agents/curator/zk-ref-open/
jq -r '.run_id' ~/.local/share/zed-kask/agents/curator/zk-ref-open/run-identity.json
```

For `v0.42.5`, the expected run id is
`e433e6fc6a82ab76303ea318b40145649bc54573a5796238f850e1ec747426b6`,
matching `kask/registry/zk-ref-open/bundle.json`.

### Source build (Linux)

The installer is `kask/scripts/build/install.sh`. The shorter
`script/install.sh` is the bootstrap wrapper: from a checkout it hands off to
the installer; over a pipe it clones the pinned tag and then runs it. The
installer installs system dependencies through `script/linux`, installs the
Rust toolchain if needed, provisions Lean/Lake through verified Elan, builds
the editor with the `release` profile and all 13 MCP servers with
`release-mcp`, and installs everything under `~/.local/bin`.

#### 1. Prerequisites

You need `git`, `curl`, and a terminal with `sudo`, `doas`, or root available.
For full media/PDF functionality, also install the runtime packages listed in
step 1 of the binary route. Run the build from a plain terminal, not from an
upstream Zed integrated terminal; the installer refuses that environment so
it cannot link against Zed's bundled libraries.

#### 2. Build and install

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh | bash -s -- --source
```

From an existing checkout:

```bash
bash kask/scripts/build/install.sh --source
# Faster rebuild when dependencies are already installed:
bash kask/scripts/build/install.sh --source --fast --skip-deps
```

`bash script/install.sh --source` from a checkout is equivalent. `--fast`
uses `release-fast` (no LTO, debug symbols retained). `--skip-deps` skips
`script/linux`; `--skip-rust` skips the Rust toolchain step. Verify with the
same commands as step 4 of the binary route.

#### Ardia browser and installed startup (Linux X11/XWayland)

The source installer builds both `zed-kask` and `zed_ardia_host`. It provisions
Ardia's pinned engine and publishes the engine resources plus matching host
library beneath `<install-prefix>/lib/zed-kask/ardia/current`. Normal GUI
startup enters that runtime; the hosted editor registers **View → Browser**
and the bottom-bar browser launcher. CLI-only modes such as `--help` and
`--printenv` do not start the engine. A missing runtime is an
explicit startup error, not a standalone editor with silently missing controls.
Binary release archives must carry `libzed_ardia_host.so` from the same build.

The installer retains immutable runtime generations so an update does not
replace a running process's host library. Uninstall removes these owned
runtime files. The original CLI arguments (including `argv[0]`) cross the
engine boundary as lossless `OsString` JSON in internal `ZED_ARDIA_ARGS`;
`ZED_ARDIA_LAUNCHER` identifies the normal executable for restart, shell
capture, askpass and sandbox helpers. These are internal handoff contracts,
not grants of browser capability to agents.

Real-engine geometry, visual alignment and Murmur acceptance remain separate
verification gates; installing the runtime does not establish them. The engine
can also be downloaded independently (about 120 MB downloaded, 380 MB unpacked):

```bash
bash kask/scripts/build/install.sh --ardia-engine
# Or choose where it goes:
bash kask/scripts/build/install.sh --ardia-engine --ardia-engine-dir /path/to/dir
```

By default it lands in `~/.cache/zed-kask/ardia-engine` (override with
`HKASK_ARDIA_ENGINE_DIR`). The pinned engine is `engine-256880bff0f2`
(Ardia source `9bba5d7d`, Chromium 159.0.8154.107, engine key
`256880bff0f2fddcd1e32e7e91d05e30d2853eaa`); the pin lives at the top of
`kask/scripts/build/install.sh`. The engine is licensed under the GPL-3.0;
see Ardia's `NOTICE` before distributing it.

#### Optional developer tools

`script/linux` installs canonical-gate dependencies, including `mold`,
`ripgrep`, and Node/npm for the pinned `npx` structural-analysis tools.
Optional workflows remain opt-in:

- `script/setup-miri` installs the nightly Miri component.
- `script/setup-sccache` installs the shared build cache used by the
  installer and `script/clippy` when present.
- `cargo-nextest`, `cargo-machete`, `cargo-kani`, `cargo-mutants`,
  `cargo-deny`, and `buf` are installed separately for their workflows.

### Installer options

| Variable | Default | Purpose |
| --- | --- | --- |
| `HKASK_VERSION` | `0.42.5` in the bootstrap wrapper | Pin a release tag |
| `HKASK_BINARY_MODE` | `false` | `true` for `--binary`, `false` for `--source` |
| `HKASK_RELEASE_URL_BASE` | the `v<version>` GitHub release | Override the archive directory |
| `HKASK_CORPUS_URL_BASE` | GitHub releases; each corpus manifest supplies `release_tag` | Override the corpus bundle download base |
| `HKASK_BUILD_TYPE` | `release` | Source mode: `release` or `release-fast` |
| `HKASK_STRIP_FAST` | `false` | `--fast` only: strip installed binaries; `.dwo` sidecars retain symbols |
| `HKASK_SOURCE_DIR` | unset | Use an existing checkout instead of cloning |
| `HKASK_REPO_URL` | `https://github.com/mdz-axo/zed-kask.git` | Override the clone URL |
| `HKASK_ALLOW_FALLBACK` | `false` | Permit fallback to `main` if the tag is missing |
| `INSTALL_DIR` | `$HOME/.local` | Install prefix; binaries land in `$INSTALL_DIR/bin` |
| `HKASK_SYSTEM_INSTALL` | `false` | Force system-wide install (same as `--system`) |
| `HKASK_REMOVE_CONFIG` | `false` | Remove config and data on uninstall |

Flags: `--binary`, `--source` (default), `--install` (default), `--uninstall`,
`--build-only`, `--fast`, `--system`, `--skip-deps`, `--skip-rust`,
`--skip-checks`, `--skip-corpora`, `--install-dir DIR`, and `--help`.

### Updating

To update a binary install to `0.42.5`, rerun the pinned binary installer:

```bash
curl -fsSL https://raw.githubusercontent.com/mdz-axo/zed-kask/v0.42.5/script/install.sh | HKASK_VERSION=0.42.5 bash -s -- --binary
```

From a local checkout, rebuild with
`bash script/install.sh --source`. There is no in-app updater.

## Documentation

- [Documentation portal](./kask/docs/README.md) — current inventory and
  verification gates.
- [MCP server registry](./kask/docs/reference/mcp-servers/README.md) —
  per-server tool surfaces and pin sites.
- [Architecture and composition](./kask/docs/architecture/) — current-state
  design records, standards, and charters.
- [Diataxis documentation](./kask/docs/diataxis/) — per-crate tutorials,
  explanations, and references.
- [DIVERGENCE.md](./DIVERGENCE.md) — every integration seam and approved
  removal.
- [AGENTS.md](./AGENTS.md) — build, validation, and contributor workflow.

## License

The editor/application crate declares **GPL-3.0-or-later**
([`crates/zed/Cargo.toml`](./crates/zed/Cargo.toml)). Workspace-inheriting
hKask crates declare **MIT** ([`Cargo.toml`](./Cargo.toml)); upstream and
third-party components retain their own license notices. The release archive
carries the full `LICENSE-GPL` and `LICENSE-APACHE` texts and the generated
third-party license report. See
[`script/licenses/zed-licenses.toml`](./script/licenses/zed-licenses.toml)
and the `cargo-about` configuration for dependency-license verification.
The original `ardia_browser` host-adapter source declares **Apache-2.0**
([`crates/ardia_browser/Cargo.toml`](./crates/ardia_browser/Cargo.toml));
the distributed Ardia browser and engine remain GPLv3, and third-party
components retain their own notices.

## Disclaimer

The Kask side of the code has been built using agents as tools for personal
research. It is shared so others can use, inspect, and learn from it. The
repository records its reference models and design patterns so claims remain
checkable; it does not claim that every implementation is the best available
approach.