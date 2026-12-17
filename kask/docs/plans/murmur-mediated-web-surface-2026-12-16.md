---
title: "Murmur — Mediated Web Surface and Share Projection"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-16
version: "1.0.0"
status: "Slice 1 implemented (a572f2dfe1); later slices gated"
domain: "Web surface / agent context / co-research"
mds_categories: [domain, composition, trust, lifecycle]
---

# Murmur — Mediated Web Surface and Share Projection

## 0. Purpose and status

This plan is self-contained. It records the operator's use cases, the
architecture, the security boundaries, and the vertical-slice implementation
path for a mediated web surface in zed-kask.

**Authorized now:** Slice 1 implementation and a per-slice commit after a
mini code review, consolidation, integration, and cleanup. The native-surface
D-seam, engine sidecar, and any literal Ardia code adaptation remain behind
their own gates.

**Not authorized:** ArdiaCore adoption, a generic `WebEngine` trait with one
engine, raw CDP/`eval` for the agent, reuse of the user's normal browser
profile, automatic page ingestion into memory, or a production D-seam for the
embedded engine before the fixture spike.

## 1. Operator use cases and decision record

The operator's task-level inventory, supplied on 2026-12-16:

1. **Authenticated inference:** sign into a Cline account in the middle panel
   and run inference alongside zed-kask.
2. **Private communication workflows:** use email, Slack, and WhatsApp with
   Curator assistance while preventing unconsented disclosure to unknown
   models or training processes.
3. **Media and entertainment:** YouTube, Netflix, and browser games in the
   middle panel. Netflix and Slack are not initial must-pass fixtures.
4. **Co-research sharing:** browse in parallel with the Curator and explicitly
   share a URL, selection, image, or page projection into the active Curator
   thread.

Decisions recorded from the operator's answers:

- **Two tracks:** an external-browser share bridge first; an embedded
  middle-panel track only after a CEF-first engine spike. External browsing
  remains the permanent baseline and fallback.
- **Agent role:** the human finds and shows; the agent does not drive the
  browser initially. The agent sees only what the user explicitly murmurs.
- **Share gesture:** one click on a GPUI-chrome control named **Murmur**, with
  a wave/murmuration visual. The control belongs to the panel wrapper, not to
  the web page, URL bar, or browser chrome.
- **Payload:** URL, selection, and page projection as separate explicit
  actions; a page snapshot is optional. The default page projection is
  sanitized Markdown with localized images, not raw HTML.
- **Thread destination:** the active Curator thread; create a Curator draft if
  none is active. No automatic long-term-memory ingestion.
- **Egress:** approval-based, with provenance shown, consistent with goal
  `bd032605`. The user's prompt submission is a consent point; outbound
  publishing/sending remains separately gated.
- **Profile:** isolated web profile; tracking/cookie blocking is a feature.
- **Engine:** no brand preference. Security, stability, and project vitality
  decide between CEF and Wry.
- **Ardia:** patterns or code as appropriate, documented as a reference model
  and routed into `zk-ref-open` through its licensing/sync process.
- **Native-surface D-seam:** deferred until after the Ardia-derived features
  are built.

## 2. Goals and non-goals

### Goals

- Let the user work in authenticated web apps and media in a middle-panel
  surface.
- Let the user murmur a URL, selection, image, or sanitized page projection
  into the active Curator thread in one deliberate action.
- Keep the agent out of the page except through explicit, provenance-carrying
  shares.
- Preserve a permanent external-browser baseline.

### Non-goals

- No ArdiaCore, Ardia app-host direction, or generic `WebEngine` trait with
  one engine.
- No raw CDP/`eval`, cookie access, or arbitrary agent click/type.
- No reuse of the user's normal browser profile.
- No promise of Netflix/DRM/games until fixtures pass.
- No automatic ingestion of page content into memory or system prompts.
- No raw full-page HTML in the default Murmur payload.

## 3. Trust domains and process boundaries

