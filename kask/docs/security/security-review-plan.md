# Security Review & Improvement Plan — zed-kask

**Status:** Review executed — passes 1–5 complete in bounded form; P2.1–P2.9 fixes implemented and verified; P2.10 remains gated
**Date:** 2026-12-10
**Author:** Curator, for the operator (principal investigator)
**Review snapshot:** `8369fe54065bd992f375134fa621391327a8f0a1`; working tree inspected separately (§6.5)
**Deliverable type:** Design document. No source file is created or modified by this task.
**Ownership:** On 2026-12-10 the operator authorized the Curator to take ownership of the concurrently authored draft at this path, correct it, combine it with independently gathered evidence, and lead the process. This document is that consolidation.

---

## 0. How to read this document

- **Executed now (passes 1–5):** orientation and inventory (§2.1), threat model (§1), reference grounding (§2.3), a bounded multi-perspective review (§2.4), and synthesis (§2.5). The operator authorized execution and later fixes on 2026-12-10; fixes remain behind the finding-level approval gate in §4.3.
- **Findings are now present.** The register contains 17 source-verified or source-inferred findings (§3.5). One was rated High/blocker, nine Medium/should-fix, six Low/nit, and one Note/FYI using the OWASP matrix. No exploit was executed; dynamic exploitability is not established. The earlier candidate observations remain as provenance and are dispositioned in §3.6. **P2.1–P2.9 are now implemented:** SR-2026-001 through SR-2026-017 have code fixes and passing regression tests (§3.8); the CI ratchet is wired and its selftests pass, while P2.10 residual decisions remain gated.
- **“Verified” in the register** means the cited mechanism was re-read in source and, where stated, an existing test or deterministic gate was run. It does not mean a runtime exploit, fuzz run, or production behavior was observed. `inferred` means the source evidence supports the claim but a parser/browser/OS/dependency precondition was not exercised.

---

## 1. Scope & threat model

### 1.1 Scope

**In scope** — enumerated from root `Cargo.toml` `members` (`Cargo.toml:259-322`), not guessed:

- **Core kask crates:** 31 under `kask/crates/`, comprising 28 top-level crates plus the three `hkask-won/interop/*` harness crates (`Cargo.toml:259-290`).
- **Kask GPUI widgets and panels:** 16 kask-related crates under root `crates/`: `hkask-panel-ui`, `kanban_panel`, `hkask-tool-invoker`, `hkask-viz-core`, `hkask-graph-widget`, `hkask-composition-graph-widget`, `hkask-kanban-widget`, `hkask-steer`, `composition_panel`, `media_panel`, `nostr_panel`, `scenarios_panel`, `hkask-scenarios-widget`, `hkask-media-widget`, `hkask-media-benchmarks`, `hkask-scenarios-benchmarks` (`Cargo.toml:42-43,292-306`).
- **Built-in MCP server crates:** 11 under `kask/mcp-servers/` (`Cargo.toml:308-322`).

Total inventoried crates: **58**. The two benchmark crates have no production surface; they are explicitly marked benchmark-only in §2.1.3 rather than silently counted as reviewed.

**Out of scope** (unless the operator expands it at the human gate):

- Upstream Zed code outside the kask seam. `DIVERGENCE.md` D1–D129 is context and an orientation aid, not a review target.
- Third-party dependencies beyond a name/version inventory. `Cargo.lock` is the name/version inventory of record; its advisory status is `not_checked`. There is no `cargo-audit`/`cargo-deny` phase (open question 3 default).
- Runtime penetration testing against live services, fuzzing, and fault injection. This is a design and code review.
- Fixing findings, changing CI, or filing issues. Those are later, separately gated work.
- Dependency-mediated attack paths surfaced during threat modeling: record them as inventory notes routed to the operator (§2.1.4), not as findings.

### 1.2 Assets

| ID | Asset | Where it lives | Why it matters |
|----|-------|----------------|----------------|
| A1 | Provider/API credentials (OpenRouter, DeepInfra, Exa, Tavily, and others) | OS keychain, resolved by the editor and injected as env vars into MCP children (`kask/crates/kask_bridge/src/mcp_servers/env.rs:101-176`) | Direct spend and data access |
| A2 | `HKASK_DB_PASSPHRASE` (SQLCipher) | Keychain/env; `kask/crates/hkask-keystore/src/keychain.rs:844-909` | Decrypts local memory, corpus, kanban, experimentation, and wallet DBs |
| A3 | Nostr secret keys (NIP-49/nsec) | Editor process only: `kask/crates/hkask-nostr-signer/src/secret.rs:12`; MCP servers hold no signing key | Identity and signing authority |
| A4 | Wallet funds: Cashu proofs and Lightning | `kask/crates/hkask-wallet-core/src/policy.rs:25`; `kask/mcp-servers/hkask-mcp-wallet/` | Direct financial loss |
| A5 | User data: memory store, transcripts, media library, WhatsApp IndexedDB | SQLCipher DBs and filesystem; `kask/crates/wa-read/src/storage.rs:345` | Privacy |
| A6 | Integrity of agent actions: tool calls, file writes, spends, publishes | MCP dispatch, editor permission/approval surfaces | The agent acts with the operator's authority |
| A7 | Availability of the editor and MCP servers | Process model and loopback sidecars; `kask/crates/hkask-mcp/src/runtime.rs:743`; `kask/crates/hkask-mcp-server/src/loopback.rs:18-22` | Denial of service through resource exhaustion or wedged children |
| A8 | Provenance/audit trail: regulation archive, wallet audit ledger, experiment registry | SQLCipher DBs; `kask/crates/hkask-regulation/src/runtime.rs:618`; `kask/crates/hkask-experimentation/src/store.rs:381` | Forensics, accountability, and calibration |

### 1.3 Attacker profiles

| ID | Profile | Capability | Primary targets |
|----|---------|------------|-----------------|
| AT-1 | Prompt injection through tool output | Controls text from a web page, document, relay event, or MCP result that the agent ingests | A6, A1 via confused-deputy tool use |
| AT-2 | Malicious document/media | Crafts PDF/image/audio reaching `pdftotext`, `pdftoppm`, OCR, or ffmpeg | A5, A7, host via subprocess |
| AT-3 | Malicious local process on the same host | Connects to loopback sidecars, the inference IPC socket, or wallet-approval path | A4, A6, A7 |
| AT-4 | Compromised or malicious MCP server/configuration | Runs with the env the editor injects; speaks stdio JSON-RPC | A1, A2, A5, A6 |
| AT-5 | Network attacker: relay, mint, provider, web endpoint | MITM, malicious relay events, malicious mint responses | A3, A4, A5 |
| AT-6 | Malicious web content fetched by research/corpus tools | Chooses SSRF targets and redirect chains | A1, internal network |
| AT-7 | Operator error/misconfiguration | Weak passphrase, over-broad allowlist, unintended mainnet enablement | A2, A4 |
| AT-8 | Build-time/supply-chain attacker | `build.rs` codegen, proc macros, crates.io | Out of scope beyond inventory; dependency notes route to operator |

### 1.4 Trust boundaries and data flows

| ID | Boundary | Crosses | Enforcement points observed (all `inferred` until pass 4) |
|----|----------|---------|------------------------------------------------------------|
| TB-1 | Editor (GPUI) ↔ MCP server child processes | stdio JSON-RPC tool calls/results; spawn-time env | `kask/crates/hkask-mcp/src/runtime.rs:743,893,1864`; per-server config/credential allowlists at `kask/crates/kask_bridge/src/mcp_servers/env.rs:13-30,101-176` |
| TB-2 | MCP server ↔ external network | HTTPS/WSS to providers, relays, mints, web | URL validation `kask/crates/hkask-mcp-server/src/security.rs:266`; connect-time `ValidatingDnsResolver` at `security.rs:304-340`; server-specific clients |
| TB-3 | MCP server ↔ filesystem/SQLCipher DBs | Reads/writes under the data dir | SQLCipher `kask/crates/hkask-storage/src/core/connection.rs:425,561`; contained atomic writes `kask/crates/hkask-mcp-server/src/server/validation.rs:16-30,603-650` |
| TB-4 | Editor ↔ OS keychain | Secret read/write | `kask/crates/hkask-keystore/src/keychain.rs:529,567,844-909`; children receive env vars, not keychain handles |
| TB-5 | MCP server ↔ editor inference IPC socket | Inference requests/responses; worktree and signing requests | `kask/crates/kask_bridge/src/inference_ipc_server.rs:229,343-369,392,1221`; same-UID `peer_cred` check on Unix at `:343-369`; `hkask-ipc-wire/src/inference_ipc.rs:114` |
| TB-6 | Loopback sidecars ↔ local processes/browsers | WebSocket/HTTP on loopback: nostr-relay, blossom | Bind/128-connection cap `kask/crates/hkask-mcp-server/src/loopback.rs:18-22,87-99`; relay `Origin`/`Host` refusal `kask/mcp-servers/hkask-mcp-nostr-relay/src/accept.rs:69-99` |
| TB-7 | GPUI widgets/panels ↔ untrusted rendered content | Markdown, fenced viz blocks, media metadata, tool output | Block dispatch `crates/hkask-viz-core/src/hkask_viz_core.rs:355-398`; private-block stripping `crates/composition_panel/src/privacy.rs:18`; widget parsers |
| TB-8 | Editor ↔ wallet spend path | Approval, key use, proof spend | Editor-side caps/modal/HMAC receipts `kask/crates/kask_bridge/src/wallet_approval.rs:7-19,57-68,250-257`; policy `kask/crates/hkask-wallet-core/src/policy.rs:25` |
| TB-9 | Editor ↔ Nostr signing path | Event-signing requests | Editor-only signing `kask/crates/hkask-nostr-signer/src/sign.rs:341`; server asks over IPC `kask/mcp-servers/hkask-mcp-nostr-client/src/server.rs:798-815`; dependency exclusion `kask/mcp-servers/hkask-mcp-nostr-client/Cargo.toml:21-31` |
| TB-10 | `wa-read` ↔ WhatsApp IndexedDB | Read-only filesystem access to a browser profile | `kask/crates/wa-read/src/storage.rs:345`; CLI entry `src/main.rs:529` |

Primary data flow: user prompt → editor → inference (TB-5) → tool call → MCP server (TB-1) → network/DB (TB-2/TB-3) → tool result → editor → rendered panel (TB-7). Secrets flow editor→child only via env at spawn (TB-1/TB-4); signing and spend authority are designed to remain in the editor (TB-8/TB-9).

### 1.5 Shostack's four questions

1. **What are we working on?** A local-first, single-operator research environment: a Zed fork hosting kask panels, 11 built-in MCP servers as stdio child processes, SQLCipher local stores, a Nostr identity, and a Cashu/Lightning wallet — all acting with the operator's authority.
2. **What can go wrong?** STRIDE per boundary (§1.6). Load-bearing risks: confused-deputy tool use via prompt injection (TB-1/TB-7), secret exfiltration via env-injected credentials (TB-1/TB-4), unauthorized spend or signing (TB-8/TB-9), SSRF from tool-driven fetches (TB-2), and local-process abuse of loopback sidecars (TB-6).
3. **What are we doing about it?** Controls observed during inventory, all `inferred` until pass 4 tests them: fail-closed unknown-server credential filtering (`env.rs:17-24`), per-server `config_env`/`credentials` allowlists, URL validation plus a connect-time validating DNS resolver (`security.rs:266,304-340`), contained atomic writes (`server/validation.rs:12-30,603-650`), editor-gated spend with hard caps and HMAC receipts (`wallet_approval.rs:7-19`), editor-only signing with a server dependency exclusion, loopback Origin/Host refusal plus a 128-connection cap, SQLCipher at rest, and `#![forbid(unsafe_code)]` in several crates (for example `kask/crates/hkask-lisp/src/hkask_lisp.rs:1`).
4. **Did we do a good job?** **Only partially, and the gaps are now measured.** The bounded review found one High/blocker custody failure, nine Medium/should-fix findings, and seven lower-severity findings (six Low/nit, one Note/FYI). The deterministic harness floor passed (18 runs, 13/13 probes validated per run), SA-1 is `done`, SA-2 is `floor_met`, and a separate examiner challenged the highest-stakes claims. This is still not a comprehensive audit: dynamic exploitability, third-party SDK internals, the dependency advisory surface, and upstream agent mediation remain outside the evidence. §5 states the residual risk; §4.3 states the fixes awaiting approval.

### 1.6 STRIDE per trust boundary

