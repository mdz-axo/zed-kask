---
title: "Kask Dependency Minimization & Recomposition Plan"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-26
version: "1.0.0"
status: "Waves 1-4 Completed (Wave 5 Deferred)"
domain: "Kask dependency architecture & supply-chain minimization"
mds_categories: [composition, governance, trust, lifecycle]
---

# Kask Dependency Minimization & Recomposition Plan (2026-12-26)

> **Status:** Waves 1–4 Completed (`ea274f0f2a`..`f7b094fb44`, 2026-12-26); Wave 5 (`r2d2`/`r2d2_sqlite`) deferred for separate operator decision.
> **Baseline commit:** `6413edcf5f` (post-D147 workspace cleanup; `0` unused dependencies across all `52` Kask lib crates, `0` orphaned root `[workspace.dependencies]`, `51/51` fast static gates green).
> **Goal:** Minimize external dependencies, duplicate versions, and security-advisory exposure on the Kask side **without sacrificing functionality or capabilities** — preferring deep-module recompositions that *improve* capability, isolation, or reliability while removing third-party surface.

---

## 1. Grounding, Reference Models, and Initial / Target Condition

### Reference models
- **Ousterhout (2018), *A Philosophy of Software Design*** — deep modules (small interface, substantial hidden implementation) and the deletion test (`deep-module`).
- **Feathers (2004), *Working Effectively with Legacy Code*** — characterization-test safety nets at untested change points before refactoring (`ra-safety-net`).
- **Fowler (2004), "StranglerFigApplication"** & **Fowler (2018), *Refactoring*, 2nd ed.** — one-domain-at-a-time strangler migration with structure/behavior commit separation (`RA-CS-1`).
- **Kruchten, Nord & Ozkaya (2019), *Managing Technical Debt*** (`cso:technical_debt`) — prioritizing candidates by **Interest × Interest Probability** (measured via git churn since `2026-10-01` and live `kask/deny.toml` advisory burden) relative to **Principal** (`S`/`M`/`L`).
- **Nygard (2018), *Release It!*, 2nd ed.** — explicit timeouts, bounded readers, and process isolation at untrusted external boundaries.
- **Magna Carta & Principles** (`kask/docs/architecture/core/PRINCIPLES.md`): P5 minimalism, P5.5 done-includes-removal, §13.1 one-way dependency boundary (`kask/` never depends on Zed crates except `kask_bridge`).