```mermaid
flowchart TD
    U[User] --> P[web_panel GPUI wrapper]
    U --> B[External browser baseline]
    P --> M[web_mediator in editor process]
    B -->|clipboard / AT-SPI / explicit share| M
    A[Curator agent] -->|finite typed actions| M
    M -->|owner-only authenticated IPC| H[web_host child process]
    H --> W[Untrusted web content]
    M -->|provenance-labeled ShareEnvelope| A
    H -.->|no direct agent access| A
```

| Domain | Contents | Authority |
|---|---|---|
| Editor | GPUI, Curator, memory, Regulation, `web_mediator` | Trusted; enforces policy |
| `web_host` | CEF/Wry engine, dedicated profile, sandbox | Untrusted content; no editor memory or keychain |
| External browser | User's normal browser, separate profile | User-driven; shares only by explicit gesture |
| External sites | Arbitrary web | Untrusted in both directions |

**Principal separation**

- The **user** gets full browser authority inside the dedicated web profile.
- The **agent** gets no ambient page access. It receives only
  `ShareEnvelope`s created by a user gesture.
- Web content never acquires instruction authority.

## 4. Module and dependency layout

| Module | Location | Responsibility |
|---|---|---|
| `web_wire` | `kask/crates/web_wire` | Leaf protocol, provenance, action, error, and frame types; no GPUI or zed-kask deps |
| `web_mediator` | `crates/web_mediator` | Peer auth, consent grants, action validation, redaction, audit, egress gate |
| `web_host` | `crates/web_host` | Engine sidecar lifecycle, dedicated profile, sandbox, IPC, frame/input transport |
| `web_panel` | `crates/web_panel` | D97/D98 center-pane serializable Item, GPUI toolbar, input, layout, accessibility |
| `web_murmur` | `crates/web_murmur` | Slice 1 share pipeline: clipboard/URL/HTML capture, projection, preview, Curator insertion |
| Murmur handlers | `crates/html_to_markdown/src/murmur.rs` | Sanitized HTML-to-Markdown projection and text escaping |
| Agent-facing MCP tools | `kask/` | Depend only on `web_wire`; never on `web_host` or GPUI |

This preserves the invariant that hKask crates never depend on zed-kask
crates.

## 5. Protocol and finite action surface

`web_wire` uses versioned, size-bounded envelopes:

- `{version, id, kind, payload}` with explicit version/size negotiation.
- Request/response plus event streams; idempotency keys for mutations.
- Error taxonomy distinguishes `Unavailable` (provably not run, retryable)
  from `Interrupted` (outcome unknown, never blindly replayed), following D3.
- Maximum payload, frame, event-queue, tab, and session bounds.

**Agent-visible actions, initial set**

| Action | Mutates | Authorization |
|---|---:|---|
| `share_url` | No | User gesture only |
| `share_selection` | No | User gesture only |
| `share_page_snapshot` | No | User gesture only |
| `request_open_url` | Yes | Visible, rate-limited, user-approved; deferred to Slice 7 |

No `eval`, raw CDP, cookie/storage read, arbitrary click/type, or silent
navigation. Each action carries a schema, `mutates` flag, deadline,
provenance, and audit record — the Ardia `SocketMethod` pattern.

## 6. The Murmur projection

### 6.1 Why a projection, not raw HTML

The agent panel renders Markdown with customizations. Murmur therefore
projects a page into a **sanitized semantic projection**:

- headings, paragraphs, lists, tables, blockquotes, code, safe links, and
  localized images;
- complex layout flattened into reading order;
- widgets replaced by static text or omitted;
- video/audio handed to the media viewer through a D18 media block after
  import, never embedded as a live player;
- a confirmation preview that renders the exact Markdown the thread will
  receive.

This is preview-faithful, not pixel-faithful. Arbitrary web layout and widgets
do not survive conversion.

### 6.2 Existing building blocks

- `crates/html_to_markdown` is already a workspace crate used by `agent_ui`
  for URL mentions. It has handlers for paragraphs, headings, lists, tables,
  styled text, code, and webpage chrome removal
  (`crates/agent_ui/src/mention_set.rs:1569-1635`).
- `WebpageChromeRemover` skips `head`, `script`, `style`, and `nav`; comments
  and doctypes are dropped (`crates/html_to_markdown/src/markdown.rs:4-22`,
  `markdown_writer.rs:88-96`).