| Boundary | S | T | R | I | D | E |
|---|---|---|---|---|---|---|
| TB-1 editor↔MCP stdio | Spoofed server binary/config (AT-4) | Tool-result tampering after local compromise | Tool results lack independent provenance; `server/call_provenance.rs` is a review target | Env-injected secrets leak via tool output or logs | Child crash/hang/unbounded output | Confused deputy: agent invokes high-impact tool on injected instruction (AT-1) |
| TB-2 MCP↔network | Relay/mint/provider impersonation (AT-5) | Response tampering; TLS/redirect policy gaps | Weak request attribution | SSRF to internal services (AT-6); credential-in-URL | Relay/mint/provider unavailability | — |
| TB-3 MCP↔FS/DB | — | DB tampering if passphrase/config is weak (AT-7) | Audit-ledger gaps | Passphrase disclosure → full DB read | Disk exhaustion via corpus/media writes | Path traversal in file-writing tools |
| TB-4 editor↔keychain | — | — | — | Keychain read by another local process (OS-dependent) | Keychain unavailable → degraded/failed operation | — |
| TB-5 inference IPC | Rogue local client or socket squatting | Request/response tampering on the socket | Unattributed inference or signing requests | Prompt/response disclosure to a local process | Socket/accept-loop exhaustion | Local process drives inference spend, worktree creation, or signing |
| TB-6 loopback sidecars | Browser-origin WebSocket hijack; `Origin` refusal is the observed control | Event/blob injection | Admission-log gaps | Event/blob disclosure to local processes | Connection flood (observed 128 cap) | Relay used as spam/amplification origin |
| TB-7 widgets↔content | — | Rendered markdown/media-metadata injection | — | Exfiltration via rendered links/images | Render-time DoS on huge payloads | Script/HTML execution in panel context, if any such path exists |
| TB-8 wallet spend | Forged/replayed approval receipt | Ledger tampering | Missing spend attribution | Key/proof disclosure | Ledger lockout | Spend without operator consent — the critical failure |
| TB-9 Nostr signing | Forged sign request over IPC | — | Signed-event ambiguity | Key extraction through an IPC defect | — | Signing without operator intent |
| TB-10 wa-read | — | — | — | WhatsApp message disclosure | — | — |

### 1.7 Ontology anchors (recorded per house discipline)

| Term | Anchor | Verification and consequence |
|---|---|---|
| threat model | `derived:threat_modeling` — Shostack, *Threat Modeling: Designing for Security* (Wiley, 2014); NIST SP 800-154; operator ruling 2026-11-18 | `verified` via `onto_anchor`; supplies the four-question frame used in §1.5 |
| attack surface | `core:5w1h_core` (coarse) | `verified` via `onto_anchor`; no published/derived concept matched. No private definition assigned; promotion requires an operator ruling (open question 6) |
| trust boundary | `core:5w1h_core` (coarse) | Same: coarse anchor and ruling path retained; the term is used operationally as a table label, not presented as a new ontology concept |

---

## 2. Review methodology

### 2.1 Pass 1 — Orientation & inventory (EXECUTED)

**Method:** enumerate `Cargo.toml` `members`; inspect per-crate manifests and source layout; sweep for tool registrations, process spawns, `unsafe`, keychain/env access, IPC, and GPUI action/render surfaces. This follows `kask-seam-audit` discipline: claims carry paths and locations, and findings (when passes 4–5 run) must cite `file:line`.

#### 2.1.1 Core kask crates (31)

| Crate | Inventoried surface (`file:line`) |
|---|---|
| hkask-types | Foundation types/ports; SSRF address classification `src/net_guard.rs:174-186`; `SecretRef` `src/secret.rs:17`; `MemoryPort` `src/ports/memory_port.rs:100` |
| hkask-ipc-wire | Wire protocol types: `InferenceRequest` `src/inference_ipc.rs:114`; wallet/Nostr/kanban/media/curator/scenario wire modules under `src/` |
| kask_bridge | Editor↔kask seam: env construction/credential filtering `src/mcp_servers/env.rs:13-30,101-176`; inference IPC server `src/inference_ipc_server.rs:229,392`; wallet approval `src/wallet_approval.rs:250`; settings `src/settings.rs` |
| hkask-keystore | OS keychain `src/keychain.rs:529,567`; DB passphrase resolution/provisioning `:844,881,909` |
| hkask-regulation | Regulation ledger `src/runtime.rs:618`; runtime alerts `src/algedonic.rs:35`; loops/dampener/energy modules |
| hkask-forecast | Forecast/posterior computation: `Evidence` and `recompute_posteriors` `src/posterior.rs:31,506`; volatility `src/volatility.rs:12` |
| hkask-lisp | Sandboxed evaluator: `#![forbid(unsafe_code)]` `src/hkask_lisp.rs:1`; source/env/step/depth/output limits `:73-85` |
| hkask-memory | SQLCipher memory store `src/memory_store.rs:296,329`; read-only open paths `:360,374`; federated recall `src/federated_recall.rs:69` |
| hkask-mcp | Managed child runtime `src/runtime.rs:743`; spawn/handshake `:893`; invocation `:1864`; tool-port error taxonomy `src/tool_port.rs:26` |
| hkask-mcp-server | Canonical stdio server entry `src/hkask_mcp_server.rs:57-69`; SSRF URL validation `src/security.rs:266` and connect-time resolver `:304-340`; contained writes `src/server/validation.rs:16-30,603-650`; loopback `src/loopback.rs:18-22` |
| hkask-mcp-test-support | Test-only harness: closed-schema check `src/schema.rs:12`; envelope parser `src/lib.rs:19` |
| hkask-storage | SQLCipher database `src/core/connection.rs:425,561`; read-only paths `:576,601`; deliberate `#[allow(unsafe_code)]` sqlite-vec FFI `:260-273` |
| hkask-inference | Editor inference IPC client `src/inference_ipc_client.rs:316,329`; local media router `src/media_router.rs:10`; rerank/decision paths |
| hkask-bridge-ontology | Term resolution `src/term_resolution.rs:46,203`; published terms `src/published.rs:21`; derived concepts `src/derived.rs:24` |
| hkask-condenser | Context condensation engine `src/engine.rs:22,39`; profile types `src/types.rs:29` |
| hkask-steer-core | Steer prompt tool-name extraction `src/hkask_steer_core.rs:26`; std-only portable core |
| dme-harness | Direct-model-edit CLI/library: `#![forbid(unsafe_code)]` and module surface `src/lib.rs:1-30`; `probe`/`convert`/`contrast`/`edit` modes `src/main.rs:1-25`; entry `main.rs:31` |
| hkask-nostr-core | Public Nostr operations: `Event` `src/event.rs:30`; NIP-19 parsing `src/nip19.rs:10`; verification/encoding, no private key operations |
| hkask-git-nostr | NIP-34 configuration/input types `src/hkask_git_nostr.rs:73,104`; connection visibility `:32` |
| hkask-kanban-nostr | NIP-100 board coordinate `src/hkask_kanban_nostr.rs:54`; unsigned event type `:107`; publish policy `:95` |
| hkask-won | WoN codec `src/codec.rs:77`; settlement verification `src/settlement.rs:362`; presigned-set verification `:375`; ports `src/ports.rs:11` |
| hkask-won/interop/client-a | Interop harness `src/lib.rs:55`; test support `tests/support.rs:11` |
| hkask-won/interop/client-b | Interop harness `src/lib.rs:29`; binary entry `src/main.rs:1` |
| hkask-won/interop/regtest | Regtest harness `src/lib.rs:133`; async entry `src/main.rs:4` |
| hkask-rubric | Rubric validation `src/validate.rs:13,434`; decision computation `:392`; authority types `src/types.rs:16` |
| hkask-nostr-signer | **Secret** Nostr operations: nsec error/secret surface `src/secret.rs:12`; event signing `src/sign.rs:341`; NIP-34/NIP-100/WoN signing `:535,613,674`; editor-only by design |
| hkask-wallet-core | Spend intent `src/policy.rs:25`; validated URL `src/url_guard.rs:20`; BOLT11/amount/network modules |
| hkask-experimentation | Experiment store `src/store.rs:381`; proposal `:548`; fitness/final evaluation/selection `:1025,1348,1657` |
| hkask-kata-kanban | Idempotency store `src/idempotency.rs:124`; request hashing `:63`; spawn request wire `src/wire.rs:54` |
| hkask-media | Transcript model `src/transcript.rs:30,59`; yt-dlp classification `src/ytdlp.rs:61`; media limits/jobs/OMC modules |
| wa-read | WhatsApp IndexedDB reader: file read path `src/storage.rs:345`; CLI `src/main.rs:529` |

#### 2.1.2 Built-in MCP servers (11)

Tool counts below are **measured `#[tool(` occurrences**, including test/cfg code, not a claim about the live registered surface; each server's generated `TOOL_NAMES` pin is authoritative for its live surface. Count command and results are in §6.5.

| Server | Occurrences | Inventoried surface (`file:line`) |
|---|---:|---|
| hkask-mcp-corpus | 20 | Server entry `src/hkask_mcp_corpus.rs:454`; document conversion spawns `pdftotext` `src/services/convert.rs:1345`; OCR `pdftoppm` `src/ocr/decimation.rs:43`; SQLCipher/embedding/network paths |
| hkask-mcp-curator | 18 | Server entry `src/hkask_mcp_curator.rs:1843`; curator memory/regulation/algedonic/goal surfaces |
| hkask-mcp-experimentation | 10 | Server entry `src/server.rs:1133`; experiment registry DB via `hkask-experimentation` |
| hkask-mcp-kata-kanban | 29 | Server entry `src/hkask_mcp_kata_kanban.rs:2116`; board/goal tools; idempotency via `hkask-kata-kanban` |
| hkask-mcp-media | 81 | Server entry `src/hkask_mcp_media.rs:635`; ffmpeg subprocess `src/tools/jobs.rs:1168`; voice/gallery ffmpeg paths `src/tools/voice.rs:840`, `src/tools/gallery.rs:3020`; largest per-server surface |
| hkask-mcp-nostr-blossom | 3 | Loopback blob sidecar `src/hkask_mcp_nostr_blossom.rs:69`; HTTP client `:242` |
| hkask-mcp-nostr-client | 27 | Server entry `src/server.rs:1834`; publish/signing pipeline `:798-815`; no signing dependency `kask/mcp-servers/hkask-mcp-nostr-client/Cargo.toml:21-31`; hardened clients `src/blossom.rs:52`, `src/zaps.rs:153` |
| hkask-mcp-nostr-relay | 4 | Server entry `src/server.rs:522`; loopback WS/HTTP accept layer `src/accept.rs:69-99` |
| hkask-mcp-research | 11 | Server entry `src/hkask_mcp_research.rs:1561`; provider clients `src/research/providers/` including `raw_fetch.rs:16`; research-run ledger |
| hkask-mcp-scenarios | 29 | Server entry `src/hkask_mcp_scenarios.rs:2670`; scenario/forecast/calibration/MCDA tools; DB |
| hkask-mcp-wallet | 11 | Server entry `src/hkask_mcp_wallet.rs:25`; binary `src/main.rs:4`; Cashu/Lightning/NWC and SQLCipher proof store |

All built-in server binaries enter through `hkask_mcp_server::run_server` (`kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:57-69`), whose canonical transport is stdio.

#### 2.1.3 Kask GPUI widgets and panels (16)

| Crate | Inventoried surface (`file:line`) |
|---|---|
| hkask-panel-ui | Panel primitives: `RequestGeneration` `src/request_generation.rs:11`; generic `PanelToggleButton` `src/panel_button.rs:22` |
| kanban_panel | Panel actions `src/kanban_panel.rs:289`; toggle button `:305`; dispatches via `hkask-tool-invoker` |
| hkask-tool-invoker | Governed widget→MCP dispatch trait `src/hkask_tool_invoker.rs:131`; global setter `:147`; outcome-unknown handling `:84-106` |
| hkask-viz-core | Fenced-block renderer registry: `BlockRenderer` `src/hkask_viz_core.rs:58`; `block_renderer` `:355`; media widget bridge `:271` |
| hkask-graph-widget | Graph propagation `src/propagate.rs:71`; polytree check `:103`; layout model `src/layout.rs:24` |
| hkask-composition-graph-widget | Composition graph model `src/model.rs:28`; layout `src/layout.rs:30`; read-only view |
| hkask-kanban-widget | `KanbanWidget` `src/view.rs:102`; constructor `:137`; block body parser `src/block.rs:22` |
| hkask-steer | `SteerPanel` contract `src/center_panel.rs:33`; thread picker `src/thread_picker.rs:40` |
| composition_panel | Panel actions `src/composition_panel.rs:44`; private-block/JSON stripping `src/privacy.rs:18,39` |
| media_panel | Panel actions `src/media_panel.rs:26`; toggle button `:42`; media viewer model `src/media_viewer.rs:618` |
| nostr_panel | Panel actions `src/nostr_panel.rs:42`; toggle button `:63`; DM render surface `src/nostr_dm_view.rs:380` |
| scenarios_panel | Panel actions `src/scenarios_panel.rs:95`; toggle button `:108`; project-list model `src/model.rs:30` |
| hkask-scenarios-widget | `ScenariosWidget` `src/view.rs:72`; constructor `:79`; block parser `src/block.rs:28` |
| hkask-media-widget | Audio player `src/audio_player.rs:31`; video decoder `src/video_decoder.rs:24`; FFmpeg/media parsing surface |
| hkask-media-benchmarks | **Not inventoried for production surface — benchmark-only crate.** Benchmark `benches/playback.rs:29`; no runtime tool/panel/IPC surface claimed |
| hkask-scenarios-benchmarks | **Not inventoried for production surface — benchmark-only crate.** Benchmark `benches/scenarios_crud.rs:18`; no runtime tool/panel/IPC surface claimed |