### Initial condition (IS, measured at `6413edcf5f`)
- **Workspace totals:** `270` workspace members (`61` Kask crates); `1,757` resolved packages (`cargo metadata --format-version 1`, `1,487` external) and `1,790` `[[package]]` entries in `Cargo.lock`.
- **Kask-only external surface:** `41` external crates are directly depended on by Kask and not reachable from upstream Zed alone (verified by blocking Kask nodes during non-Kask reachability).
- **Live friction & advisory debt on Kask-owned edges:**
  - `5` `RUSTSEC-2026-*` `zip` ignores in `kask/deny.toml` (`0429`, `0545`, `0546`, `0547`, `0548`) anchored solely by `docx-rs` (`zip 8.6.0`) and `pptx-to-md` (`zip 2.6.1`) in `hkask-mcp-corpus`, plus a double-decompression / PPTX TOCTOU gap.
  - `1` unmaintained `ttf-parser` ignore (`RUSTSEC-2026-0192`) partially anchored by `pdf-extract → lopdf` in `hkask-mcp-research`, duplicating `hkask-mcp-corpus`'s bounded `pdftotext` (`poppler-utils`) pipeline with an unbounded synchronous in-process parser.
  - `2` direct Kask dependencies on unmaintained/discontinued crates in root `Cargo.toml`: `rustls-pemfile` (`RUSTSEC-2025-0134`, 3 test lines in `hkask-mcp-server`) and `async-std` (`RUSTSEC-2025-0052`, 1 file in `hkask-keystore`, carrying an 8 MiB worker-stack workaround for `async-std`'s debug-mode timeout fault).
  - `2` redundant root `[workspace.dependencies]` entries (`serde_yaml` alias alongside `serde_yaml_ng`; `futures-util` alongside `futures`).

### Target condition (OUGHT, verifiable upon wave completion)
- **Waves 1–4 complete:** Every existing Kask capability (PDF web fetch, DOCX/PPTX/XLSX/ZIP corpus ingestion, Nostr TLS relay transport, OS keychain lane, composition graph YAML, async streams) remains functionally intact and passes all behavioral/characterization tests; `Cargo.lock` sheds **~33+ external packages**, retires **5 `zip` RUSTSEC ignores** (and detaches Kask from `lopdf`/`ttf-parser`, `rustls-pemfile`, and `async-std`), drops **6–8 root `[workspace.dependencies]` entries**, and passes `cargo check --workspace`, `bash kask/scripts/test`, `./script/clippy`, `cargo run -p xtask -- licenses`, `check-unused-deps.sh`, and `check-ci-static.sh --fast`.
- **No capability regression:** Every candidate whose removal would degrade capability or re-implement subtle specs (`nom-exif`, `serde_jcs`, `calamine`, `tokio-tungstenite`, Tier C core crates) is explicitly retained under governance rather than hand-rolled.

---

## 2. Frozen Kask Crate Inventory (`ra-explore` Step 1)

Enumerated from root `Cargo.toml` at `6413edcf5f`: **61 Kask workspace crates**.

### In-scope migration targets (`11` crates directly touched by Waves 1–5)
1. `hkask-mcp-corpus` (`kask/mcp-servers/hkask-mcp-corpus/Cargo.toml`) — C4 (`docx-rs`, `pptx-to-md`, `zip`)
2. `hkask-mcp-research` (`kask/mcp-servers/hkask-mcp-research/Cargo.toml`) — C2 (`futures-util`), C3 (`pdf-extract`), C6 (`r2d2`)
3. `hkask-mcp-server` (`kask/crates/hkask-mcp-server/Cargo.toml`) — C1 (`rustls-pemfile`), C3 (optional shared PDF subprocess helper)
4. `hkask-keystore` (`kask/crates/hkask-keystore/Cargo.toml`) — C5 (`async-std` → `tokio` / `smol`)
5. `composition_panel` (`crates/composition_panel/Cargo.toml`) — C2 (`serde_yaml` → `serde_yaml_ng`)
6. `hkask-inference` (`kask/crates/hkask-inference/Cargo.toml`) — C2 (`futures-util` → `futures`)
7. `hkask-types` (`kask/crates/hkask-types/Cargo.toml`) — C2 (`futures-util` → `futures`)
8. `kask_bridge` (`kask/crates/kask_bridge/Cargo.toml`) — C2 (`futures-util` → `futures`), C6 (`r2d2` dev-dep)
9. `hkask-storage` (`kask/crates/hkask-storage/Cargo.toml`) — C6 (`r2d2`, `r2d2_sqlite`)
10. `hkask-mcp-media` (`kask/mcp-servers/hkask-mcp-media/Cargo.toml`) — audited (`nom-exif` held; `ort`/`kaldi-native-fbank` governed)
11. `hkask-kata-kanban` (`kask/crates/hkask-kata-kanban/Cargo.toml`) — audited (`serde_jcs` kept)

### Supporting & Tier C governed Kask crates (`50` crates — read-only unless a wave's interface crosses them)
- **Libraries (`21`):** `dme-harness`, `hkask-bridge-ontology`, `hkask-condenser`, `hkask-experimentation`, `hkask-forecast`, `hkask-git-nostr`, `hkask-ipc-wire`, `hkask-kanban-nostr`, `hkask-lisp`, `hkask-mcp`, `hkask-mcp-test-support`, `hkask-media`, `hkask-memory`, `hkask-nostr-core`, `hkask-nostr-signer`, `hkask-regulation`, `hkask-rubric`, `hkask-steer-core`, `hkask-td-probe`, `hkask-wallet-core`, `hkask-won`
- **Interop & utility bins (`4`):** `wa-read`, `won-interop-a`, `won-interop-b`, `won-regtest`
- **MCP servers (`9`):** `hkask-mcp-curator`, `hkask-mcp-experimentation`, `hkask-mcp-git-nostr`, `hkask-mcp-kata-kanban`, `hkask-mcp-nostr-blossom`, `hkask-mcp-nostr-client`, `hkask-mcp-nostr-relay`, `hkask-mcp-scenarios`, `hkask-mcp-wallet`
- **Zed-side Kask widgets, panels & benches (`16`):** `hkask-composition-graph-widget`, `hkask-graph-core`, `hkask-graph-widget`, `hkask-kanban-widget`, `hkask-media-benchmarks`, `hkask-media-widget`, `hkask-panel-ui`, `hkask-scenarios-benchmarks`, `hkask-scenarios-widget`, `hkask-steer`, `hkask-tool-invoker`, `hkask-viz-core`, `kanban_panel`, `media_panel`, `nostr_panel`, `scenarios_panel`

---

## 3. Source-Grounded Disposition Matrix (Tiers A, B, and C)

Reading every consumer file surfaced **three critical reclassifications** where naive lockfile counting would have caused wasted work or capability loss:
- **`tokio-tungstenite` (`0.28.0`)** → **Keep (reclassified from Tier A to Tier C governance):** `cargo tree -i tokio-tungstenite@0.28.0` proves it is already pulled transitively by `async-wsocket 0.17.0 ← nostr-sdk 0.45.7`. Rewriting `kask/crates/hkask-mcp-server/src/nostr_transport.rs:31-34` would save **`0`** lockfile packages while risking SSRF IP-pinning / SNI regressions. The duplicate `0.26.2` copy comes from `cdk-http-client 0.18.3` (Tier C wallet).
- **`nom-exif`** → **Hold / Keep (reclassified from Tier A to Tier B Hold):** `kask/mcp-servers/hkask-mcp-media/src/images.rs:432-490` extracts **12 typed EXIF tags** (including datetime-parsed `DateTimeOriginal`, pinned by `the_capture_date_is_read_from_exif` at `images.rs:553`) **plus GPS coordinates**. `image::ImageDecoder::exif_metadata()` only exposes raw EXIF bytes (no IFD/GPS parser), so replacing `nom-exif` would require ~250 lines of custom TIFF/IFD/GPS parsing just to drop 3 packages and one D91 license clarify.
- **`serde_jcs`** → **Keep (reclassified from Tier A to Keep):** `cargo tree -p serde_jcs` pulls only `2` tiny pure-Rust crates (`ryu-js`, `serde-transcode`) with `0` advisories, and pins RFC 8785 canonical JSON for D135 security-critical approval receipt digests (`kask/crates/hkask-kata-kanban/src/delegation.rs:1022-1026`). Hand-rolling ECMA-262 float canonicalization carries high correctness risk for negligible gain.

### Ranked Refactoring Candidates (`ra-explore`)

| Rank | ID | Target dependency(ies) | Consumer file(s) & churn since `2026-10-01` | Principal | Interest & savings | Recommendation |
|---:|---|---|---|---|---|---|
| **1** | **C4** | `docx-rs` + `pptx-to-md` + `zip 8.6` | `hkask-mcp-corpus/src/backend/{archive.rs,docx.rs,pptx.rs}` (`3`, `2`, `2` commits → **medium**; **high** advisory interest) | `M` | **−22+ exclusive packages**, eliminates `zip 2.6.1` + `zip 8.6.0` duplicates, retires **5 `RUSTSEC-2026-*` ignores** (`0429`, `0545`–`0548`), eliminates double ZIP decompression & PPTX TOCTOU race (`pptx.rs:14-16`) | **Strong** |
| **2** | **C3** | `pdf-extract` (`lopdf`) | `hkask-mcp-research/src/research/providers/raw_fetch.rs:232-246` (`3` commits → **medium**) | `S` | **−11 exclusive packages**, removes `lopdf → ttf-parser` (`RUSTSEC-2026-0192`) chain, unifies PDF text extraction with `hkask-mcp-corpus` (`pdftotext`), adds timeout & process isolation for untrusted web PDFs | **Strong** |
| **3** | **C1** | `rustls-pemfile` | `hkask-mcp-server/src/nostr_transport.rs:471,486,489` (`5` commits → **medium-high**) | `S` | Removes direct Kask dev-dep on unmaintained `RUSTSEC-2025-0134` crate + root `Cargo.toml` entry (`0` lockfile pkgs today due to `zed-reqwest`, ready when upstream drops it) | **Strong** |
| **4** | **C2** | `serde_yaml` alias + `futures-util` | `crates/composition_panel/Cargo.toml` (`1` commit), `hkask-{inference,mcp-research,types}`, `kask_bridge` | `S` | Drops `2` redundant root `[workspace.dependencies]` entries; zero runtime change | **Strong** |
| **5** | **C5** | `async-std` | `hkask-keystore/src/keychain.rs` (`7` commits → **high**) | `M` | Removes Kask's last direct dep on discontinued `RUSTSEC-2025-0052` runtime + root `Cargo.toml` entry; removes `async-std` debug-mode timeout stack-overflow risk (`keychain.rs:52-56`) | **Strong** |
| **6** | **C6** | `r2d2` + `r2d2_sqlite` | `hkask-storage/src/core/connection.rs` (`9` commits → **high**), `hkask-mcp-research` | `M` | **−3 exclusive packages**; deepens `hkask-storage`'s SQLCipher connection lifecycle (explicit PRAGMA/zeroize hooks on every checkout) | **Worth exploring** (Tier B, operator-gated) |

### Explicit Holds (Tier B — Keep unless requirements change)
- **`calamine`** (`hkask-mcp-corpus/src/backend/xlsx.rs`, `9` exclusive pkgs, `3` commits): Already on patched `zip 9.9.0`; handles `.xlsx`, legacy binary `.xls`, `.xlsb`, and `.ods`. Replacing it sacrifices legacy spreadsheet capability.
- **`nom-exif`** (`hkask-mcp-media/src/images.rs`, `3` exclusive pkgs, `2` commits): Extracts 12 typed EXIF tags + GPS; keep unless a pure-MIT crate without license-clarify friction replaces it 1:1.
- **`serde_jcs`** (`hkask-kata-kanban/src/delegation.rs`, `2` exclusive pkgs, `5` commits): Tiny, advisory-free, security-critical RFC 8785 canonicalizer.
- **`blake3`** (`hkask-condenser/src/spillover.rs`, `hkask-memory`, `hkask-mcp-research`, `2` exclusive pkgs, `4` commits): Fast streaming hash, `0` advisories; switching to `sha2` saves only 2 crates while risking digest-format churn on persisted cache/dedup keys.
- **`oxrdf` + `oxrdfio`** (`hkask-bridge-ontology/build.rs`, `6` exclusive pkgs, `1` commit): Build-time only (`0` bytes in shipped binaries).
- **`symphonia-adapter-libopus` + `symphonia-core`** (`hkask-media-widget`, `3` exclusive pkgs): Required for Opus audio playback in `rodio`.

### Tier C — Core Domain Capabilities (**Keep + Govern**)
Do **not** migrate off these — each delivers a load-bearing capability whose re-implementation would destroy functionality or security:
- **Media playback & local ML:** `rodio` (`28`), `ffmpeg-next` (`7`), `ort` (`16`), `kaldi-native-fbank` (`7`).
- **Nostr identity, crypto & relay (D105/D106/D109/D112):** `k256` (`9`), `nostr-sdk` (`6`), `chacha20poly1305` (`6`), `nostr` (`5`), `nostr-lmdb` (`4`), `scrypt` (`2`), `bech32` (`2`), `tokio-tungstenite` (transitive via `async-wsocket`).
- **Cashu + Lightning wallet (D110):** `cdk` (`6`), `cashu` (`6`), `bitcoin` (`6`), `cdk-common` (`4`), `cdk-http-client` (`4`), `cdk-sql-common` (`1`), `cdk-fake-wallet` (`1`), `bip39` (`1`), `lightning-invoice` (`1`), `nwc` (`1`).
- **Kask platform core:** `rmcp` (`6`), `rusqlite` (`4`), `sqlite-vec` (`1`), `llama-cpp-sys-2` (already strictly optional behind `dme-harness/capture` at `kask/crates/dme-harness/Cargo.toml:32-34`).

---

## 4. Cross-Surface Duplication Audit (`ra-audit`)

```mermaid
graph TD
    R[hkask-mcp-research<br/>raw_fetch.rs] -->|pdf-extract / lopdf<br/>sync, no timeout| PDF1[PDF text layer]
    C[hkask-mcp-corpus<br/>convert.rs + triage.rs] -->|pdftotext subprocess<br/>bounded timeout| PDF2[PDF text layer]

    C --> ARCH[archive.rs<br/>zip 8.6 preflight pass]
    ARCH -->|re-opens ZIP| DOCX[docx-rs<br/>zip 8.6.0 - 5 CVEs]
    ARCH -->|re-opens ZIP| PPTX[pptx-to-md<br/>zip 2.6.1 - 5 CVEs]
    ARCH -->|re-opens ZIP| XLSX[calamine<br/>zip 9.9.0 patched]

    KS[hkask-keystore<br/>keychain.rs] -->|async-std discontinued| OO7[oo7 0.7.3]
    MS[hkask-mcp-server<br/>nostr_transport.rs] -->|rustls-pemfile unmaintained| TLS[test PEM load]
```

| Operation | Surfaces / Modules | Classification | Deletion-Test Verdict | Constraint Force & Principle |
|---|---|---|---|---|
| PDF text-layer extraction | `hkask-mcp-corpus` (`pdftotext`) vs `hkask-mcp-research` (`pdf-extract`) | **Divergent** | Delete `pdf-extract` — complexity shrinks into one bounded `pdftotext` runner | **Guardrail** (P5 minimalism + Nygard timeout boundary) |
| OOXML container decompression | `archive.rs` (`zip 8.6`) + `docx-rs` (`zip 8.6.0`) + `pptx-to-md` (`zip 2.6.1`) | **Divergent / Redundant** | Delete `docx-rs` & `pptx-to-md` — one preflighted `zip 9` + `quick-xml` pass replaces 3 ZIP engines | **Prohibition/Guardrail** (5 `zip` CVEs + TOCTOU elimination + P5.5) |
| PEM fixture decoding in tests | `hkask-mcp-server/src/nostr_transport.rs` (`rustls-pemfile`) vs `rustls_pki_types` | **Pass-through** | Delete `rustls-pemfile` — `PemObject` is already in `rustls_pki_types` | **Guideline** (retire unmaintained `RUSTSEC-2025-0134`) |
| Async runtime for `oo7` keychain | `hkask-keystore` (`async-std`) vs workspace (`tokio`/`smol`) | **Divergent** | Delete `async-std` from Kask — unify on `tokio` (`oo7` `"tokio"` feature) or `smol` | **Guardrail** (retire discontinued `RUSTSEC-2025-0052`) |
| YAML / Futures workspace aliases | `composition_panel` (`serde_yaml`) & 4 crates (`futures-util`) | **Identical** | Delete duplicate root aliases — unify on `serde_yaml_ng` & `futures` | **Guideline** (DRY of dependency declarations) |
| SQLite connection pooling | `hkask-storage` (`r2d2` + `r2d2_sqlite`) | **Surface-only** | Conditional — extract only if `hkask-storage` needs custom SQLCipher checkout hygiene | **Hypothesis** (evaluate after Waves 1–4) |

---

## 5. Safety Net Map (`ra-safety-net` — Prerequisite Gate `RA-SN-1`)

Per Feathers (2004), no production code in an untested change point is modified until its characterization pins pass and kill a transient mutant (`RA-SN-1 == true`):

| Change Point ID | Module & Behavior | Existing Tests (Measured) | Safety-Net Action Required Before Refactor |
|---|---|---|---|
| `c1:nostr_tls_pem` | `hkask-mcp-server/src/nostr_transport.rs` TLS SNI + pinned-IP test | `5` tests (incl. TLS handshake test at `:464-511`) | Existing test directly exercises PEM load — no new pin needed. |
| `c2:yaml_futures` | `composition_panel` YAML + 4 crates' `futures` imports | Compile + existing crate suites | Compile-checked alias swap — no new pin needed. |
| `c3:research_pdf` | `hkask-mcp-research/src/research/providers/raw_fetch.rs:232` `extract_pdf_content` | `14` tests in `raw_fetch.rs` | Verify/add characterization pins for: (a) valid text-layer PDF bytes, (b) empty/scanned PDF → `ProviderUnavailable` naming `corpus_ocr`, (c) corrupt PDF bytes → `ProviderError`, (d) timeout / missing `pdftotext` binary → typed error (never silent empty success). Mutation-check each. |
| `c4:docx_parse` | `hkask-mcp-corpus/src/backend/docx.rs` `DocxBackend::parse` | **`0` inline tests** (only indirect `chunk_tests.rs`) | **Mandatory `ra-safety-net`:** Build programmatic ZIP+XML `.docx` fixtures pinning: `Heading1`–`Heading6` + `Title` → `Block::Heading`, body paragraphs + `w:hyperlink` runs → `Block::Paragraph`, tables + nested tables → `Block::Table`, empty DOCX → `BackendError::Parse`, ZIP bomb / >4096 entries → budget error. Kill 1 mutant per behavior; pass `RA-SN-1`. |
| `c4:pptx_parse` | `hkask-mcp-corpus/src/backend/pptx.rs` `PptxBackend::parse` | **`0` inline tests** | **Mandatory `ra-safety-net`:** Build programmatic ZIP+XML `.pptx` fixtures pinning: multi-slide ordering (`slide1.xml`, `slide2.xml`, ..., `slide10.xml` numeric order!), slide title/body/bullet/table text extraction, empty presentation → `BackendError::Parse`, ZIP bomb → budget error. Kill 1 mutant per behavior; pass `RA-SN-1`. |
| `c4:zip_preflight` | `hkask-mcp-corpus/src/backend/archive.rs` bounded ZIP budget | `4` inline tests | Verify budget tests survive `zip 8.6 → 9.x` unchanged. |
| `c5:keystore_lane` | `hkask-keystore/src/keychain.rs` FIFO lane, timeout eviction, `oo7` round-trip | `36` inline tests (using temporary `oo7::file::UnlockedKeyring`) | Strong existing safety net; add one regression test pinning timeout eviction under `tokio`/`smol` worker stack budget before removing `async-std`. |
| `c6:sqlite_pool` | `hkask-storage/src/core/connection.rs` SQLCipher pool + WAL + rotation | `30` inline tests | Existing suite covers pool contention & passphrase rotation; add concurrent checkout-timeout pin before replacing `r2d2`. |

---

## 6. Deepened Module Designs & Strangler-Fig Migration Waves (`ra-deepen` + `ra-strangle`)

Every wave follows **one domain per commit** and strict **structure vs. behavior commit separation (`RA-CS-1`)**: characterization-test commits precede refactor commits, and a red test mid-refactor reverts to the last green commit.

### Wave 1 — Trivial Hygiene & Unmaintained Dev-Dep Removal (2 commits, Principal `S`)
1. **Commit 1a (C1 — `rustls-pemfile`):** In `kask/crates/hkask-mcp-server/src/nostr_transport.rs:471,486,489`, replace `rustls_pemfile::certs` / `private_key` with `rustls_pki_types::pem::PemObject` (`CertificateDer::pem_slice_iter`, `PrivateKeyDer::from_pem_slice`). Remove `rustls-pemfile` from `kask/crates/hkask-mcp-server/Cargo.toml` and root `Cargo.toml`.
   - *Verify:* `cargo test -p hkask-mcp-server --lib nostr_transport` + `cargo machete kask`.
2. **Commit 1b (C2 — `serde_yaml` alias + `futures-util`):** Switch `crates/composition_panel` from `serde_yaml` to `serde_yaml_ng`; switch `hkask-inference`, `hkask-mcp-research`, `hkask-types`, `kask_bridge` from `futures-util` to `futures`. Remove `serde_yaml` and `futures-util` from root `Cargo.toml`.
   - *Verify:* `cargo check -p composition_panel -p hkask-inference -p hkask-mcp-research -p hkask-types -p kask_bridge --tests` + `bash kask/scripts/check-unused-deps.sh`.

### Wave 2 — Shared Bounded `pdftotext` Runner (C3 — 2 commits, Principal `S`)
- **Deepened module design:** Introduce a small, reusable bounded `pdftotext` helper (e.g. `extract_pdf_text_from_bytes(bytes, timeout, max_output_bytes)` and `extract_pdf_text_from_path(...)` using `tokio::process::Command::new("pdftotext")` with `kill_on_drop(true)`, stdin pipe `pdftotext - -`, wall-clock timeout, and stdout byte cap) in `hkask-mcp-server` (or keep `raw_fetch.rs` calling `pdftotext - -` via a dedicated 40-line bounded helper if `hkask-mcp-corpus` stays independent — apply the deletion test: share only if both callers use the exact same process-spawning contract without adding cross-crate coupling).
- **Commit 2a (Safety Net):** Add characterization tests in `raw_fetch.rs` pinning valid PDF, scanned/empty PDF (`ProviderUnavailable` naming `corpus_ocr`), and malformed PDF (`ProviderError`). Verify green against `pdf-extract`.
- **Commit 2b (Strangle + Remove):** Switch `extract_pdf_content` in `kask/mcp-servers/hkask-mcp-research/src/research/providers/raw_fetch.rs:232` to bounded `pdftotext - -` (note: make `extract_pdf_content` `async` — its only caller in `raw_fetch.rs` is already `async`!). Delete `pdf-extract` from `hkask-mcp-research/Cargo.toml` and root `Cargo.toml`. Run `cargo deny --config kask/deny.toml check advisories` to check whether `RUSTSEC-2026-0192` (`ttf-parser`) is still pulled by `imageproc` or ready to retire.
- *Verify:* `cargo test -p hkask-mcp-research`, `cargo run -p xtask -- licenses`, confirm **−11 external packages** in `Cargo.lock`.

### Wave 3 — Deep Single-Pass OOXML Backend & `zip 9` Unification (C4 — 3 commits, Principal `M`)
- **Deepened module design:** Upgrade `hkask-mcp-corpus/src/backend/archive.rs` from `zip = "8.6"` to `zip = "9"` (unifying with `calamine`'s `zip 9.9.0`!) and evolve `archive.rs` from a throwaway preflight check into a **deep bounded `VerifiedZip` reader** that validates the budget **once** and yields bounded entry bytes (`read_entry_utf8(&mut self, name)`) for `word/document.xml` and `ppt/slides/slide*.xml` (sorted numerically by slide index, plus `ppt/notesSlides/notesSlide*.xml` if speaker notes should be preserved!).
  - **DOCX XML walker (`quick-xml`):** Stream `word/document.xml` (`w:p`, `w:pPr/w:pStyle/@w:val`, `w:t`, `w:tab`, `w:br`, `w:hyperlink`, `w:tbl`/`w:tr`/`w:tc`, nested tables) directly into `Vec<Block>` — exact parity with `docx.rs:49-194` in ~140 lines of zero-`unsafe` Rust.
  - **PPTX XML walker (`quick-xml`):** Stream `ppt/slides/slide{N}.xml` (`a:t` grouped by `a:p`, `p:sp` title/body placeholders, `a:tbl`/`a:tr`/`a:tc` tables) directly into `DocStructure` (`Page { page_number: N, blocks }`) — **actually richer than `pptx-to-md`**, because each slide becomes its real `Page` number instead of collapsing through flat Markdown!
- **Commit 3a (Safety Net — `RA-SN-1`):** Add programmatic `.docx` and `.pptx` characterization test suites in `hkask-mcp-corpus/src/backend/` (and replace `docx_rs` test-fixture builder in `src/tools/chunk_tests.rs` with a tiny ZIP+XML fixture helper). Mutation-check and pass `RA-SN-1`.
- **Commit 3b (Strangle — Structure):** Implement `VerifiedZip` + `quick-xml` DOCX/PPTX parsers alongside `zip = "9"`, verify every characterization test + `hkask-mcp-corpus` suite passes, and delete `docx-rs` and `pptx-to-md` from `hkask-mcp-corpus/Cargo.toml` and root `Cargo.toml`.
- **Commit 3c (Hygiene & Advisories):** Remove the **5 retired `zip` `RUSTSEC-2026-*` ignores** (`0429`, `0545`, `0546`, `0547`, `0548`) from `kask/deny.toml`, regenerate `assets/licenses.md`, and verify `cargo run -p xtask -- licenses` exits 0 with `0` unmatched advisory warnings.
- *Verify:* `cargo test -p hkask-mcp-corpus`, `cargo deny --config kask/deny.toml check`, `cargo run -p xtask -- licenses`, confirm **−22+ external packages** and **single `zip` version** in `Cargo.lock`.

### Wave 4 — Retire `async-std` from `hkask-keystore` (C5 — 2 commits, Principal `M`)
- **Deepened module design:** Switch `kask/crates/hkask-keystore/Cargo.toml:14` from `oo7 = { workspace = true, features = ["async-std", "native_crypto"] }` to `oo7 = { workspace = true, features = ["tokio", "native_crypto"] }` (using `tokio`'s single-threaded current-thread runtime inside the dedicated lane worker thread for `block_on` + `tokio::time::timeout` + `tokio::sync::oneshot` + `tokio::time::sleep` — preserving the exact std-only FIFO `KeychainLane` and deadline eviction semantics at `keychain.rs:109-165`!).
  - *Alternative to verify before Commit 4b:* Check `oo7 0.7.3`'s `Cargo.toml` in `~/.cargo/registry/src/` (Stratum 2 pinned-source grounding!) to confirm exact feature names (`"tokio"` vs `"async-io"`), and verify no `tokio` runtime conflict when `hkask-keystore` is called from inside GPUI's `crates/zed_credentials_provider` or `kask_bridge` (a dedicated worker thread with `tokio::runtime::Builder::new_current_thread().enable_all().build()` is fully isolated from any caller runtime!).
- **Commit 4a (Safety Net):** Add explicit timeout-eviction & queue-saturation characterization test in `keychain.rs` if not already pinned among the 36 tests.
- **Commit 4b (Strangle + Remove):** Replace all `async_std::*` calls in `keychain.rs` (`block_on`, `timeout`, `channel::bounded`, `sleep`, test `RwLock`), remove `async-std` from `hkask-keystore/Cargo.toml` and root `Cargo.toml`.
- *Verify:* `cargo test -p hkask-keystore -p zed_credentials_provider -p kask_bridge --lib` + live headless smoke check of `KeychainLane` serialization tests.

### Wave 5 (Optional / Operator-Gated) — Replace `r2d2` + `r2d2_sqlite` in `hkask-storage` (C6 — Principal `M`)
- Only pursue after Waves 1–4 land and if `hkask-storage/src/core/connection.rs` continues to see high churn: replace `r2d2` + `r2d2_sqlite` with a ~60-line internal `SqlitePool` (`Mutex<Vec<Connection>>` + `Condvar` + RAII `PooledConnection` guard that runs `PRAGMA` validation on checkout and enforces bounded checkout timeout). Drops `3` external packages and removes `r2d2` from `hkask-storage`, `hkask-mcp-research`, and `kask_bridge` tests.

---

## 7. Tier C Governance Policy (Maximizing Capability While Keeping Dependencies Lean)

For the retained Tier C core crates (`rodio`, `ffmpeg-next`, `ort`, `kaldi-native-fbank`, `nostr*`, `k256`, `cdk*`, `bitcoin`, `rmcp`, `rusqlite`, `sqlite-vec`, `llama-cpp-sys-2`), apply four standing controls instead of deletion:

1. **Minimal feature declarations:** Every root `[workspace.dependencies]` entry for a Kask crate uses `default-features = false` with an explicit minimal `features = [...]` list (preventing accidental TLS/crypto/runtime duplication — e.g., `ring` vs `aws-lc-rs`, or unused `tokio` features).
2. **Boundary isolation (§13.1 + D110 pattern):** Heavy native/FFI/crypto crates stay strictly in leaf crates (`hkask-media-widget`, `hkask-mcp-media`, `hkask-mcp-wallet`, `hkask-nostr-signer`, `dme-harness/capture`) and never enter `hkask-types`, `hkask-ipc-wire`, or `kask_bridge` unless a D-seam explicitly requires it (e.g., `nwc` in `kask_bridge` under D110).
3. **Duplicate-version convergence watch:** Track high-fanout duplicates in `Cargo.lock` (`tokio-tungstenite` `0.26`/`0.28`, `hmac` `0.12`/`0.13`, `heed`, `quick-xml`, `base64`, `getrandom`, `hashbrown`) and unify versions whenever an upstream crate (`cdk`, `nostr-sdk`, `calamine`, `gpui`) bumps.
4. **Repeatable audit cadence:** Optionally codify the 4-step Kask dependency census (`cargo metadata` + `jq` Kask-blocked reachability + `rg -c` footprint) as `kask/scripts/audit/kask-dep-census.sh` and run it after every upstream sync or new MCP server addition.

---

## 8. Verification Gate Checklist (`ra-verify` + `RA-2` Target Criteria)

Each completed wave must pass **all** of the following before moving to the next wave:

| Gate | Command | Required Outcome |
|---|---|---|
| Compile & tests | `cargo check --workspace --exclude gpui --exclude gpui_linux --exclude gpui_wgpu --exclude gpui_platform` and `bash kask/scripts/test` (or touched-crate suites) | `rc=0`, `0` failed tests, all Safety Net Map pins green |
| Lint & formatting | `GITHUB_ACTIONS=1 ./script/clippy -p <touched crates>` and `bash kask/scripts/check-rustfmt.sh` | `rc=0`, `0` warnings |
| Unused deps | `bash kask/scripts/check-unused-deps.sh` and `cargo machete kask tooling crates` | `0` unused deps |
| Supply chain & licenses | `cargo deny --config kask/deny.toml check` and `cargo run -p xtask -- licenses` (after regenerating `assets/licenses.md` if `Cargo.lock` changed) | `rc=0`, `0` errors, `0` unmatched advisory ignores |
| Static CI battery | `bash kask/scripts/check-ci-static.sh --fast` | All `51/51` fast static gates pass |
| Commit separation (`RA-CS-1`) | `git --no-pager log --stat` | Structure commits and behavior/safety-net commits strictly separated (`0` mixed commits) |

---

## 9. Decision Prompt (`RA-1` Routing)

To execute this plan under `refactor-architecture`, choose one explicit routing signal:
- **`proceed_to_refactor`** — name the starting wave(s) (recommended order: **Wave 1 [C1+C2] → Wave 2 [C3] → Wave 3 [C4] → Wave 4 [C5]**, with **Wave 5 [C6]** optional), plus whether to add `kask/scripts/audit/kask-dep-census.sh`.
- **`need_more_data`** — specify which candidate needs deeper profiling/benchmarking first (e.g., `oo7` `"tokio"` feature check or `hkask-mcp-corpus` real-world `.docx`/`.pptx` fixture sampling).
- **`defer_or_reject`** — record rationale for any deferred wave.