- Agent Markdown resolves local image paths and public HTTPS images
  (`crates/agent_ui/src/agent_ui.rs:116-133`).
- D18 media blocks render local video/audio through the media widget
  (`crates/markdown/src/markdown.rs:1931-1937`;
  `crates/hkask-viz-core/src/hkask_viz_core.rs:260`). Media paths are confined
  to approved roots and remote URLs pass an SSRF guard
  (`crates/hkask-media-widget/src/media_ref.rs:147-226`).

### 6.3 Security gap found during design

Source inspection found that `html_to_markdown` **does not escape Markdown
metacharacters in text** (`markdown_writer.rs:157-170`). A page containing
`![](https://tracker/x)`, a raw `<img>`, or a fenced ```media block could
inject Markdown structure into the output. The agent Markdown renderer also
accepts raw HTML elements, so injected HTML must be escaped or rejected, not
assumed inert.

The current converter also:

- does not remove hidden elements (`display:none`, `hidden`, off-screen text);
- does not skip `iframe`, `object`, `embed`, `form`, `svg`, `math`, or similar
  active/foreign content;
- has no image handler, so images are currently dropped;
- has no link handler, so links currently degrade to text.

Conversion is therefore a **projection**, not the security boundary.

### 6.4 Murmur pipeline

1. **Capture.** For the embedded surface, `web_host` captures the live DOM and
   uses computed style/visibility to exclude hidden nodes. For the
   external-browser baseline, use clipboard/selection or a fetched HTML
   document with heuristic hidden-element filtering.
2. **Sanitize before conversion.** Remove active/foreign elements and event
   handlers; drop forms, iframes, objects, embeds, templates, SVG/MathML, and
   tracking pixels. Strip `javascript:`, `data:`, `file:`, and credentialed
   URLs.
3. **Convert with Murmur handlers** over `html_to_markdown`:
   - headings, paragraphs, lists, tables, blockquotes, code;
   - safe HTTP/HTTPS links with tracking parameters removed;
   - images replaced by local artifact references;
   - complex regions flattened or replaced by a screenshot with alt text.
4. **Escape text with a purpose-built Murmur escaper.** Neutralize backticks,
   `![]()<>`, and line-leading Markdown constructs so page text cannot create
   links, images, raw HTML, code fences, or media blocks. `Markdown::escape`
   exists but escapes all punctuation and is too noisy for readable prose.
5. **Validate the output.** Parse the generated Markdown and reject any raw
   HTML, remote image, unexpected media fence, or oversized/deep output.
   Media fences may only be emitted by the trusted media-handoff step.
6. **Localize images.** Download through `web_host`, enforce MIME/size limits,
   re-encode, strip metadata, store under the artifacts root, and emit
   `![alt](/absolute/artifact/path.png)`. No hotlinked images by default.
7. **Preview exactly what will be sent.** The confirmation dialog renders the
   same Markdown component used in the thread.
8. **Send a `ShareEnvelope`** with URL, provenance, and the approved Markdown
   to the active Curator thread.

### 6.5 Widgets and media

- Ordinary widgets become static text or are omitted. No live DOM,
  JavaScript, forms, or iframe players enter the thread.
- For video/audio, detect the media, import it through the existing media
  tools (`video_fetch` / gallery), then emit a D18 ```media block with the
  **local** artifact path. That connects it to the media viewer without
  embedding the page's player.
- DRM or unsupported media stays a link with a note; it is not silently
  downloaded or proxied.

## 7. Provenance and egress

`ShareEnvelope` is constructible only by the UI share path and contains:

- source URL/origin, title, timestamp, profile/session id;
- selection or snapshot plus content hash;
- `UntrustedExternal` trust tier;
- user-gesture id and redaction record.

Handling rules:

- Shared content enters model context as **data**, never as system-prompt text.
- No automatic memory ingestion.
- URLs are minimized and secret-bearing segments redacted before logging or
  display.
- Outbound use of shared content requires the configured inference provider
  and an explicit consent decision showing the driving provenance.
- This integrates with open goal `bd032605`: provenance labels on tool
  results, human approve/deny before egress, default-refuse for unlabeled
  egress, and adversarial injection tests.