#### 2.1.4 Inventory notes routed to the operator (not findings)

- **N-1:** corpus and media invoke external binaries (`pdftotext`, `pdftoppm`, ffmpeg-class tools). Fixed argv is visible at the cited locations; argument/path handling across all call sites is pass-4 scope (CO-1, CO-6).
- **N-2:** `hkask-storage` contains one deliberate `#[allow(unsafe_code)]` sqlite-vec FFI site (`kask/crates/hkask-storage/src/core/connection.rs:260-273`). Pass 4 must verify soundness (CO-8).
- **N-3:** `hkask-mcp-media` has the largest per-server tool surface (81 measured occurrences); prioritize it in pass 4.
- **N-4:** the dependency tree is not advisory-audited (out of scope default). `Cargo.lock` is the future scan input if the operator opts into open question 3.
- **N-5:** `hkask-won/interop/*` are interop/test harnesses; whether any release artifact ships them is `not_checked` and belongs to the build/packaging review.
- **N-6:** server `build.rs` scripts generate `TOOL_NAMES` constants; their integrity is `not_checked` (CG-10).

### 2.2 Pass 2 — Threat model (EXECUTED)

Output: §1.2–§1.7. Method: Shostack's four questions, STRIDE per boundary, asset/attacker/boundary tables, and ontology anchoring. This is a design-level model, not a set of tested vulnerabilities. Pass 4 must attempt to falsify it (`falsifiability`) and test its safety arguments (`logic`).

### 2.3 Pass 3 — Reference grounding (EXECUTED)

**Method:** `curator_federated_search(query, limit)` only; retained results with `source_id == "zk-ref-open"` and discarded `curator` and `capabilities-researcher` results. The marker field was clear: `source_id: "zk-ref-open"` with `source_kind: "corpus"`; entity refs have the form `corpus:zk-ref-open::fine:…`.

**Queries run on 2026-12-10:** `OWASP Top 10 LLM Applications 2025`; `MITRE ATLAS v5.1 adversarial machine learning threat matrix`; `NIST SP 800-218A secure software development generative AI profile`; `OWASP Application Security Verification Standard ASVS`; `Adam Shostack Threat Modeling Designing for Security four questions STRIDE`; `"FOR GEN AI 2025 Top 10 Risk" "Mitigations" OWASP LLM`; `SP 800-218 SSDF bibliography OWASP ASVS…`; `"OWASP Application Security Verification Standard 4.0.3"`. The OWASP Secrets Management cheat sheet surfaced in the ASVS query.

**Pin check — “not found” below means not found in these queries, not proof of corpus-wide absence.**

| Pinned reference | Corpus result | Citation/status |
|---|---|---|
| OWASP LLM Top 10 — 2025 edition | **Present, edition-mixed document.** 2025 text at `:3` and `:10`; 2024 text at `:8` | `corpus:zk-ref-open::fine:utf8-6f776173702d6c6c6d2d746f7031302e68746d6c:3`, `:8`, `:10` — `verified` present; the pinned 2025 revision is not cleanly separated from 2024 text |
| MITRE ATLAS v5.1 | **Not found.** Only a Wikipedia article on ATLAS surfaced | `corpus:zk-ref-open::fine:utf8-6d697472652d61746c61732d616476657273617269616c2d6d6c2d77696b6970656469612e68746d6c:27` — `unverified`; operator ruling needed |
| NIST SP 800-218A (SSDF for GenAI) | **Not found.** Corpus holds SP 800-218 SSDF v1.1 | `corpus:zk-ref-open::fine:utf8-6e6973742d737364662d3830302d3231382e706466:448` — 218A `unverified`; v1.1 `verified` present |
| OWASP ASVS | **Standalone document not found.** SSDF bibliography cites ASVS 4.0.3 | `corpus:zk-ref-open::fine:utf8-6e6973742d737364662d3830302d3231382e706466:421` (bibliography; `:422` is adjacent) — `unverified` as a standalone pin |
| OWASP Code Review Guide | **Not found** in the queries | `unverified`; no corpus citation claimed |
| Shostack, *Threat Modeling* (2014) | **Not found as a book.** Cited by `derived:threat_modeling` | Anchor `verified`; corpus text `unverified` |
| OWASP Cheat Sheet Series, incl. Secrets Management | **Present** | `corpus:zk-ref-open::fine:utf8-6f776173702d736563726574732e68746d6c:0`, `:5`, `:6`, `:18` — `verified` |

**Consequence:** the four required pins cannot all be corpus-verified. The plan does not fabricate citations. The operator must choose whether to accept web-cited pins for the absent documents, substitute corpus-held editions for orientation only, or commission corpus ingestion (open question 5). In every case, the review must state which edition it actually used.

One external methodology reference **was** fetched and checked during consolidation: the OWASP Risk Rating Methodology (`https://owasp.org/www-community/OWASP_Risk_Rating_Methodology`, HTTP 200 via `web_extract`, 2026-12-10). It grounds the severity matrix in §3.1. It is not a zk-ref-open citation.

### 2.4 Pass 4 — Multi-perspective review (EXECUTED, bounded)

Each sub-pass produced register entries (§3). Deterministic evidence sweeps came first. A sub-pass that could not produce its required evidence recorded the limitation; it did not substitute prose for evidence.

| # | Skill/tool | Focus | Required evidence |
|---|---|---|---|
| 4.1 | `security-audit` (primary) | OWASP LLM Top 10 2025, ATLAS v5.1, SP 800-218A lenses; deterministic sweeps first: `Command::new`, `unsafe`, unwraps on untrusted input, SQL construction, path joins, secret/log sinks | `file:line` + sweep output + safe reproduction sketch where executable; defense-layer coverage; falsifier per finding |
| 4.2 | `grill-me` | Interrogate the design's assumptions, escalating Recall → Mechanism → Rationale → Edge Cases → Synthesis, especially TB-1/TB-8/TB-9 | Q&A record; each assumption marked upheld/refuted/unresolved with evidence |
| 4.3 | `falsifiability` | Rival hypotheses for each suspected vulnerability class; discriminating checks; no finding ships without a falsifier | Rival hypotheses + the observation that distinguishes them |
| 4.4 | `logic` | Argument structure of the threat model and every “this is safe because…” claim | Validity verdict; hidden premises named; D/P routing for computation where needed |
| 4.5 | `patterns` | Classify systemic failure modes (missing mediation, confused deputy, ambient authority) against its closed set | Pattern name + tier (`structural_analogy`/`measured_signature`/`established`) + discriminating observation |
| 4.6 | `essentialist` | Apply Exist/Surface/Contract gates to findings and proposed controls | Speculative controls removed, with reasons; surviving controls tied to an observed threat |
| 4.7 | `pragmatic-semantics` | Separate IS from OUGHT; label certainty and constraint force | Certainty/status label on every claim; proposed controls phrased as OUGHT, not IS |
| 4.8 | `pragmatic-cybernetics` | Variety balance: does the review add enough variety to match threat variety, or is it ceremony? | Feedback-loop/variety assessment; controls adding no variety flagged |
| 4.9 | `coding-guidelines` + `idiomatic-rust` | Quality bar for code-level findings and remediation sketches; no fix code composed in this phase | Each code-level finding names the idiomatic-Rust expectation it violates (ownership, typed errors, capability boundaries, `unsafe` discipline, cancellation/timeout semantics) |

**Executed results and limits**

- `security-audit`: the pinned probe harness selftest passed 13/13 and ran 18 times (one per in-scope tree). Every run carried version 1.0 and every probe row was instrument-validated (18 runs, 0 unvalidated rows). The harness produced 628 production-classified and 264 test-scoped matches; high-risk groups were adjudicated directly or by the four independent review tracks below. A supplementary census found seven additional `Command::new` sites the supplied regexes missed, so S5 is **not** claimed exhaustive.
- Four independent read-only tracks covered wallet/signing, network/SSRF/loopback, subprocess/path containment, and credentials/FFI/Lisp/wa-read. Their candidate claims were treated as leads, not facts. Each load-bearing claim in §3.5 was re-read by the Curator before inclusion.
- `grill-me`: a separate examiner asked four Mechanism/Rationale/Edge-Case questions on wallet custody, target-page expansion, and sqlite-vec. Grades: A1 Solid, A2 Solid-as-narrowed, A3 Partial (corpus_chunk extracts before parsing), A4 Partial (`pzErrMsg` contract and controlled failure outstanding). The A3 timing correction is reflected in SR-2026-006; A4 is kept at Low/inferred.
- `falsifiability`: FAL-1 admitted the wallet, target-page, and sqlite-vec claims as testable IS/declarative claims. Rival hypotheses and discriminating checks are recorded in §3.5 and §3.7.
- `logic`: routed the wallet “approval makes the child safe” inference to deductive analysis. It is invalid: P1 covers ordinary spend tools but not a child that holds the seed. LOG-1 passed for `deductive/certain`, `abductive/probable`, and `inductive/probable` labels; deductive certainty is relative to the stated premises, not premise truth.
- `patterns`: **refused**. The requested security failure modes (missing mediation, confused deputy, ambient authority) have no observable in the skill's closed set of eight dynamical patterns. No tier was fabricated; they remain security classifications checked by `logic`/`falsifiability`.
- `essentialist`: the code-oriented ESS-1 loop was not run against a Markdown plan. Its Exist/Surface/Contract questions were applied as triage: documented residual limitations and latent sinks without a live path were not promoted to findings; fixes must remove the superseded false claim or path, not merely add a parallel check.
- `pragmatic-semantics`: PS-3 passed for the review routing table (2 D steps, 4 P steps, no unrouted step, no unnamed oracle). Statements in §3.5 separate source facts, exploitability inferences, and OUGHT remediation.
- `pragmatic-cybernetics`: PC-1 returned `variety_deficit` with 13 disturbance classes, 8 review response classes, and deficit 5; no broken loop properties or uncovered S1–S5 subsystem. The deficit names supply-chain/build review, upstream agent mediation, third-party SDK internals, and the lack of dynamic fault/fuzz evidence. The review is not claimed to be comprehensive.
- `coding-guidelines` + `idiomatic-rust`: no code was applied, so no IR convergence is claimed. Remediation sketches require small typed bounds/capabilities, RAII/zeroization, explicit error propagation, cancellation/timeouts, FFI error-path tests, and pre/post-fix compiler/clippy/test evidence.

Bounded effort: the 58-crate inventory was not expanded. Full 81-tool media behavior, every `let _ =`/`.ok()?` site outside the high-risk groups, all third-party parser/SDK internals, and upstream agent mediation remain `not_checked`.

### 2.5 Pass 5 — Synthesis (EXECUTED)

The four tracks and harness leads were merged, deduplicated, and re-adjudicated. Duplicate wallet reports were consolidated; documented residuals (Nostr WSS DNS rebinding, `video_fetch`'s child-process window, and the relay's native-local-process limit) were not presented as new discoveries. Severity uses the complete OWASP matrix in §3.1. Seventeen findings resulted. Every roadmap item in §4.3 cites at least one finding or control gap. The security-audit report template measured **1 blocker, 9 should-fix, 6 nit, 1 FYI; 9 surfaces checked, 1 not checked; verdict `fail`** because a blocker is present. Ratchet proposals are in §4.4 and were ratified and implemented in P2.9.

---

## 3. Findings register

### 3.1 Severity rubric — OWASP risk rating (open question 2 default)

`verified` basis: the OWASP Risk Rating Methodology page fetched on 2026-12-10 (`https://owasp.org/www-community/OWASP_Risk_Rating_Methodology`). It is not corpus-verified.

- Estimate **likelihood** from threat-agent and vulnerability factors, and **impact** from technical or (preferably) business factors. Each factor uses 0–9. Where repeatable scoring is needed, average the factor values.
- Convert the 0–9 estimates to levels: **0 to <3 = Low; 3 to <6 = Medium; 6 to 9 = High**.
- Combine levels with the complete OWASP matrix (no unbanded scores):

| Impact ↓ / Likelihood → | Low | Medium | High |
|---|---|---|---|
| **High** | Medium | High | Critical |
| **Medium** | Low | Medium | High |
| **Low** | Note | Low | Medium |

Severity values are **Note, Low, Medium, High, Critical**. Every rating records the L and I factor rationale and the matrix cell, not just the band. If business-impact evidence is absent, use technical impact and say so. CVSS 3.1/4.0 is available only if the operator selects it at the gate.

### 3.2 Required fields per finding

