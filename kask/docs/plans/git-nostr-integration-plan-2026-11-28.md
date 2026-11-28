---
title: "Git-on-Nostr (NIP-34) Integration & Local Grasp Sidecar Plan"
audience: [architects, developers, operators, agents]
last_updated: 2026-11-28
version: "0.2.0"
status: "Approved (Amended 2026-11-28)"
domain: "Nostr / decentralized Git integration"
mds_categories: [domain, composition, trust, lifecycle]
---

# Git-on-Nostr (NIP-34) Integration & Local Grasp Sidecar Plan

> **Lifecycle status note (IS vs. OUGHT):** **Approved** for implementation by operator ruling (2026-11-28, recommendations 1–5 ratified). Every existing codebase fact below is grounded at its cited `file:line` (**IS**); every new crate, settings field, UI affordance, MCP server, and verification command is planned work (**OUGHT — not yet built or run**).

**Scope.** Integrate NIP-34 (`git-nostr.dev`) distributed Git collaboration into `zed-kask` across four connected surfaces — local Nostr relay/storage, `git-nostr` commit/remote mode, Git panel lower pane, and Nostr settings — in two sequential stages:
- **Stage 1:** Hybrid native Rust NIP-34 control plane (`hkask-git-nostr`), editor-gated signing (`kask_bridge::nostr_signing`), Private vs. Public visibility routing with hard leak prevention, `GitHostingProvider` for `nostr://`, surgical `PanelRepoFooter` connect/announce UI, and `kask.nostr.git` settings.
- **Stage 2:** Dedicated local Grasp MCP server (`hkask-mcp-nostr-grasp`) following the D109 Blossom sidecar pattern, giving users a built-in sovereign Git Smart-HTTP mirror alongside external Grasp servers, GitHub, and GitLab.

---

## 1. Operator Rulings (2026-11-28)

1. **Backing Git host selection & Stage 2 Grasp sidecar:** Backing Git object storage is user-selectable (global default in Nostr Settings, per-repository override in the Git panel): local Grasp sidecar (`hkask-mcp-nostr-grasp`), external Grasp server (`kind: 10317`), GitHub, GitLab, or custom SSH/HTTPS Git remote. Stage 2 builds `hkask-mcp-nostr-grasp` as a separate sidecar process (D109 Blossom pattern), never merged into `hkask-mcp-nostr-relay` (D105).
2. **Private and Public `git-nostr` connections:** Every connection carries an explicit visibility mode (`private` default; `public` opt-in). Private connections publish NIP-34 events strictly to local/private relays and refuse broadcast to public `seed_relays` or leakage of loopback/private URLs.
3. **Architecture & key-signing boundary (Method B):** Native Rust NIP-34 control plane (`kask/crates/hkask-git-nostr`) with all NIP-34 signing routed through `kask_bridge::nostr_signing` (NIP-49 OS keychain or NIP-46 bunker). `NOSTR_SECRET_KEY` is never injected into child `git` or MCP processes.
4. **Nostr settings schema:** Add public-only `kask.nostr.git` (Stage 1) and `kask.nostr.grasp` (Stage 2), updating the pinned guard test `nostr_section_has_exactly_its_four_public_fields` (`crates/settings_content/src/settings_content.rs:2542`).
5. **Derived ontology rulings:** Record `repository_identity` (NIP-34 addressable identity & signaling) and `repository_object_store` (backing Git packfile host) in `kask/crates/hkask-bridge-ontology/src/derived.rs` during Stage 1 Wave 1.

---

## 2. Ground-Truth Baseline (IS)