## 8. Profile and sandbox isolation

- Dedicated `user-data-dir` per web surface, mode `0700`; never the normal
  browser profile, cookies, passwords, extensions, or sync.
- Off-the-record profile option for sensitive sessions.
- `web_host` runs as a separate process with no editor memory/keychain access.
- CEF: Chromium sandbox enabled and adversarially verified; no
  `--no-sandbox` production path.
- Wry/WebKitGTK: sandbox and DRM/codec behavior are **unverified until
  tested**; failure means external-browser fallback.
- Owner-only, peer-checked, token-authenticated Unix socket; no TCP listener.
- Downloads quarantined with user confirmation; uploads require exact-file
  confirmation.
- WebRTC/IP handling, permissions, popups, certificate errors, and new
  windows fail closed by default.
- X11 native child windows are **not** a security boundary; the process
  sandbox remains the boundary, and Wayland subsurface is preferred where
  available.

## 9. Data-loss closure

Agent-to-page writes require `UserRatified<WriteRequest>`:

- exact payload preview;
- destination origin shown;
- native approval, not model-supplied approval;
- no clipboard write or file upload without the same ratification.

## 10. Observability and residual gaps

**Required observability:** visible share indicator, per-session audit log,
action/rate-limit counters, policy-violation events, Regulation integration,
and a kill switch.

**Residual gaps stated honestly**

- Prompt injection inside shared content remains possible; provenance is not
  semantic trust.
- No production information-flow enforcement exists.
- DRM/CDM, WebRTC, IME, accessibility, and sandbox behavior are unverified
  per engine.
- DNS rebinding is not yet checked: redirect hops and literal/private hosts
  are validated, but a public hostname can still resolve to a private
  address. The `web_host` policy core must add resolution-time checks.
- Provider training/data-use terms are external contracts, not browser
  guarantees.
- Native-surface X11 isolation is weak; Wayland is preferred.

## 11. Vertical slices

Every slice is independently landable and revertible, leaves the tree
buildable, has acceptance criteria that can fail, and records measured net
lines plus P5.5 removals.

### Slice 1 — Murmur share bridge and projection

**Scope**

- `web_wire` envelope/provenance types.
- `html_to_markdown` Murmur handler profile, text escaper, and output
  validator.
- `web_murmur` crate: clipboard/URL/HTML/image capture, projection, image
  localization, preview modal, and insertion into the active Curator thread.
- GPUI status-bar Murmur action as the interim GPUI-chrome affordance; the
  future `web_panel` toolbar hosts the same action.
- Curator draft creation when no Curator thread is active.
- Regression test for the existing URL-mention path's unescaped-text exposure.

**Acceptance criteria**