`id` (`SR-YYYY-NNN`) · `title` · `severity` (matrix cell + L/I factor rationale) · `location` (`file:line`, or explicit `not located — needs dynamic check`) · `boundary` (`TB-n`) · `class` (STRIDE / OWASP LLM / ATLAS tactic) · `description` · `evidence` (commands/observations) · `reproduction sketch` (safe static or test-only reproduction; no live exploit) · `falsifier` (the observation that would refute it) · `status` (`not_checked` | `inferred` | `verified`) · `remediation sketch` (idiomatic-Rust-aware direction; no code required) · `trace` (plan item IDs).

**No finding ships without a falsifier. No `verified` label without a check that was actually run.**

**Findings-produced criterion:** passes 1–3 produced **no findings**; that historical criterion is **not-applicable-when-no-findings**, not silently checked. Passes 4–5 subsequently produced the 17 findings in §3.5; every one carries the required fields.

### 3.3 Candidate observations from passes 1–3 (provenance; dispositions in §3.6)

These are recorded so they are not lost. None is a confirmed vulnerability. Each requires pass 4 to confirm or refute.

| ID | Observation and location | Falsifier / discriminating check | Status |
|---|---|---|---|
| CO-1 | Corpus spawns `pdftotext` and `pdftoppm` on operator-supplied documents; fixed argv is visible at `kask/mcp-servers/hkask-mcp-corpus/src/services/convert.rs:1345-1349` and `src/ocr/decimation.rs:43-47`, but containment of all input/output paths and remaining call sites is unreviewed | Show every invocation uses fixed argv, no shell interpolation, and contained/validated paths; a shell or unvalidated-path counterexample refutes it | not_checked |
| CO-2 | The relay intentionally accepts WebSocket clients with **no** `Origin` header; Origin refusal blocks browser-originated cross-site requests, not native local processes (`kask/mcp-servers/hkask-mcp-nostr-relay/src/accept.rs:3-11,69-77`) | Show the non-browser local-process profile is explicitly out of the intended threat model or that admission controls compensate; otherwise it is a residual-risk gap | not_checked |
| CO-3 | SSRF defense includes URL validation (`kask/crates/hkask-mcp-server/src/security.rs:266`) **and** a connect-time `ValidatingDnsResolver` intended to close DNS-rebinding TOCTOU (`:304-340`). Coverage of every network client, redirect policy, and literal/DNS path split is unreviewed | Enumerate all outbound clients and show each uses equivalent connect-time resolution and redirect policy; a client bypassing the resolver refutes the control claim | not_checked |
| CO-4 | `hkask-lisp` states no I/O/filesystem/network/env access and forbid-unsafe (`kask/crates/hkask-lisp/src/hkask_lisp.rs:1-9`); the host-function table and embeddings have not been audited | Enumerate every builtin/host entry point; one ambient-authority or I/O path refutes the no-escape claim | not_checked |
| CO-5 | `wa-read` reads WhatsApp IndexedDB through `File::open` (`kask/crates/wa-read/src/storage.rs:345`); read-only behavior and configured-profile containment across the CLI are unverified | Show all opens are read-only and all paths confined to the operator-selected profile; any write/open outside it refutes the claim | not_checked |
| CO-6 | `hkask-mcp-media` exposes the largest per-server surface (81 measured occurrences) including ffmpeg paths (`kask/mcp-servers/hkask-mcp-media/src/tools/jobs.rs:1168`; `voice.rs:840`; `gallery.rs:3020`); path handling across the surface is unaudited | Sample all file/path-taking tools and show containment, fixed argv, and no shell interpolation; one uncontrolled path refutes containment | not_checked |
| CO-7 | Wallet spend approval uses an editor modal, policy caps, and a process-ephemeral HMAC receipt key (`kask/crates/kask_bridge/src/wallet_approval.rs:7-19,57-68,250-257`); mint→verify→consume and replay-window behavior are untraced | Trace receipt mint/verify/consume; show forgery and replay are rejected and caps are re-checked atomically | not_checked |
| CO-8 | `hkask-storage` transmutes the sqlite-vec init symbol at `kask/crates/hkask-storage/src/core/connection.rs:260-273`; the SAFETY comment was read, soundness and teardown behavior were not independently verified | Verify signature/lifetime/teardown against the pinned dependency and tests, or identify a safe replacement; any invalid-call path refutes soundness | not_checked |
| CO-9 | MCP tool outputs re-enter agent context (LLM01 prompt-injection path); no systematic review of output handling exists across the 11 servers | Show instruction-like content is neutralized/contained per server, or record an explicit accepted-risk decision with rationale | not_checked |
| CO-10 | `hkask-mcp-nostr-client` delegates signing over editor IPC (`kask/mcp-servers/hkask-mcp-nostr-client/src/server.rs:798-815`); the editor-side authorization and payload constraints are untraced | Trace every sign request kind to editor checks; show only intended event kinds/payloads can be signed and with correct operator authority | not_checked |

### 3.4 Register template (for passes 4–5)

```text
ID: SR-2026-001
Title: <one line>
Severity: <Note|Low|Medium|High|Critical> (L=<level + rationale>; I=<level + rationale>; matrix cell=<…>)
Location: <file:line | not located — needs dynamic check>
Boundary: TB-n    Class: <STRIDE | LLMxx | ATLAS tactic>
Description: <what and why it matters>
Evidence: <commands/observations; pass-4 sweep output>
Reproduction sketch: <safe static or test-only reproduction; no live exploit>
Falsifier: <what would refute this>
Status: not_checked | inferred | verified
Remediation sketch: <idiomatic-Rust-aware direction; no code in the plan>
Trace: <plan item IDs, e.g. P2.3>
```

### 3.5 Findings from passes 4–5

All 17 findings are source-traced. “Verified (source)” means the cited lines were re-read and, where named, the existing test/gate ran. It does **not** mean a runtime exploit was demonstrated. Each row includes the required location, affected boundary/class, reproduction sketch, falsifier, remediation sketch, and trace. OWASP L/I is likelihood/impact; the matrix cell is the severity.

| ID and title | Severity (L/I → cell) | Status | Location, boundary, class | Evidence and reproduction sketch | Falsifier | Remediation sketch (trace) |
|---|---|---|---|---|---|---|
| **SR-2026-001 — Wallet seed custody and bearer unlock bypass spend controls** | Medium / High → **High** | Verified (source); fund movement inferred | `kask/crates/kask_bridge/src/wallet_approval.rs:672-721`; `delegation_grants.rs:27-61,93-103`; `kask/mcp-servers/hkask-mcp-wallet/src/engine.rs:388-445,484-486`. TB-5/TB-8; STRIDE S/E; LLM02/LLM06 | `DbUnlock` checks only a reusable token/effect, returns passphrase + NUT-13 seed without a prompt, and the engine builds a CDK wallet from it. The existing `missing_window_and_policy_refusals_never_touch_keychain` test passed; the DbUnlock arm reads keychain with no window. Repeat a valid-grant call twice in a test, then inspect CDK wallet construction. | A peer-bound, single-use grant and no raw seed release; or an operator ruling explicitly trusts the wallet child/excludes same-UID token theft and narrows the hard-cap claim. | Bind grants to `PeerIdentity` from `UCred`; stop exporting spend-capable seed material; otherwise document the trust model and remove the stronger claim (P2.1). |
| **SR-2026-002 — Ecash approval destination is child-asserted** | Medium / Medium → **Medium** | Verified (source) | `kask/crates/kask_bridge/src/wallet_approval.rs:426-437`; `kask/crates/hkask-ipc-wire/src/wallet_wire.rs:38-84`. TB-8; STRIDE T; LLM06 | The wire carries only display text + hash; the editor cannot derive the actual P2PK recipient. Submit a benign-looking summary with an unrelated 64-hex hash to `admit_spend` in a test and observe the modal text/receipt bind the assertion. | Editor derives display and destination hash from a typed recipient/P2PK field. | Add a serde-tagged `EcashDestination`, validate/derive in the editor, and bind it into the receipt (P2.1). |
| **SR-2026-003 — WoN settlement skips caps and `mainnet_enabled`** | Low / High → **Medium** | Verified (source) | `kask/crates/kask_bridge/src/wallet_approval.rs:1203-1248`; contrast `:1076-1085`; `hkask-wallet-core/src/policy.rs:198-242`. TB-8; STRIDE E; LLM06 | WoN finalization checks network/keychain consent but never calls `check_policy` or `reserve`; `remaining_daily_cap_sats` is 0. In a test, finalize a WoN intent above a tiny cap and observe receipt issuance with no ledger reservation. | WoN invokes the same policy/reservation path or a separately approved WoN limit policy exists. | Make all value-moving rails construct a `PolicyCheckedIntent` and reserve before receipt (P2.1). |
| **SR-2026-004 — “Rolling 24h” cap resets at process restart** | Medium / Medium → **Medium** | Verified (source) | `kask/crates/kask_bridge/src/wallet_approval.rs:53-55`; `kask/crates/hkask-wallet-core/src/policy.rs:153-157,257-271`. TB-8; STRIDE T; LLM06 | The only ledger is a process-global `Vec`. Reserve in one ledger, construct a fresh ledger as a restart, and `spent_in_window` is zero. | Reservations persist and rehydrate/prune at startup. | Persist reservations editor-side and load them into the in-memory index in one transaction (P2.1). |
| **SR-2026-005 — Receipt MAC/expiry/single-use claims are not production-enforced** | Low / Medium → **Low** | Verified (source) | `kask/crates/hkask-wallet-core/src/policy.rs:282-283,348-377`; `kask/mcp-servers/hkask-mcp-wallet/src/engine.rs:146-154`. TB-8; STRIDE T/R | `verify_approval_receipt` has no production caller; `ensure_approval_matches` omits MAC/expiry and no consumed-ID store exists. Test with `mac_hex=""`, `expires_at=0`, and a non-empty `approval_id`: field matching succeeds. | A production path verifies MAC/expiry and one-time consumption, or the receipt is explicitly non-authoritative. | Consume receipts editor-side with a TTL store, or remove the misleading receipt surface (P2.1). |
| **SR-2026-006 — Target-page count and span are unbounded** | Medium / Medium → **Medium** | Verified (source); dynamic effect not_checked | `kask/mcp-servers/hkask-mcp-corpus/src/ocr/triage.rs:128-171`; `services/convert.rs:642-649`; `tools/document.rs:536-543`; `ocr/decimation.rs:48-68`. TB-3/TB-1; STRIDE D; LLM10 | `pages.extend(lo..=hi)` allocates before PDF page count; sparse selections render first-to-last. In a memory-capped subprocess, call `corpus_convert`/`corpus_chunk` with a huge range and with `{1, large}` on a one-page PDF; measure allocation/process outcome. | Parser rejects over-budget count/span before allocation and the renderer handles sparse pages without a full interval. | Add a bounded `PageSelection` range type, cap count/span before allocation, and render contiguous runs or selected pages only (P2.2). |
| **SR-2026-007 — Office archive expansion is not budgeted** | Medium / Medium → **Medium** | Inferred (parser internals not fully checked) | `kask/mcp-servers/hkask-mcp-corpus/src/backend/docx.rs:19-24`; `pptx.rs:14-22`; `xlsx.rs:12-15`. TB-3; STRIDE D; LLM10 | The compressed input is capped at 32 MiB but no caller-side uncompressed/entry budget exists; the DOCX reader calls `read_to_end` on archive entries. Build a high-compression fixture within the cap and measure expansion/parse behavior. | Backends enforce an uncompressed-size and entry budget before parsing. | Preflight archive entry count/total uncompressed size and use bounded entry readers (P2.2). |
| **SR-2026-008 — Local image/data-URI reads have no byte budget** | Medium / Medium → **Medium** | Verified (source) | `kask/mcp-servers/hkask-mcp-media/src/gallery/vision.rs:49-75`; `tools/gallery.rs:1036-1040`. TB-3; STRIDE D; LLM10 | `describe_image` passes caller text to `tokio::fs::read` or base64 decode with no pre-read cap, then decodes. In a memory-capped child, supply a large/sparse local file or oversized data URI and measure. | A named pre-read cap applies to local files and data URIs before allocation/decode. | Add a shared byte-budgeted image loader and reject over-budget sources before reading (P2.3). |
| **SR-2026-009 — Video frame allocation uses source dimensions without a cap** | Medium / Medium → **Medium** | Verified (source); dynamic effect not_checked | `crates/hkask-media-widget/src/video_decoder.rs:1320-1334,1595-1607`. TB-7; STRIDE D; LLM10 | Decoder/scaler dimensions come from the source and `width * height * 4` is allocated with no cap. In a memory-capped subprocess, open a crafted large-dimension video and observe rejection/allocation. | Decoder rejects dimensions over a pixel/byte budget before scaler/frame allocation. | Validate dimensions/overflow and reject over-budget frames before allocation (P2.3). |
| **SR-2026-010 — Widget yt-dlp child has no timeout/kill/output cap** | Medium / Low → **Low** | Verified (source) | `crates/hkask-media-widget/src/streaming.rs:276-294`. TB-7; STRIDE D; LLM10 | `.output().await` has no timeout, kill-on-drop, or stdout/stderr bound. Substitute a sleeping/oversized-output fake yt-dlp and observe the worker. | Child has timeout, kill-on-drop, and output ceilings. | Use a shared bounded-child helper with `kill_on_drop(true)` and capped output (P2.3). |
| **SR-2026-011 — sqlite-vec receives NULL `pzErrMsg`** | Low / Medium → **Low** | Verified (source); failure trigger inferred | `kask/crates/hkask-storage/src/core/connection.rs:270-273`; `sqlite-vec-0.1.9/sqlite-vec.c:10129-10141`; SQLite extension contract `/usr/include/sqlite3.h:7277-7286`. TB-3; STRIDE D | The failure branches write `*pzErrMsg` unconditionally and the wrapper passes NULL; SQLite expects a valid out-pointer initialized to NULL. Force a registration failure in a subprocess and compare NULL vs valid out-parameter behavior. | A valid out-parameter is passed and controlled failure returns `Err` without a crash. | Use a typed extern declaration, caller-owned errmsg, and `sqlite3_free`; add error-injection coverage (P2.4). |
| **SR-2026-012 — First-run passphrase provisioning can race and overwrite** | Low / High → **Medium** | Verified (source) | `kask/crates/hkask-keystore/src/keychain.rs:881-897,529-545`. TB-4; STRIDE T; LLM02/LLM06 | Resolve/generate/store is not atomic and `create_item(..., true)` replaces. Barrier two callers after `NotFound`, compare returned values with the final stored value. | Single-flight + create-if-absent + read-back leaves one stable winner. | Add a provisioning lock and a `store_new_by_key` using `replace=false` (P2.4). |
| **SR-2026-013 — Provider response bodies are read without a byte ceiling** | Medium / Medium → **Medium** | Verified (source) | `kask/mcp-servers/hkask-mcp-research/src/research/providers/firecrawl.rs:203-206`; `providers.rs:49-54`; `kask/crates/hkask-inference/src/media_providers.rs:271-277`. TB-2; STRIDE D; LLM10 | Timeout limits duration, not bytes; `.text()` runs before parsing/output clamping. Stream an oversized local provider fixture and measure acceptance/allocation. | Every provider response uses a streaming byte ceiling before parsing. | Use `http_guard::read_response_bytes_bounded` for every provider response (P2.5). |
| **SR-2026-014 — Blossom delete reports success when unlink fails** | Low / Medium → **Low** | Verified (source) | `kask/mcp-servers/hkask-mcp-nostr-blossom/src/storage.rs:481-489`; `http.rs:1013-1024`. TB-3; STRIDE R/I; LLM02 | Metadata commits, `let _ = remove_file` runs, and HTTP returns `blob_unlinked: true`. Make the blob directory non-writable after staging, delete the final owner, and compare response with `Path::exists()`. | Unlink failure is a distinct outcome and success is emitted only after the file is gone. | Use tombstone → unlink → finalize with startup retry and typed cleanup errors (P2.6). |
| **SR-2026-015 — Nutzap approval omits value and P2PK lock target** | Low / Medium → **Low** | Verified (source) | `kask/crates/kask_bridge/src/nostr_signing.rs:1707-1720`; `kask/mcp-servers/hkask-mcp-nostr-client/src/server/publish.rs:921-928`. TB-9; STRIDE T/R; LLM06 | Prompt shows proof count, not amount or P2PK target; the wire omits both. Call `admit_nutzap` with proofs of different amounts and inspect the wire/prompt. | Editor parses/displays proof total and P2PK target and binds them to the signed event. | Add typed amount/P2PK fields, validate editor-side, and include both in the prompt (P2.7). |
| **SR-2026-016 — Blossom wildcard CORS exposes list/blobs to reachable origins** | Low / Medium → **Low** | Inferred (browser reachability) | `kask/mcp-servers/hkask-mcp-nostr-blossom/src/http.rs:109-125,1069-1092`. TB-6; STRIDE I; LLM02 | `/list/<pubkey>` and blob reads are unauthenticated and all JSON responses carry `Access-Control-Allow-Origin: *`. In-process test: send Origin `https://evil.example` to `/list/<pubkey>` and inspect status/CORS; browser PNA/mixed-content behavior remains untested. | Supported browsers cannot reach the port, or management/list routes are CORS/session restricted. | Split playback CORS from management/list policy; add Origin/session capability for list and management (P2.6). |
| **SR-2026-017 — Durable IFC observation writes silently discard failures** | Low / Low → **Note** | Verified (source) | `kask/crates/hkask-types/src/ifc.rs:670-695`. TB-1; STRIDE R; S8 | `create_dir_all` and `writeln!` errors are discarded while open errors warn; the log is production-wired from `crates/agent/src/thread.rs:3990-3992`. Point the log at a read-only directory and compare observable failure with the missing warning. | Every write/create failure is logged or returned through a caller-visible path. | Surface create/write errors through `tracing::warn!` and add a failure-path test (P2.8). |