### 2.1 External Protocol (`git-nostr.dev` / NIP-34)
- **Source:** `https://git-nostr.dev/` (`github.com/purpleKarrot/git-nostr`, Go, ISC license) and `https://github.com/nostr-protocol/nips/blob/master/34.md`.
- **Separation of concerns:** Git hosts (or Grasp servers) store Git objects/packfiles. Signed Nostr events carry repository identity, ref state, patches, and pull requests:
  - `kind: 30617` — Repository Announcement (`d`, `name`, `description`, `web`, `clone`, `relays`, `r` EUC, `maintainers`, `u` fork parent, `t`).
  - `kind: 30618` — Repository State (`d`, `refs/heads/*`, `refs/tags/*`, `HEAD`).
  - `kind: 1617` — Patch (`git format-patch` body, recommended `< 60 KB`).
  - `kind: 1618` / `1619` — Pull Request / PR Update (`a`, `c`, `clone`, `subject`, `merge-base`).
  - `kind: 1621` / `1630–1633` — Issues and Status events.
  - `kind: 10317` — User Grasp Server list (`g` tags).
- **URL format:** `nostr://<naddr>`, `nostr://<npub|nip05>/<identifier>`, or `nostr://<npub|nip05>/<relay-hint>/<identifier>`.
- **Blossom not required:** Neither `git-nostr.dev` nor NIP-34 uses Blossom (`BUD-01/02`) for Git objects.
- **Privacy reality:** NIP-34 defines no standard encrypted-event wrapper; interoperability requires visibility-scoped relay/host routing rather than proprietary event encryption.

### 2.2 Live `zed-kask` Codebase Anchors

| Surface | Verified `file:line` | Live Behavior |
| --- | --- | --- |
| Local Nostr relay (D105) | `kask/mcp-servers/hkask-mcp-nostr-relay/src/admission.rs:25-30`, `:101-109`; `server.rs:34-51`; `sync.rs:21-26` | Loopback `127.0.0.1:<port>`, unencrypted LMDB, pull-only sync (`MAX_EVENTS_PER_SYNC = 5,000`). Already admits all NIP-34 kinds from allowlisted authors (only DM kinds `[4, 13, 14, 1059]` are rejected). `SUPPORTED_NIPS = [1, 9, 11, 62]`. |
| Blossom sidecar (D109) | `kask/mcp-servers/hkask-mcp-nostr-blossom/src/http.rs:901-919`; `storage.rs:74`; `config.rs:22-35` | Reference sidecar pattern: separate process, loopback bind, `AnnouncementGuard` (`listener.json`), disk quota, optional `public_base_url`, zero credentials, read-only MCP status/list/log tools. |
| Editor Nostr signer (D106) | `kask/crates/kask_bridge/src/nostr_signing.rs:34-78` | Closed `NostrSignOperation` enum; approval prompt precedes keychain read; MCP children never receive `nsec`/`ncryptsec`. |
| Nostr settings (D9/D105/D106/D109) | `crates/settings_content/src/settings_content.rs:1753-1887`, `:2542-2554`; `crates/settings_ui/src/pages/kask_page/nostr.rs:461-606` | Public fields only; `DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS` (`:2309-2316`) disables Nostr servers on private agent threads (D100). |
| Git panel lower pane | `crates/git_ui/src/git_panel.rs:7316-7535`, `:7640-7741`, `:9971-10093`, `:10301-10460`; `crates/git_ui/src/git_ui.rs:944-1199`, `:1412-1495` | `PanelRepoFooter` renders repo switcher, branch picker, and generic Fetch/Push/Pull/Publish split button; commit editor and previous-commit bar sit below. No GitHub selector exists. |
| Git hosting providers & URLs | `crates/git/src/hosting_provider.rs:79-140`; `crates/git/src/remote.rs:19-31`; `crates/git_hosting_providers/src/git_hosting_providers.rs:18-59`; `providers/tangled.rs:37-106` | `RemoteUrl::from_str` already parses `nostr://` via `url::Url::parse`. `GitHostingProvider` maps remote URLs to permalinks and PR URLs. |
| Divergence invariant (§13.1) | `DIVERGENCE.md:55` (D37), `:191-196` | `kask/` crates never depend on Zed crates (`kask_bridge` is the sole bidirectional seam). |

---

## 3. Architectural Design & Invariants (OUGHT)