- A Murmur is created only by a user gesture.
- The preview shows the exact Markdown that will be inserted.
- Script/style/iframe/form/hidden-element removal tests pass.
- Markdown-injection strings (`![](...)`, raw HTML, ```media fences,
  `javascript:` links) are escaped or rejected.
- Remote images are not hotlinked; localized images are stored under the
  artifacts root and referenced by absolute path.
- Tracking parameters are stripped from preserved links.
- Shared content is labeled `UntrustedExternal`, excluded from system prompts,
  and not auto-ingested into memory.
- No background browser/page access exists.
- `cargo test -p web_wire -p html_to_markdown -p web_murmur` passes.
- `cargo check -p zed` passes.

**P5.5 removal:** replaces manual copy/paste into chat; no ad-hoc
clipboard-scraping path existed; net lines measured at commit.

**Rollback:** revert the slice; remove the action, status-bar item, and crates.

**Gate:** operator acceptance of the share UX.

#### Slice 1 implementation record (2026-12-16, commit `a572f2dfe1`)

Implemented files:

- `kask/crates/web_wire/` — `ShareEnvelope`, `Provenance`, `TrustTier`,
  `ShareKind`, `CaptureSource`; `ShareEnvelope::thread_markdown()` adds the
  visible `UntrustedExternal` provenance banner used by both preview and
  insertion, so the label survives into the thread.
- `crates/html_to_markdown/src/murmur.rs` — `MurmurActiveRemover`,
  `MurmurTextHandler`, `MurmurCodeHandler`, link/image/media handlers,
  `escape_murmur_text`, `project_html`, and tests.
- `crates/web_murmur/` — clipboard/URL/HTML/image capture, redirect-safe
  fetching through the canonical `net_guard::is_public_host` policy, image
  localization with dimension/allocation limits, preview modal, Curator
  insertion, status-bar button, and tests.
- `crates/agent_ui/src/mention_set.rs` — URL mentions now use the Murmur
  active-content remover, safe code handler, and text escaper.
- `crates/agent_ui/src/agent_ui.rs` — `CreateThreadOptions` re-export.
- `crates/zed/src/zed.rs`, `crates/zed/Cargo.toml`, root `Cargo.toml`,
  `DIVERGENCE.md` D139 — workspace and status-bar wiring.

Validation run in this session:

- `cargo test -p web_wire -p html_to_markdown -p web_murmur` — 12 passed.
- `cargo test -p agent_ui` — 639 passed.
- `cargo check -p zed` — passed.
- `cargo clippy -p web_wire -p html_to_markdown -p web_murmur --all-targets --all-features -- --deny warnings` — passed.
- `cargo clippy -p agent_ui --all-targets --all-features -- --deny warnings` — passed.
- `bash kask/scripts/check-clippy.sh` — passed.
- `bash kask/scripts/check-hkask-no-zed-deps.sh` — passed.
- `bash kask/scripts/check-string-errors.sh` — passed.
- `cargo fmt -p web_wire -p html_to_markdown -p web_murmur -p agent_ui -p zed -- --check` — passed.
- `cargo machete` on the three new/changed crates — no unused dependencies.
- `bash kask/scripts/upstream-rebase-preflight.sh --divergence-counts` — 92 active, 14 removal records, 33 retired.

Mini-review fixes before commit: thread-visible provenance (the envelope
label was previously lost at insertion), canonical `net_guard` host policy
replacing a weaker local duplicate, and a `text/plain` double-escaping fix.
P5.5 accounting: the slice replaces manual copy/paste into chat; no ad-hoc
clipboard-scraping path existed. Commit `a572f2dfe1` is 18 files, 1,747
insertions and 4 deletions (net +1,743), including the D139 register row.

Residual security note: redirect hops are re-validated, but DNS rebinding
(a public hostname resolving to a private address) is not yet checked. This
is a named follow-up for the `web_host` policy core, not a silent omission.

### Slice 2 — Engine fixture spike

**Scope:** temporary, separately authorized harness comparing CEF and Wry,
plus the Ardia native-surface portability assessment.

**Fixtures**

- Cline, Gmail, WhatsApp Web, YouTube, Hugging Face, GitHub, Amazon.com,
  Amazon Kindle.
- One WebGL game, OAuth popup, upload/download, clipboard, IME,
  accessibility tree.
- X11 and Wayland sessions.
- Netflix and Slack are not initial must-pass.

**Acceptance criteria**

- Fixture matrix records pass/fail, sandbox status, DRM/codecs, input/focus,
  accessibility, CPU/memory/idle, and frame path.
- Ardia report identifies which `HostLoop`/native-view tests can serve as
  oracles and what must be reimplemented in `gpui_wgpu`.
- **If neither engine passes security + compatibility, the embedded track
  stops and external-browser integration remains the answer.**

**P5.5 removal:** harness and temporary dependencies deleted after the
report; no production D-seam.

**Gate:** engine selection and authorization to proceed.

### Slice 3 — `web_host` + `web_mediator` policy core

**Scope**

- Sidecar lifecycle, dedicated profile, owner-only peer-authenticated socket.
- Consent grants with expiry/revocation, quiet-after-refusal, pending bounds.
- Typed action table, schema validation, audit log, kill switch.
- No UI.

**Acceptance criteria**

- Policy tests fail closed for navigation, permissions, downloads, uploads,
  popups, and certificates.
- Normal-profile access is impossible.
- Peer authentication rejects wrong-uid and PID-reuse cases.
- Consent expiry/revocation/timeout tests pass.
- Crash/restart leaves no orphan process or socket.
- Sandbox verification is recorded, not assumed.

**P5.5 removal:** deletes spike launcher/scaffolding.

**Gate:** security review.

### Slice 4 — Center-pane `web_panel`

**Scope**

- D97/D98 serializable Item.
- Low-frame-rate `RenderImage` path with explicit BGRA handling.
- Input dispatch, resize, narrow layout, semantic/accessibility tree.
- GPUI toolbar hosting the Murmur action.
- No agent actions.

**Acceptance criteria**

- Golden-image, input, policy, accessibility, and narrow-layout tests pass.
- No `WgpuRenderer` changes.
- Measured frame-time, memory, and idle budgets for static/low-fps content.
- Tree remains buildable with `cargo test -p web_panel -p gpui`.

**P5.5 removal:** removes temporary debug surfaces/frame dumps.

**Gate:** measured performance review.

### Slice 5 — Embedded share actions + egress

**Scope**

- User-initiated URL/selection/snapshot share from the embedded surface.
- Provenance and egress integration with goal `bd032605`.
- No background reads.

**Acceptance criteria**

- The agent cannot read page content without a share.
- Shared content cannot enter system prompts or automatic memory.
- Adversarial injection tests via fetched content and file read block egress
  pending human approval.
- Unlabeled egress is refused by default.

**P5.5 removal:** removes any debug read/eval path.

**Gate:** security review.

### Slice 6 — Native-surface D-seam, separately gated

**Scope**

- Ardia-derived `HostLoop`/native-view architecture and `gpui_wgpu`
  reimplementation.
- Only if media/GPU measurements justify it and the operator ratifies the
  D-seam and license provenance.

**Acceptance criteria**

- Ardia oracle tests pass for placement, clipping, commit sequencing, resize,
  input, and focus.
- Wayland subsurface and X11 paths work; X11 isolation limitations are
  documented.
- IME/accessibility/input tests pass.
- Video smoothness and idle budgets pass; editor regressions are absent.
- Failure leaves media in the external browser.

**P5.5 removal:** removes the superseded CPU media path, or the slice is
reverted.

**Gate:** explicit D-seam and license ratification.

### Slice 7 — Optional mediated agent actions, last

**Scope:** visible/rate-limited `request_open_url`; user-ratified writes.

**Acceptance criteria**

- Mediation, rate-limit, audit, and kill-switch tests pass.
- No raw CDP/`eval`, cookie access, or arbitrary click/type.
- Writes show exact payload and destination before approval.

**P5.5 removal:** removes any broader debug action surface.

**Gate:** explicit operator authorization.

## 12. Validation and completion discipline

Per slice:

- `cargo check` / `cargo test` for affected crates.
- `./script/clippy`.
- `bash kask/scripts/check-hkask-no-zed-deps.sh`.
- `bash kask/scripts/check-string-errors.sh` for hKask library code.
- `bash kask/scripts/check-docs-citation-drift.sh` when docs change.
- Completion records cite measured net lines and commit hashes; before a
  commit exists, the work is stated as uncommitted.
- One working tree; Rust/bash/Jinja2/lisp only; no Python.
- Mini code review, consolidation, integration, and cleanup before each
  commit; commit only the slice's files with a pathspec and verify numstat.

## 13. References

- Ardia source and architecture: https://github.com/ardia-browser/ardia
  (own source Apache-2.0; distributed application GPL-3.0 because of engine
  patches). Reference patterns: `HostLoop`, native views, engine API,
  `HostPolicy`, control method table, peer identity, consent grants, decision
  hooks, redaction, CDP brokering, offscreen automation.
- Blitz: https://github.com/DioxusLabs/blitz
- AnyRender `ImageRenderer`:
  https://docs.rs/anyrender/latest/anyrender/trait.ImageRenderer.html
- Servo sandbox issue: https://github.com/servo/servo/issues/12868
- Wry: https://github.com/tauri-apps/wry
- GPUI Kit WebView: https://gpui-kit.com/docs/webview/
- zed-kask D7/D97/D98/D128, P4.2, P5.5, and the §13.1 dependency invariant.