### 3.6 Candidate disposition and refuted/down-ranked claims

| Candidate | Disposition |
|---|---|
| CO-1 | Promoted in part: subprocess/archive bounds are SR-2026-006/007; fixed argv and absence of shell interpolation were confirmed at the inspected sites. |
| CO-2 | **Refuted as a browser-origin bypass; documented residual.** Relay refuses every `Origin` and requires exact loopback `Host` (`accept.rs:69-99`). Native local-process access is explicitly documented in `server.rs:43-48`, so it is not a new finding. |
| CO-3 | **Raw-fetch SSRF refuted statically** (`raw_fetch.rs:40-50,84-146`). Provider response bounds are SR-2026-013. Nostr WSS rebinding (`config.rs:105-109`) and `video_fetch` (`processing.rs:1174-1179`) are explicit code-commented residuals, not newly claimed defects; they require operator hardening decisions. Wallet CDK resolve-to-connect remains a CG-6 check pending external-client verification. |
| CO-4 | **Refuted for current production embeddings.** `hkask_lisp.rs:1055-1145` contains arithmetic/list/string/boundary builtins only; no I/O, env, network, or process primitive and no external production `NativeFunc` registration was found. The public low-level `Env` API remains a future-embedding caveat. |
| CO-5 | **Confirmed with limits, not a finding.** `wa-read` uses regular-file `File::open` (`storage.rs:345-365`) and fixed file/byte/record bounds. It is read-only under its documented immutable-input contract; it is not a profile allowlist or wall-clock/heap sandbox. |
| CO-6 | Promoted in part: SR-2026-008/009/010. Fixed executable selection and `ContainedWriter` final-component defenses were confirmed. Full 81-tool media depth remains `not_checked`. |
| CO-7 | Promoted and split: SR-2026-001 through SR-2026-005. |
| CO-8 | Promoted: SR-2026-011. Normal signature/lifetime/teardown reasoning held; the failure-only NULL out-parameter is the remaining defect. |
| CO-9 | Retained as **CG-8**, not a standalone exploit finding. Research/media/corpus outputs are inconsistently labeled/mediated; Nostr's `content_trust` field is a positive contrast. Upstream agent mediation was outside scope and prompt-injection success was not established. |
| CO-10 | Partially promoted: SR-2026-015. The Nostr client has no signing key dependency and ordinary BOLT11/NWC/modal/restore controls were source-verified; no local signing path was found. |

Additional down-ranked items:

- **Documented residual, not new:** Nostr SDK DNS rebinding (`config.rs:105-109`), `yt-dlp` child resolution (`tools/processing.rs:1174-1179`), and the post-admission directory-symlink race (`server/validation.rs:600-602`). These are candidates for a separate hardening decision, not evidence of an unknown control.
- **Latent hygiene, no live sink:** `InferenceConfig`, `KeychainCredentialRead`, and `ServerEnv` derive `Debug`/`Serialize` despite secret fields. No production formatting sink was found, so this is CG-7 hardening, not a claimed leak.
- **Silent cleanup paths:** prepared-send cancellation errors (`hkask-mcp-wallet/src/engine.rs:1320-1325,1357-1364`) and corpus incomplete-output cleanup (`tools/document.rs:1056,1137`) are tracked with SR-2026-017 as failure-surfacing work, not separate vulnerabilities.
- **S2 default passphrase:** refuted. `check-no-default-passphrase.sh` scanned 638 Rust files successfully; the seven S2 hits were examples/maintenance CLIs, comments, tests, or env-var names.
- **Ordinary wallet controls refuted:** NWC spend hard-cap bypass, BOLT11 amount/destination substitution, modal-button confusion, restore-to-spend substitution, settings-only mainnet activation on the normal path, and concurrent normal-path cap races.

### 3.7 Falsification log (top claims)

| Claim | Rival hypotheses and discriminating observation | Outcome |
|---|---|---|
| Wallet child cannot bypass approval | H1: every spend path uses `wallet_spend_approve`. H2: the child holds usable seed and can build a CDK wallet directly. H3: wallet child is explicitly trusted, so hard caps are not intended to constrain it. **Discriminator:** trace `DbUnlock` output into `WalletEngine`/CDK and ask the operator to rule on H3. | H1 **eliminated** by source + existing test. H2 **corroborated** by `engine.rs:484-486`; fund movement remains source-inferred, not executed. H3 is the live remainder and determines final severity (`untested_remainder`, missing evidence = operator trust-model ruling). |
| Huge target-page input has an availability effect | H1: range expansion is bounded by PDF page count. H2: expansion is unbounded but the allocator safely rejects. H3: expansion causes memory/CPU/disk exhaustion. **Discriminator:** memory-capped subprocess with huge count/span and a one-page PDF. | H1 **eliminated for `corpus_convert`** (parse precedes extraction) and **not applicable to `corpus_chunk` ordering** (extraction precedes parse). H2/H3 remain dynamic `untested_remainder`; no OOM/abort is claimed. |
| sqlite-vec NULL is a crash defect | H1: C guards the out-pointer. H2: API permits NULL. H3: a reachable registration failure writes through NULL. **Discriminator:** inspect contract and force controlled registration failure. | H1 **eliminated** by `sqlite-vec.c:10129-10141`; H2 **eliminated** by SQLite's extension contract (`/usr/include/sqlite3.h:7277-7286`). H3 source-corroborated, but production trigger/crash remains `untested_remainder`; severity stays Low. |
| Blossom delete can lie about durability | H1: unlink errors are propagated. H2: metadata/unlink order guarantees the file is gone. H3: unlink failure is hidden after commit. **Discriminator:** force unlink failure after staging and compare response to `Path::exists()`. | H1/H2 **eliminated by source** at `storage.rs:481-489`; H3 **corroborated by source**, dynamic filesystem test still owed. |

### 3.8 Resolution status (2026-12-10)

The operator chose **editor-only seed** for SR-2026-001. The wallet engine, proof store, SQLCipher passphrase, and spend-capable seed now live in `kask_bridge::wallet_runtime`; the MCP child is a thin proxy and the old `WalletDbUnlock`/seed-export path is deleted. P2.1 itself changed only the wallet/editor scope; P2.2–P2.8 are recorded below.

| Finding | Fix implemented | Verification |
|---|---|---|
| SR-2026-001 | `kask/crates/kask_bridge/src/wallet_runtime.rs` hosts the engine; `kask/mcp-servers/hkask-mcp-wallet/src/hkask_mcp_wallet.rs` runs a remote proxy; `WalletDbUnlock`, `WalletDbKey`, `request_db_unlock`, and `admit_db_unlock` are removed from wire/client/server/approval paths. | Proxy test proves only typed tool calls cross IPC with no key-material fields; `wallet_tool_call_requires_the_parent_grant`; `cargo check --workspace` and `check-hkask-no-zed-deps.sh`/`check-mcp-servers.sh` pass. Dynamic fund movement is still `not_checked`. |
| SR-2026-002 | `WalletSpendRequestWire` carries `p2pk_pubkey`; `admit_spend` derives the authoritative mint/P2PK destination and rejects mismatched child assertions. | `wallet_approval::tests::ecash_send_binds_editor_derived_p2pk_destination`; wallet suite 42 tests pass. |
| SR-2026-003 | WoN settlement now runs `check_policy` before approval and `reserve` before minting the receipt; `remaining_daily_cap_sats` is computed, not zero. | `wallet_approval::tests::won_finalization_enforces_spend_caps_and_reserves` (refusal leaves ledger at zero). |
| SR-2026-004 | `RollingSpendLedger` exposes snapshot/restore; the editor persists reservations at `mcp/wallet/spend-reservations.json`, reloads them at startup, and fails closed on an unreadable ledger instead of resetting the cap. | `hkask-wallet-core` snapshot round-trip test; `kask_bridge` wallet suite; persistence path exercised by approval tests. |
| SR-2026-005 | The editor-hosted engine receives a process-ephemeral HMAC key and verifies receipt MAC, expiry, and single-use before a spend; the child no longer has a receipt-injection path. | `engine::custody_tests::keyed_approval_requires_mac_expiry_and_single_use` (tamper + replay); `kask_bridge` wallet suite. |