### 3.1 Private vs. Public Connection Contract
Every `git-nostr` repository connection is explicitly typed as `ConnectionVisibility::Private` (default) or `ConnectionVisibility::Public`:
- **Private connection:**
  - NIP-34 events (`30617`, `30618`, `1617–1619`) target **only** the local loopback relay and/or `kask.nostr.git.private_relays`.
  - **Hard leak gate** (enforced both in `hkask-git-nostr` planning and in `kask_bridge::nostr_signing::admit_*`): refuses any target relay listed in public `seed_relays`/`public_relays` when visibility is `Private`, and refuses any loopback (`127.0.0.1`/`localhost`) or RFC1918 clone URL when visibility is `Public`.
  - Backing Git remote may be local Grasp, private Tailscale/SSH bare repo, or private GitHub/GitLab repo.
  - **Disclosed limit:** Local relay LMDB is unencrypted on disk (D105); `Private` protects against public Nostr/internet disclosure, not same-user local OS processes.
- **Public connection:**
  - NIP-34 events publish to `kask.nostr.git.public_relays` (plus local archive).
  - Backing Git clone URLs must pass public-URL validation (external Grasp, public GitHub/GitLab, or local Grasp with `public_base_url`).
  - Switching a repository from `Private` → `Public` always triggers an explicit native approval prompt (never bypassed by `autopublish`).

### 3.2 Deep Module Specification: `kask/crates/hkask-git-nostr`
Verified via `deep-module` gates (`DM-1: ["EXTRACT", "guardrail"]`, `DM-2: true`):
- **Location:** `kask/crates/hkask-git-nostr/` (pure Rust, zero Zed crate dependencies per §13.1, zero Python).
- **Public surface (≤ 5 functions, 1 unified error enum `GitNostrError`, 1 validated config struct `GitNostrConfig`):**
  1. `parse_nostr_remote(url: &str) -> Result<NostrRemoteRef, GitNostrError>`
  2. `build_repo_announcement(spec: RepoAnnouncementInput, cfg: &GitNostrConfig) -> Result<UnsignedNip34Event, GitNostrError>`
  3. `build_repo_state(spec: RepoStateInput, cfg: &GitNostrConfig) -> Result<UnsignedNip34Event, GitNostrError>`
  4. `build_contribution(spec: ContributionInput, cfg: &GitNostrConfig) -> Result<UnsignedNip34Event, GitNostrError>` (covers `1617` patch, `1618` PR, `1619` PR update)
  5. `parse_nip34_event(raw: &NostrEvent) -> Result<Nip34Record, GitNostrError>`
- **Encapsulated invariants:** RFC 3986 percent-encoding of `<relay-hint>`/`<identifier>`, `60 KB` patch guidance enforcement, Private-vs-Public relay/URL leak gate, and backing-host URL normalization.

### 3.3 GPUI Lower-Pane Layout Budget (`PanelRepoFooter`)
Verified via `kask-seam-audit` `KSA-1` gate (`lisp_eval`):
- **Measured budget (320px dock, probed at 300px and +30% label width):** `container_available_width = 304px`, `sum_min_widths = 116px`, `text_column_residual = 188px` (≥ `160px`), `action_count = 2` (≤ `5`), `fitts_violations = []`, `probe_narrow_300 = []`, `probe_labels_plus_30pct = []`.
- **UI element:** A single `32px` `flex_shrink_0()` Nostr status/connect trigger beside `render_remote_button` in `PanelRepoFooter`, opening a `PopoverMenu` (`ContextMenu`):
  - *Connect `nostr://` Repository…* (Private or Public; select backing host)
  - *Announce Repository (NIP-34 `30617`)*
  - *Publish Branch/Tag State (`30618`)*
  - *Send Patch (`1617`) / Open Pull Request (`1618`)*
  - *Connection Visibility: Private / Public* (with explicit confirmation on Private → Public)

### 3.4 Values & Co-Researcher Grounding
- ***Magnifica Humanitas* (V1–V8):** V1/V8 (user owns cryptographic identity and portable repo address across hosts); V2 (explicit IS/OUGHT and disclosed loopback LMDB limit); V3/V4 (human approves every high-consequence signature and Private→Public transition; zero keys in child processes); V6/V7 (readable, composable sidecar architecture instead of a monolithic forge).
- **Co-Research Environment standing test:** Deepens the human's seat at the bench — the operator chooses visibility, backing mirror, and every public publication rather than handing keys to opaque background automation.