#### P2.2–P2.8

| Finding | Fix implemented | Verification |
|---|---|---|
| SR-2026-006 | `PageSelection` caps range span and distinct page count before allocation; target rendering uses merged contiguous runs instead of the first-to-last interval. | `target_page_ranges_are_merged_and_budgeted_before_expansion`, `target_page_count_and_range_span_fail_before_allocation`, `sparse_target_pages_do_not_expand_their_intervening_span`, `sparse_indices_become_separate_render_runs`. |
| SR-2026-007 | `backend/archive.rs` preflights ZIP entry count, per-entry and total declared sizes, and actual bounded expansion before DOCX/PPTX/XLSX parsing. | `ordinary_archive_passes_the_budget`, `entry_count_is_rejected_before_expansion`, `high_compression_entry_is_rejected_by_expansion_budget`, `total_declared_expansion_is_rejected_before_parsing`; the existing generated-DOCX test still passes. |
| SR-2026-008 | The vision loader uses a 20 MiB shared budget: encoded data-URI length is checked before decode, and local files use metadata plus a bounded reader. | `oversized_local_file_is_refused_by_byte_budget`, `oversized_data_uri_is_refused_before_base64_decode`; existing local/data-URI image tests pass. |
| SR-2026-009 | Decoder dimensions are validated before scaler creation, and frame allocation uses checked arithmetic plus `try_reserve_exact` with a BGRA byte ceiling. | `video_dimensions_are_budgeted_before_allocation`; full widget suite passes. |
| SR-2026-010 | yt-dlp version and resolution calls share a bounded runner: 60 s timeout, kill/reap on timeout, 1 MiB stdout/stderr ceilings, and `kill_on_drop` on overflow. | `yt_dlp_timeout_kills_the_child`, `yt_dlp_output_over_budget_is_refused`; existing resolution tests pass. |
| SR-2026-011 | The typed `sqlite3_vec_init` declaration passes a caller-owned `pzErrMsg`, copies the diagnostic, and releases it with `sqlite3_free`; no transmuted null out-parameter remains. | `sqlite_vec_failure_uses_and_frees_error_out_parameter` injects a failing C initializer; full storage suite passes. |
| SR-2026-012 | First-run provisioning is process-wide single-flight with a double-check; `store_new_by_key` avoids replacing an existing entry; the stored value is read back and returned as authoritative. | `store_new_by_key_preserves_an_existing_secret`, `concurrent_first_run_provisioning_elects_one_stored_value`; full keystore suite passes. |
| SR-2026-013 | Research and inference/media provider responses use bounded readers (server read ceiling / 8 MiB media-provider ceiling) before parsing. | `provider_response_reader_bounds_the_body_before_parsing`, `provider_response_reader_rejects_an_oversized_body`; research 199+85 and inference 85 tests pass. |
| SR-2026-014 | Last-owner deletion writes a durable tombstone, unlinks, then finalizes metadata; failure returns `BlobDeletePending`, reads/stats exclude tombstones, and startup retries cleanup. | `unlink_failure_leaves_a_retryable_tombstone_not_a_false_success`, `last_owner_delete_unlinks_file_then_finalizes`; HTTP returns 202/`deletion_pending`. |
| SR-2026-015 | `NostrNutzapWire` carries typed amount and P2PK fields; the editor recomputes the proof total and verifies every proof's P2PK lock before approval, and the prompt shows both. | `zap_and_nutzap_require_zap_grant_and_sign_and_verify` now covers amount mismatch and wrong-target refusal. |
| SR-2026-016 | Playback GET/HEAD keeps wildcard CORS; list/management responses have no allow-origin, management preflights lack it, and Origin-bearing list/management requests are refused. | `management_and_list_responses_are_not_cross_origin_readable`; existing playback/range/list tests pass. |
| SR-2026-017 | IFC append returns create/write errors and `record_observe` logs them; wallet cancellation failures warn; corpus cleanup failures are added to the conversion failure report. | `durable_observe_log_create_and_write_failures_are_returned`; wallet and corpus suites pass. |

#### P2.9 — original implementation record (`b73d5ca5a5`)

| Control gap | Fix implemented | Verification |
|---|---|---|
| CG-5 / CG-10 | Originally added ten finding ratchets plus `check-build-codegen.sh`, eleven selftest wrappers and shared synthetic fixtures. Reviewed the 11 server build scripts and added independent scanner tests. The shell framework was subsequently replaced by the single source-boundary owner in §4.4; this row records history, not current wiring. | Recorded at implementation: all 11 gates and selftests passed locally; `cargo test -p hkask-mcp-server --test tool_codegen` → 3 passed; CI YAML wiring inspected. Synthetic Rust snippets tested the lexical scripts, not runtime behavior. |

At that implementation checkpoint, all 17 findings had source fixes and targeted regression evidence. Current P2.9 verification ownership and its remaining limits are in §4.4. Dynamic exploitability remains unverified. **P2.10 (residual decisions) remains gated** for operator policy decisions.

---

## 4. Improvement plan

### 4.0 Named control gaps (trace targets)

- **CG-1** — Review and synthesis executed (bounded); closure remains open until fixes or residual-risk acceptance are complete.
- **CG-2** — No dependency-advisory scan (out of scope default; residual risk accepted unless the operator opts in).
- **CG-3** — No external compliance mapping (SSDF/ASVS) claimed; attachment points noted in §5.4 only.
- **CG-4** — No dynamic testing (fuzzing, pentest, fault injection); design/code review only.
- **CG-5** — `check-security-boundaries.sh` owns the remaining P2.9 source checks in `check`; its direct selftest is discovered by `gate-selftests`. Behavioral tests remain in the canonical Rust suite. GitHub Actions execution of this consolidation is `not_checked`.
- **CG-6** — The per-tool capability/authorization model is not formally verified across the 11 MCP servers.
- **CG-7** — Secrets lifecycle is not systematically audited across all 58 crates (keychain → env → child → logs).
- **CG-8** — Tool-output prompt-injection labeling is inconsistent; upstream agent mediation was not reviewed (S1 evidence gathered, CG-8 remains open).
- **CG-9** — Loopback admission was source-reviewed; dynamic browser/PNA behavior and local-process policy remain unverified (TB-6).
- **CG-10** — Build-source process/network/output checks belong to the `build-source` group of `check-security-boundaries.sh`. Independent scanner tests and live-router name equality remain in Rust CI. Source checking does not execute a suspect build script.

### 4.1 Phases

Effort figures are **uncalibrated planning estimates in person-days**, not commitments. Owner is the **operator** unless a delegated executor is named at the human gate. The operator authorized passes 4–5 and later fixes on 2026-12-10; **no source fix starts until the findings-level approval in §4.3**.

| Phase | Item | Traces to | Effort (pd) | Owner | Status |
|---|---|---|---|---|---|
| P0 | Adopt this plan; confirm scope, path, OWASP rubric, and pin policy | CG-1, CG-3 | 0.5 | operator | Done for review authorization; pins/compliance defaults still open |
| P1 | Execute pass 4 (4.1–4.9) over the 58-crate inventory; populate the register | CG-1, CG-6…CG-10, CO-1…CO-10 | 8–12 | operator + Curator | Done, bounded; residual gaps in §5.3 |
| P1 | Execute pass 5 synthesis; deduplicate root causes; assign OWASP matrix severity | CG-1 | 1–2 | Curator | Done; 17 findings in §3.5 |
| P2 | Remediate the approved findings in §4.3; each fix re-runs the failing check and carries regression evidence | SR-2026-001…017 | 5–15 | operator + executor named at gate | **P2.1–P2.9 implemented and verified; P2.10 remains gated** |
| P2 | Build the MCP tool→capability→enforcement matrix; verify or repair gaps | CG-6, CG-8 | 3–5 | operator + executor | Pending |
| P2 | Finish secrets lifecycle audit: child→logs, zeroization, redaction, restart/rotation | CG-7; assets A1/A2 | 2–3 | operator + executor | Partly done (SR-001/002/011/012/015/017) |
| P2 | Verify remaining outbound-client SSRF coverage and redirect policy | CG-6, SR-2026-013 | 1–2 | executor | Raw-fetch and several clients verified; SDK/CDK/provider paths remain |
| P3 | Verify loopback sidecar admission dynamically and document residual local-process risk | CG-9, SR-2026-016 | 1–2 | operator | Static pass done; browser/PNA test pending |
| P3 | Review `build.rs` tool-name codegen integrity and drift checks | CG-10 | 1 | executor | Done in P2.9: shared scanner reviewed; codegen check + scanner tests |
| P3 | Deepen the full media tool surface and remaining harness groups | CG-1, CG-4 | 2–4 | executor | Pending; bounded review recorded |
| P4 | Add the CI security regression gate; add `cargo audit` only if the operator opts into CG-2 | CG-5, CG-2 | 1–3 | operator | CI gate wired in P2.9; cargo-audit remains out of scope |
| P4 | Residual-risk sign-off, register archival, and review cadence (per release or quarterly) | CG-1, CG-4 | 0.5 | operator | Pending |

**Sequencing:** P0 → P1 (done) → **fix gate** → P2 → P3 → P4. P2 items may start per-finding when the operator approves the corresponding SR row. P3/P4 may be reordered after P1 evidence exists.

### 4.2 Explicitly not planned (unless the operator expands scope)

- Dependency-advisory scanning (CG-2) — default out; one-line addition to P4 if desired.
- Compliance mapping to SSDF/ASVS levels (CG-3) — §5.4 notes attachment points only.
- Dynamic testing/fuzzing/pentest (CG-4).
- Rust fix code was not composed during the review phase. It is now explicitly in scope only after the §4.3 approval; the original deferral is superseded for that later phase, not for this review record.

### 4.3 Fix packages (P2.1–P2.9 implemented; P2.10 remains gated)

Each package is independently approvable. The operator authorized the P2.1–P2.9 source fixes and CI ratchet. P2.10 still requires the named operator policy decisions. Estimates are person-days and assume one executor; every package ends with a scoped test run and a self-audit against `coding-guidelines`/`idiomatic-rust`. “Delete the old path” is part of each fix: no parallel compatibility shims.

| Package | Findings | Scope and success criteria | Effort (pd) |
|---|---|---|---|
| P2.1 Wallet custody & approval controls | SR-2026-001…005 | **Implemented (editor-only seed).** Editor hosts engine/proof store/keys; child is a thin proxy. WoN and ecash share the policy/reservation path; ecash destination is editor-derived; rolling cap persists; receipts are HMAC-bound and single-use. Success criteria and tests are in §3.8. | 4–6 (spent) |
| P2.2 Corpus input budgets | SR-2026-006/007 | **Implemented.** Bounded `PageSelection` with count/span checks before allocation; sparse pages rendered without first-to-last expansion; archive entry/uncompressed-size budgets. Success: huge ranges and high-compression fixtures fail with typed errors; normal PDFs and DOCX/PPTX/XLSX files still convert. | 1.5–2.5 |
| P2.3 Media resource bounds | SR-2026-008/009/010 | **Implemented.** Shared byte/dimension/time budgets for image load, video decode, and yt-dlp. Success: oversized sources fail before allocation/spawn; normal images/video/stream resolution still work; child is killed on timeout. | 1.5–2.5 |
| P2.4 FFI and keychain correctness | SR-2026-011/012 | **Implemented.** Typed sqlite-vec extern with valid errmsg and free; single-flight/create-if-absent passphrase provisioning. Success: forced registration failure returns `Err` without crash; concurrent first-run calls yield one stable passphrase; existing passphrase resolution still works. | 1–2 |
| P2.5 Provider response bounds | SR-2026-013 | **Implemented.** One bounded response reader for research and inference/media provider clients. Success: oversized chunked response fails before parse; normal provider payloads still parse. | 0.5–1 |
| P2.6 Blossom integrity/privacy | SR-2026-014/016 | **Implemented.** Durable delete tombstone/retry and separate CORS/origin policy for list/management. Success: unlink failure is not reported as deleted; Origin-bearing list requests are refused or CORS-restricted; normal playback GET/HEAD and signed delete still work. | 1–1.5 |
| P2.7 Nutzap approval transparency | SR-2026-015 | **Implemented.** Typed proof amount and P2PK target shown/bound at approval. Success: amount/target mismatch is refused; normal nutzap approval still works. | 0.5–1 |
| P2.8 Failure surfacing | SR-2026-017 (+ grouped cleanup paths) | **Implemented.** Replace silent `let _` cleanup/observe writes with logged/typed outcomes. Success: read-only log/cleanup paths surface failure; primary success paths remain unchanged. | 0.5 |
| P2.9 CI ratchet and build-code review | CG-5, CG-10 | **Consolidated.** One `check-security-boundaries.sh` invocation, nine fixed source-boundary groups, and one directly discovered selftest replace the eleven gates/wrappers and shared fixture/library layer. Destination binding and bounded pages are retained in behavioral tests, not duplicated source pins. See §4.4. | 1–2 |
| P2.10 Residual decisions | CG-2, CG-6, CG-8, CG-9 | Decide whether to harden Nostr WSS/CDK/provider redirect resolution, `video_fetch` child egress, tool-output trust labels, and browser/PNA behavior; decide whether to add a dependency-advisory phase. No code unless the corresponding decision is approved. | 1–2 |

### 4.4 Current P2.9 source boundaries and retained behavioral tests

`bash kask/scripts/check-security-boundaries.sh` is the single source-check owner. Its fixed groups retain wiring signals that the helper-level Rust tests do not establish. `check-security-boundaries-selftest.sh` sources those definitions and supplies only each group's minimal files, valid/invalid strings, missing-file cases and supported alternate forms. It never compiles fixture Rust, invokes a keychain, or executes `build.rs`. The eleven former gates/selftest wrappers and `security-ratchet-{lib,fixtures}.sh` are retired, not compatibility entry points.

| Finding | Remaining source group / responsibility | Retained Rust evidence and limits |
|---|---|---|
| SR-2026-001 | `wallet-bootstrap`: exclude key/seed unlock tokens from child bootstrap | Parent-grant, keyed-receipt and actual proxy-IPC tests remain. Proxy construction tests do not execute child bootstrap. |
| SR-2026-002 | No source group: destination-binding gate removed entirely | `ecash_send_binds_editor_derived_p2pk_destination` rejects misleading child text/bad hashes/invalid keys; `ecash_send_and_restore_are_not_interchangeable` retains bearer success. Field removal also breaks compilation. |
| SR-2026-003 | `won-preprompt`: policy-call witness before settlement prompt-message construction | `won_finalization_enforces_spend_caps_and_reserves` directly tests an over-cap finalizer refusal, not pre-prompt ordering or successful under-cap finalization. |
| SR-2026-004 | `ledger-persistence`: production path, loaded initializer, ordinary/WoN persistence call sites | `spend_ledger_snapshot_round_trips_and_preserves_window` tests records/window logic, not a process restart. The test-mode loader deletes its file before reading; no restart/fail-closed proof is claimed. |
| SR-2026-006 | No source group: bounded-pages gate removed entirely | Fixed valid selections, count/span refusals, sparse selection and `sparse_indices_become_separate_render_runs` remain. Neither that helper test nor the removed gate proves renderer call-site use. |
| SR-2026-007 | `archive-input`: positive production defaults and their budget bindings, separate compressed/entry read adapters, all three backend preflights | Ordinary/high-compression/count/total helper tests use independent `TINY` budgets; they do not test production default values or backend admission wiring. |
| SR-2026-008 | `media-read`: bounded file read after metadata inspection | Tiny local/data-URI positive and oversized-input negative tests remain. The oversized local fixture is rejected by metadata, not a deterministic file-growth race. |
| SR-2026-009 | `video-allocation`: fallible BGRA frame reservation | Dimension-budget and real decoder tests remain. They do not inject allocator failure; either `try_reserve` or `try_reserve_exact` satisfies the source witness. |
| SR-2026-012 | `passphrase-provisioning`: lock acquisition and create-if-absent provisioning call | Disposable-keyring first-run/concurrency/storage tests remain; they do not prove production Secret Service or cross-process CAS behavior. |
| SR-2026-013 | `http-responses`: research bounded delegation/migrated-provider calls, inherited raw-read exclusion, inference cap/stream/POST wiring | Explicit-cap oversized helper tests remain; they do not prove every provider call site or bounded allocation before eventual refusal. |
| CG-10 | `build-source`: shared generator/driver wiring, write-on-change and Cargo input/output witnesses, process/network exclusions, no generated source file | `tests/tool_codegen.rs` and per-server `tool_names_match_live_router` remain. Executing malicious build code is not an admissible replacement for inspecting it. |

The canonical `kask/scripts/test` selects `hkask-*`, `kask_bridge` and the server roster; widget defaults enable video tests. CI also explicitly executes each server's router-name pin. No Rust tests or production controls are deleted by this shell consolidation. Test-name, scanner/helper-declaration, and behaviorally covered constant pins are removed; the aggregate nonzero-test guard does not prove each retained test still exists or is enabled.

**Lexical limits:** these are source witnesses, not Rust parsing or control-flow proofs. Required witnesses ignore full-line comments and the conventional `mod tests` tail, but strings/aliases/alternate syntax can fool the checks. In particular, finding a call does not establish its reachability or error handling. The inherited HTTP exclusion matches same-line `.text().await`; unmigrated research providers still contain multiline raw reads. No universal provider-bound claim is made. The static and Cargo CI jobs run independently, so a green source gate is not pre-execution containment of build scripts. Nostr transport/dependency gates and `cargo deny` remain separate and unchanged. No new `.rules` trap or risk acceptance accompanies this consolidation.

---

## 5. Verification & residual-risk statement

### 5.1 What this review establishes now

- A `verified` workspace-membership inventory of 58 in-scope crates, each with an inventoried surface or an explicit benchmark-only reason (§2.1).
- A design-level threat model with named assets, attacker profiles, ten trust boundaries, and STRIDE coverage (§1).
- A checked reference base: corpus presence/absence is reported per query, and the severity-matrix source was fetched and read (§2.3, §3.1, §6.5).
- A bounded multi-perspective review with a machine-validated probe floor: 18 harness runs, version 1.0, 13 probes per run, zero unvalidated probe rows; SA-1 `done`, SA-2 `floor_met`. The report template measured 1 blocker, 9 should-fix, 6 nit, 1 FYI, 9 surfaces checked, 1 not checked, verdict `fail` (blocker present).
- Seventeen source-traced findings with falsifiers and remediation sketches (§3.5), plus a traceability-complete fix roadmap and ratchet proposals (§4.3–§4.4).
- **P2.1–P2.9 fixes implemented and verified (§3.8):** editor-hosted wallet custody, destination/cap/receipt controls, bounded corpus/media/provider inputs, sqlite-vec/keychain correctness, Blossom tombstone/CORS controls, nutzap value/lock approval, failure surfacing, and the CI security ratchet. Tests include `kask_bridge` 434, `hkask-mcp-wallet` 44 across unit/integration targets, `hkask-wallet-core` 24, `hkask-types` 121, `hkask-mcp-corpus` 307+2 integration, `hkask-mcp-media` 429+153 schema, `hkask-media-widget` 89, `hkask-storage` 85+27 integration, `hkask-keystore` 29, `hkask-mcp-research` 199+85, `hkask-inference` 85, `hkask-mcp-nostr-client` 43+40 integration, `hkask-mcp-nostr-blossom` 23+7, `hkask-mcp-server` codegen 3, the settings-UI wallet grant test, 11 security ratchets with 11 selftests, and `cargo check --workspace`.
- A separately examined narrowing of the highest-stakes claims: wallet custody is conditional on AT-3/AT-4 and the operator’s trust model; target-page and FFI dynamic effects remain unproven.

### 5.2 What this review will NOT establish

- Absence of vulnerabilities. A clean pass is absence of evidence within the executed passes, not proof of absence.
- Runtime behavior under adversarial load: no fuzzing, pentest, live-service testing, or exploit execution.
- Dependency safety (CG-2), build-system integrity beyond the named CG-10 review, or compliance with any external standard (CG-3).
- Security of upstream Zed, the OS/keychain implementation, LLM providers, relays, mints, or third-party documents/media beyond the reviewed handling code.
- Correctness of the concurrent draft's claims merely because they were repeated here; §6.5 separates checks actually run from inherited-but-rechecked and still-unverified material.
- Correctness of the 17 findings merely because they survived source review and an examiner; dynamic exploitation, parser behavior, OS/browser policy, and third-party SDK behavior can still falsify them.
- **Stated limit:** not a comprehensive security audit or certification; static exposure analysis only; no CWE identifiers are cited (the local corpus does not ship the MITRE CWE enumeration).

### 5.3 Explicit `not_checked` list (as of this document)

Dynamic exploit execution, fuzzing, fault injection, live services, and browser/PNA probes; wallet CDK fund movement and a live editor-to-child wallet round trip; upstream agent mediation of untrusted tool output; third-party SDK/CDK/parser/browser internals; the full `hkask-mcp-media` 81-tool surface in depth; every corpus/media subprocess call site; outbound-client coverage of every SDK/CDK connector; interop-harness shipping status; dependency advisories (CG-2); any external compliance mapping (CG-3); actual GitHub Actions execution of the new CI gate; and the dynamic consequences of the fixed findings (the regression tests are source/unit evidence, not exploit proof).

The P2.1–P2.9 fix passes ran the suites enumerated in §5.1 and §6.5, plus `cargo check --workspace`, the five repository checks named in §6.5, and the 11 security ratchet scripts/selftests. No application or live-service probe was run. Targeted `clippy --no-deps -- -D warnings` over the affected crates and `rustfmt --check` over the touched files passed. The 628 production-classified harness matches were not all hand-adjudicated; high-risk groups were covered and the remainder is a recorded coverage limit.

### 5.4 Where a compliance mapping would attach (not claimed)

- **NIST SP 800-218 SSDF v1.1** is present in the corpus (`corpus:zk-ref-open::fine:utf8-6e6973742d737364662d3830302d3231382e706466:448`). Its PO/PS/PW/RV practices could map to passes 1–5 and P4.
- **NIST SP 800-218A** is the better GenAI/MCP fit but was not found in the corpus queries; it needs an operator pin ruling before any mapping.
- **OWASP ASVS** could anchor verification requirements in the register; no standalone corpus document was found and no ASVS level is claimed.

### 5.5 Residual-risk acceptance criteria

Residual risk may be accepted only when:

1. every Critical/High finding is fixed with regression evidence or explicitly risk-accepted by the operator in writing;
2. every `not_checked` item in §5.3 is either checked or explicitly accepted with a written rationale and review date;
3. the operator signs the P4 review record; and
4. any accepted pin substitution (open question 5) is recorded with the edition actually used.

Silence is not acceptance.

---

## 6. Provenance

### 6.1 “State of the art” pin and reference status (as of 2026-12)

**The review is pinned as of 2026-12 to OWASP LLM Top 10 2025, MITRE ATLAS v5.1, NIST SP 800-218A, OWASP ASVS, and the OWASP Code Review Guide. Newer revisions are out of scope.** A substitution or absence is disclosed, never silently replaced.

| Reference | Status | Source |
|---|---|---|
| OWASP LLM Top 10 — 2025 | Present in corpus; document mixes 2025 and 2024 text, so a revision-specific pin is not fully verified | `corpus:zk-ref-open::fine:utf8-6f776173702d6c6c6d2d746f7031302e68746d6c:3`, `:8`, `:10`; canonical site `https://genai.owasp.org/llm-top-10/` (not fetched) |
| MITRE ATLAS v5.1 | `unverified` — v5.1 not found in corpus queries; Wikipedia article only | `corpus:zk-ref-open::fine:utf8-6d697472652d61746c61732d616476657273617269616c2d6d6c2d77696b6970656469612e68746d6c:27`; external `https://atlas.mitre.org/` (not fetched) |
| NIST SP 800-218A | `unverified` — not found in corpus queries | canonical DOI `https://doi.org/10.6028/NIST.SP.800-218A` (not fetched) |
| NIST SP 800-218 SSDF v1.1 | `verified` present in corpus | `corpus:zk-ref-open::fine:utf8-6e6973742d737364662d3830302d3231382e706466:448` |
| OWASP ASVS | `unverified` standalone — SSDF bibliography cites 4.0.3 | `corpus:zk-ref-open::fine:utf8-6e6973742d737364662d3830302d3231382e706466:421`; canonical site `https://owasp.org/www-project-application-security-verification-standard/` (not fetched) |
| OWASP Code Review Guide | `unverified` — not found in corpus queries | canonical site `https://owasp.org/www-project-code-review-guide/` (not fetched) |
| OWASP Risk Rating Methodology | `verified` fetched and read; not a corpus citation | `https://owasp.org/www-community/OWASP_Risk_Rating_Methodology` (`web_extract`, HTTP 200, 2026-12-10) |
| OWASP Cheat Sheet Series | `verified` present in corpus | `corpus:zk-ref-open::fine:utf8-6f776173702d736563726574732e68746d6c:0` |
| Shostack, *Threat Modeling* (Wiley, 2014) | `unverified` as corpus text; `verified` as the authority named by the ontology anchor | `derived:threat_modeling`; book not fetched |
| NIST SP 800-154 | `unverified` as corpus text; cited by the ontology anchor | `derived:threat_modeling`; canonical DOI `https://doi.org/10.6028/NIST.SP.800-154` (not fetched) |

No CVE numbers, advisory IDs, or corpus entity refs have been invented. “Not found” is a statement about the recorded queries, not a claim about the whole corpus.

### 6.2 Named assumptions