---

## 4. Stage 1 Implementation Plan — Core `git-nostr` Mode

**Deterministic DAG receipt (`unfold_plan`):** `valid: true`, `errors: []`, 5 waves, critical path `S1-1-ontology-and-relay → S1-3-hkask-git-nostr-core → S1-4-editor-nip34-signing → S1-6-git-panel-ui → S1-7-stage1-verify-docs`.

```mermaid
graph TD
    S1_1[S1-1: Ontology & Relay NIP-34] --> S1_3[S1-3: hkask-git-nostr Core]
    S1_2[S1-2: kask.nostr.git Settings] --> S1_3
    S1_3 --> S1_4[S1-4: Editor NIP-34 Signing]
    S1_3 --> S1_5[S1-5: NostrGit Hosting Provider]
    S1_4 --> S1_6[S1-6: GitPanel Lower-Pane UI]
    S1_5 --> S1_6
    S1_6 --> S1_7[S1-7: Stage 1 Verify & Docs]
    S1_1 --> S1_7
    S1_2 --> S1_7
```

| Wave | Task ID | Target Files | Deliverables | Proposed Verification Oracles *(not yet run)* |
| --- | --- | --- | --- | --- |
| **1** | `S1-1-ontology-and-relay` | `kask/crates/hkask-bridge-ontology/src/derived.rs`, `kask/mcp-servers/hkask-mcp-nostr-relay/src/{server.rs,admission.rs}` | Add derived entries `repository_identity` & `repository_object_store`. Verify `MAX_CONTENT_CHARS` accommodates 60 KB NIP-34 patches (or document exact cap), advertise NIP `34` in `SUPPORTED_NIPS`, and add admission tests for kinds `30617`, `30618`, `1617–1619`, `10317` while pinning DM rejection. | `cargo test -p hkask-bridge-ontology` & `cargo test -p hkask-mcp-nostr-relay` |
| **1** | `S1-2-nostr-git-settings` | `crates/settings_content/src/settings_content.rs`, `kask/crates/kask_bridge/src/settings.rs`, `crates/settings_ui/src/pages/kask_page/nostr.rs` | Add public-only `KaskNostrGitSettingsContent` (`default_visibility`, `default_backing_host`, `public_relays`, `private_relays`, `grasp_servers`, `announce_state_on_push`), update pinned schema test per operator ruling, and render the "Git on Nostr" section on Settings → Kask → Nostr. | `cargo test -p settings_content nostr_` & `cargo check -p settings_ui` |
| **2** | `S1-3-hkask-git-nostr-core` | `kask/crates/hkask-git-nostr/` (new), root `Cargo.toml` | Implement deep module (≤ 5 public fns, `GitNostrError`, `GitNostrConfig`): NIP-34 URL parser, event builders/parsers (`30617`, `30618`, `1617–1619`, `10317`), and Private-vs-Public relay/URL leak gate. | `cargo test -p hkask-git-nostr` & `bash kask/scripts/check-hkask-no-zed-deps.sh` |
| **3** | `S1-4-editor-nip34-signing` | `kask/crates/hkask-ipc-wire/src/nostr_wire.rs`, `kask/crates/kask_bridge/src/nostr_signing.rs`, `kask/crates/hkask-nostr-signer/src/sign.rs` | Add `RepoAnnouncement`, `RepoState`, `GitPatch`, `GitPullRequest` arms to `NostrSignOperation`. Enforce Private-vs-Public leak gate in `admit_*` and mandatory approval prompt for `30617` and `Private→Public` transitions (never bypassed by `autopublish`). | `cargo test -p hkask-nostr-signer` & `cargo test -p kask_bridge nostr_signing` |
| **3** | `S1-5-hosting-provider` | `crates/git_hosting_providers/src/providers/nostr.rs` (new), `providers.rs`, `git_hosting_providers.rs` | Implement `NostrGit` (`GitHostingProvider`) parsing `nostr://` remotes and resolving commit/file permalinks from cached `30617` `web` tags (with graceful fallback when offline/private). | `cargo test -p git_hosting_providers` |
| **4** | `S1-6-git-panel-ui` | `crates/git_ui/src/git_panel.rs`, `crates/git_ui/src/git_ui.rs` | Add compact `32px` Nostr remote trigger + `PopoverMenu` to `PanelRepoFooter` (Connect `nostr://` with Private/Public + backing-host picker, Announce, Publish State, Send Patch/PR) and update `GitCloneModal` hint text. Enforce `KSA-1`/`KSA-4` layout bounds. | `cargo check -p git_ui`, `cargo test -p git_ui`, live `KSA-4` layout review |
| **5** | `S1-7-stage1-verify-docs` | `DIVERGENCE.md`, `kask/docs/reference/kask-settings.md`, `kask/docs/reference/mcp-servers/nostr-relay.md` | Register the new D-seam in `DIVERGENCE.md`, document `kask.nostr.git` and NIP-34 relay behavior, and run scoped clippy + invariant checks. | `./script/clippy -p hkask-git-nostr -p hkask-mcp-nostr-relay -p kask_bridge -p git_hosting_providers -p git_ui` |