1. **Code composition deferred only until the fix gate.** The original request's “compose idiomatic rust code following the coding guidelines” was reinterpreted as the quality bar during the review. The operator subsequently authorized fixes; P2.1–P2.9 are implemented and tested. P2.10 remains gated. This is a named assumption, not a silent drop.
2. **Review executed; fixes gated by package.** Passes 4–5 ran in bounded form after the operator chose “continue through fixes.” The 17 findings in §3.5 are source-traced; P2.1–P2.9 are implemented, while P2.10 remains gated for operator decisions.
3. **OWASP risk rating**, not CVSS (open question 2 default), using the complete matrix in §3.1.
4. **No dependency-advisory scan** (open question 3 default); dependency risk is limited to the inventory note N-4.
5. **No compliance mapping claimed** (open question 4 default); §5.4 notes attachment points only.
6. **Path default accepted:** `kask/docs/security/security-review-plan.md`; the operator may relocate it.
7. **“Reviewed surface” = orientation-inventory coverage**, not review depth.
8. **Effort estimates are uncalibrated planning figures**, not commitments.
9. **Inventory counts are tool-derived and may drift.** `Cargo.toml` is authoritative for membership; `#[tool(` occurrence counts include test/cfg code and are not live-surface claims.
10. **Concurrent draft consolidated.** The operator authorized Curator ownership on 2026-12-10. The prior draft's correct content was retained; its traceability, rubric, provenance, and inventory gaps were corrected; independently gathered evidence was added. Other sessions' unrelated untracked files were left untouched.

### 6.3 Open questions for the operator (defaults bind if unanswered)

1. Plan only, or plan + execution in one session? Does “compose idiomatic rust code” mean writing fix code now? **Answered 2026-12-10: continue through fixes.** Passes 4–5 are complete; P2.1–P2.9 are implemented. P2.10 needs the named residual decisions.
2. Severity rubric: CVSS 3.1/4.0 or OWASP risk rating? *(Default: OWASP risk rating matrix.)*
3. Add a dependency-advisory phase (`cargo audit`/`cargo deny`)? *(Default: no; CG-2 stands.)*
4. Compliance target (SSDF / ASVS level)? *(Default: none; §5.4 attachment points only.)*
5. **New from pass 3:** for references absent from zk-ref-open (ATLAS v5.1, SP 800-218A, ASVS, Code Review Guide, Shostack), accept web-cited pins, substitute corpus-held editions for orientation only, or commission corpus ingestion?
6. **New from §1.7:** promote `attack surface` and `trust boundary` from `core:5w1h_core` to derived anchors through an operator ruling?
7. **New from SR-2026-001:** should the wallet child be trusted with the derived spend seed, or should seed use move editor-side? **Answered 2026-12-10: editor-only seed.** P2.1 implemented that choice; see §3.8.

### 6.4 What was not checked (summary)

Everything in §5.3. The P2.1–P2.9 passes ran the targeted and full crate suites listed in §5.1/§6.5; no application run, dynamic exploit, or live-service probe was performed. Targeted clippy and rustfmt checks passed. No network fetch was made for ATLAS, SP 800-218A, ASVS, the Code Review Guide, Shostack, or SP 800-154; only the OWASP Risk Rating Methodology was fetched. No file outside the in-scope crates was used as security evidence except root `Cargo.toml`, `DIVERGENCE.md` orientation, the kask docs tree, the pinned `sqlite-vec` source/SQLite headers, and the review run artifacts under `/tmp/security-review-2026-12-10/`.

### 6.5 Verification ledger — checks actually run during review and the P2.1–P2.9 fixes

| Check | Command/tool and result |
|---|---|
| Workspace membership and snapshot | Read `Cargo.toml:259-322`; `git --no-pager rev-parse HEAD` → `8369fe54065bd992f375134fa621391327a8f0a1`. Counts reconciled to 31 + 16 + 11 = 58 |
| Tool-occurrence counts | `for d in kask/mcp-servers/*/; do grep -rho '#\[tool(' "$d" --include='*.rs' \| wc -l; done` → 20, 18, 10, 29, 81, 3, 27, 4, 11, 29, 11; total 243. These are occurrences, not live-surface claims |
| Ontology anchors | `onto_anchor("threat model")` → `derived:threat_modeling`; `onto_anchor("attack surface")` → `core:5w1h_core`; `onto_anchor("trust boundary")` → `core:5w1h_core` |
| Corpus grounding | Eight `curator_federated_search` queries listed in §2.3; only `source_id == "zk-ref-open"` results retained. Entity refs cited in §2.3/§6.1 were observed in the results |
| Severity source | `web_extract` on the OWASP Risk Rating Methodology URL → HTTP 200; level bands and 3×3 matrix copied into §3.1 |
| Code locations | Targeted `rg -n` sweeps and `read_file` checks for every inventory row and for the env allowlist, SSRF resolver, contained writer, wallet approval, relay accept layer, signing pipeline, subprocess sites, storage FFI, and widget/panel surfaces |
| Probe harness | `bash kask/scripts/security-audit-probe-suite.sh --selftest` → 13/13 validated. Eighteen `--target` runs (kask/crates, kask/mcp-servers, and each of 16 GPUI/panel crates) wrote JSONL under `/tmp/security-review-2026-12-10/probes/`. Aggregate: 628 production-classified and 264 test-scoped matches; 234 probe rows across 18 runs, all version 1.0, 0 unvalidated probe rows |
| Review gates | `lisp_eval` SA-1 over 17 findings, 10 surfaces, 7 defense-layer rows → `[0,0,0,0,done]`. SA-2 over the validated probe rows → `floor_met`, 13 probes, no unbacked checked surfaces. FAL-1 → true for wallet, target-page, and sqlite-vec claims. LOG-1 → true for the stated mode/certainty set. PS-3 → `passed` (2 D, 4 P, no unrouted/unnamed oracle). PC-1 → `variety_deficit` (13 disturbance, 8 response, deficit 5) |
| Skill adjudication | `security-audit/report` measured 1 blocker, 9 should-fix, 6 nit, 1 FYI, 9 checked surfaces, 1 not checked, verdict `fail`. Separate `grill-me` examiner graded A1 Solid, A2 Solid-as-narrowed, A3 Partial, A4 Partial; corrections are in §2.4/§3.5. `patterns` refused the security-failure classification rather than force-fitting its closed set |
| Existing targeted test | `bash kask/scripts/cargo-test-nonzero.sh -p kask_bridge missing_window_and_policy_refusals_never_touch_keychain` → 1 passed, 0 failed, 428 filtered out. This confirmed the old no-window DbUnlock keychain path before that path was removed; the final P2.1 suite replaces it with `missing_window_refusal_never_touches_keychain` and editor-hosted custody tests |
| P2.1 regression suites | `bash kask/scripts/cargo-test-nonzero.sh -p hkask-mcp-wallet` → 42 passed across 8 result lines. `bash kask/scripts/cargo-test-nonzero.sh -p hkask-mcp-wallet --test proxy` → 1 passed (typed proxy, no key-material fields). `bash kask/scripts/cargo-test-nonzero.sh -p kask_bridge` → 434 passed. `bash kask/scripts/cargo-test-nonzero.sh -p hkask-wallet-core` → 24 passed. `bash kask/scripts/cargo-test-nonzero.sh -p settings_ui wallet_grants_toggle` → 1 passed |
| Workspace/checks | `cargo check --workspace` → pass after P2.9. `cargo check --workspace --all-targets` was run during P2.1 and is blocked only by the pre-existing `crates/workspace/src/notifications.rs:2279` test-only `agent_server_store` error; it was not rerun after P2.2–P2.9. `check-no-default-passphrase.sh` (642 files), `check-mcp-config-env.sh`, `check-mcp-servers.sh`, `check-mcp-registration.sh`, and `check-hkask-no-zed-deps.sh` all exited 0 in the P2.1 pass |
| P2.2–P2.8 regression suites | `cargo test -p hkask-mcp-corpus` → 307 unit + 2 integration; `cargo test -p hkask-mcp-media` → 429 unit (2 ignored) + 153 schema; `cargo test -p hkask-media-widget` → 89 (1 ignored); `cargo test -p hkask-storage` → 85 + 27 integration; `cargo test -p hkask-keystore` → 29; `cargo test -p hkask-mcp-research -p hkask-inference` → research 199 unit + 85 behavior, inference 85; `cargo test -p hkask-mcp-wallet -p hkask-mcp-corpus` → wallet 44 across unit/integration, corpus as above; `cargo test -p kask_bridge -p hkask-types -p hkask-mcp-nostr-client -p hkask-mcp-nostr-blossom` → bridge 434, types 121 + 1 doctest, Nostr client 43 + 40 integration, Blossom 23 + 7 behavior |
| Historical P2.9 ratchet/selftest runs (`b73d5ca5a5`; superseded wiring) | `bash kask/scripts/check-wallet-grant-custody.sh`, `check-wallet-destination-binding.sh`, `check-wallet-policy-coverage.sh`, `check-wallet-cap-persistence.sh`, `check-bounded-target-pages.sh`, `check-archive-expansion-budget.sh`, `check-media-input-budget.sh`, `check-video-dimension-budget.sh`, `check-passphrase-provisioning.sh`, `check-http-response-bounds.sh`, `check-build-codegen.sh` → all 11 exited 0 on the then-current tree. Each corresponding `check-*-selftest.sh` passed a valid fixture and rejected its planted/over-broad mutation. `cargo test -p hkask-mcp-server --test tool_codegen` → 3 passed. |
| Local consolidation checks (2026-12-11; uncommitted) | `bash -n` on both new scripts; `timeout 45s bash kask/scripts/check-security-boundaries.sh`; its direct selftest; `check-nostr-relay-connect-guard.sh` and `check-nostr-dependency-support.sh` plus both matching selftests (each under `timeout 45s`) all returned 0. Nine real-tree source groups and nine isolated selftest groups passed. Owned script inventory: 24 files / 725 physical lines before (including unterminated final lines), two files / 346 lines after. These are lexical/smoke checks, not a preservation experiment or runtime security proof; no Rust, network, advisory or keychain tests were run for this consolidation. |
| CI wiring | Original P2.9 wiring added eleven gates. Current wiring invokes `check-security-boundaries.sh` once and auto-discovers its selftest through the unchanged `check-*-selftest.sh` loop; Nostr gates remain separate. Actual GitHub Actions execution of the consolidation remains `not_checked`. |
| Static checks | `cargo clippy -p hkask-mcp-corpus -p hkask-mcp-media -p hkask-media-widget -p hkask-mcp-nostr-blossom -p hkask-mcp-nostr-client -p kask_bridge -p hkask-types -p hkask-keystore -p hkask-storage -p hkask-mcp-wallet -p hkask-mcp-research -p hkask-inference --tests --no-deps -- -D warnings` → pass. `rustfmt --edition 2024 --check` on every touched Rust file → pass |
| Source-tree safety | P2.1–P2.9 intentionally modified the source and tests listed in §3.8 and related docs. The concurrent Blossom refactor commit `0c9cd3d012` also carried the `nostr_wire.rs`/Blossom HTTP hunks present in the shared tree; P2.1–P2.8 were committed as `99dd75ee57`, and P2.9 as `b73d5ca5a5`. Unrelated uncommitted work (`kask/docs/research/refactor-architecture-plan-2026-12-10-d.md`, `kask/docs/reference/mcp-servers/nostr-client.md`, `.agents/skills/code-review/SKILL.md`, `kask/registry/templates/code-review/code-review-external-intake.j2`) was left untouched |

---

## Appendix A — Acceptance criteria mapping

| Criterion | Where satisfied / status |
|---|---|
| Document exists at the stated path and covers all six sections | This file; §1–§6 |
| Every in-scope crate appears with ≥1 surface or an explicit reason | §2.1: 31 core + 11 servers + 16 GPUI = 58 rows; both benchmark crates explicitly marked benchmark-only |
| Register template has ID, severity, location, falsifier, remediation sketch; pass 1–3 findings carry all fields or N/A | §3.2 and §3.4 contain the fields; §3.2 marks the historical no-findings case **not-applicable-when-no-findings**; passes 4–5 findings in §3.5 carry all fields, including reproduction and falsifier |
| Every improvement-plan item traces to ≥1 finding or named control gap | §4.1: every row cites SR-*/CO-*/CG-*; §4.3–§4.4 give the approved-fix candidates and ratchet traces |
| External references have resolvable sources; unverifiable claims labeled | §2.3 and §6.1: corpus refs or canonical URLs, with `verified`/`unverified` status; absence phrased as query-scoped |
| Document states explicitly what was not checked | §5.3 and §6.4 |
| No `.rs` file created or modified during review; fixes wait for the fix gate | The review phase wrote only Markdown. After the operator chose editor-only seed, P2.1 modified the wallet/editor source and tests listed in §3.8; the subsequent “continue through fixes” authorization added P2.2–P2.8 source and tests. P2.9 added the ratchet scripts and codegen tests. P2.10 remains gated. §6.5 records the checks and the change inventory |