---

## 5. Stage 2 Implementation Plan — Built-in Grasp MCP Server (`hkask-mcp-nostr-grasp`)

Starts only after Stage 1 (`S1-7-stage1-verify-docs`) is verified green. Follows the D109 Blossom sidecar architecture (`hkask-mcp-nostr-blossom`).

**Deterministic DAG receipt (`unfold_plan`):** `valid: true`, `errors: []`, 4 waves, critical path `S2-1-grasp-settings-wire → S2-2-hkask-mcp-nostr-grasp → S2-3-grasp-panel-and-client → S2-4-stage2-verify-docs`.

```mermaid
graph TD
    S2_1[S2-1: kask.nostr.grasp Settings & Wire] --> S2_2[S2-2: hkask-mcp-nostr-grasp Sidecar]
    S2_2 --> S2_3[S2-3: Panel, Git Mode & Client Wiring]
    S2_3 --> S2_4[S2-4: Stage 2 Verify, D-Seam & Docs]
```

| Wave | Task ID | Target Files | Deliverables | Proposed Verification Oracles *(not yet run)* |
| --- | --- | --- | --- | --- |
| **1** | `S2-1-grasp-settings-wire` | `crates/settings_content/src/settings_content.rs`, `kask/crates/hkask-ipc-wire/src/nostr_wire.rs`, `kask/crates/kask_bridge/src/{settings.rs,mcp_env.rs,mcp_servers/catalog.rs}`, `crates/settings_ui/src/pages/kask_page/nostr.rs` | Add `KaskNostrGraspSettingsContent` (`port`, `max_bytes`, `public_base_url`), `NOSTR_GRASP_SERVER` + `GRASP_TOOL_NAMES` wire constants, `DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS` entry (D100), and Settings → Kask → Nostr UI rows. Zero credentials in child env (`credentials: &[]`). | `cargo test -p settings_content nostr_` & `cargo test -p kask_bridge mcp_servers` |
| **2** | `S2-2-hkask-mcp-nostr-grasp` | `kask/mcp-servers/hkask-mcp-nostr-grasp/` (new), `kask/crates/kask_bridge/src/mcp_servers/{catalog.rs,tests.rs}`, `crates/settings_content/src/settings_content.rs`, root `Cargo.toml`, `kask/scripts/build/mcp-servers.txt` | Build dedicated loopback Grasp sidecar (D109 Blossom parity): bare repo storage under `{data_dir}/mcp/nostr-grasp/repos/<npub>/<repo>.git`, Git Smart-HTTP (`git-upload-pack` / `git-receive-pack`) with **two-tier push auth** (loopback pushes permitted for allowlisted `<npub>` paths with disclosed `ACCESS_LIMITS`; public-host `git-receive-pack` refused unless a matching signed `30617`/`30618` exists in the local relay archive; `git-upload-pack` refuses private-marked repos on `public_host`), `Host` header + `Origin` refusal, disk quota (`max_bytes`), `AnnouncementGuard` (`mcp/nostr-grasp/listener.json`), zero credentials (`credentials: &[]`), and 3 read-only MCP tools (`nostr_grasp_status`, `nostr_grasp_list`, `nostr_grasp_log`). Register in `BUILT_IN_MCP_SERVERS`, `DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS`, `mcp-servers.txt`, pass `HKASK_NOSTR_GRASP_PUBLIC_URL` to `nostr-client`, and add all 4 Blossom-parity pins in `mcp_servers/tests.rs`. | `cargo test -p hkask-mcp-nostr-grasp`, `cargo test -p kask_bridge --lib mcp_servers`, `bash kask/scripts/check-mcp-registration.sh` |
| **3** | `S2-3-grasp-panel-and-client` | `kask/crates/hkask-ipc-wire/src/inference_ipc.rs`, `kask/crates/kask_bridge/src/inference_ipc_server.rs`, `kask/mcp-servers/hkask-mcp-nostr-client/`, `kask/crates/hkask-git-nostr/src/{url_parse.rs,nip34.rs}`, `crates/git_ui/src/nostr_remote_ui.rs`, `crates/nostr_panel/src/{nostr_panel.rs,nostr_event_model.rs,nostr_relay_view.rs}` | Close end-to-end NIP-34 signing loop: wire `InferenceMethod::SignNostrGitNip34` in `inference_ipc_server.rs` (eliminating `dead_code` warning on `NostrSignOperation::Nip34Git`), add `nostr_publish_git_announcement` (`30617`) & `nostr_publish_git_state` (`30618`) on `nostr-client`. Tighten `hkask-git-nostr` NIP-19 `naddr` TLV decoding (`kind == 30617`) and omit ephemeral `127.0.0.1` ports from signed Private `relays` tags. Upgrade `PanelRepoFooter` (`nostr_remote_ui.rs`) to per-repo `.git/config` visibility (`kask.nostr.*`), remove unconfirmed global visibility flip, wire Announce/Publish State + Local Grasp discovery. Add `GRASP_TOOL_NAMES` + `GraspStatusSummary` to `nostr_panel` (D2/D108 parity). | `cargo test -p hkask-git-nostr`, `cargo test -p hkask-mcp-nostr-client`, `cargo test -p git_ui --lib nostr_remote_ui`, `cargo test -p nostr_panel` |
| **4** | `S2-4-stage2-verify-docs` | `DIVERGENCE.md`, `kask/docs/reference/mcp-servers/nostr-grasp.md` (new), `kask/docs/reference/mcp-servers/README.md`, `kask/docs/reference/kask-settings.md` | Register Stage 2 D-seam, add MCP server reference doc, and run full scoped clippy + build-profile/registration invariant checks. | `./script/clippy -p hkask-mcp-nostr-grasp -p kask_bridge -p git_ui -p nostr_panel` & `bash kask/scripts/check-hkask-no-zed-deps.sh` |

---

## 6. Risk Register & Falsifiers

- **R1 — Local Grasp reachability behind NAT:** A loopback Grasp server cannot be cloned by external peers without a reverse proxy/Tailscale Funnel (`public_base_url`) or an external mirror. *Mitigation:* `PanelRepoFooter` clearly distinguishes Local-only (`Private`) vs. Public-URL-backed (`Public`) connections and lets users attach multiple `clone` mirrors to one `30617` announcement.
- **R2 — Upstream `git_ui` merge churn:** Heavy edits to `crates/git_ui/src/git_panel.rs` increase upstream Zed rebase friction. *Mitigation:* All NIP-34 parsing, visibility gating, and signing live under `kask/crates/hkask-git-nostr` and `kask_bridge`; `git_panel.rs` carries only a thin popover hook in `PanelRepoFooter`.
- **R3 — Accidental Private → Public leakage:** A misrouted event or loopback URL broadcast to public `seed_relays` cannot be retracted reliably. *Mitigation:* Dual-layer leak gate (in `hkask-git-nostr` and `kask_bridge::nostr_signing::admit_*`) plus mandatory native approval prompt on any `Private → Public` transition.
