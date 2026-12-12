# Greptile-assisted comprehensive review plan — kask, MCP, GPUI panels

**Status:** Baseline batch complete — 14 reviews, 128 findings, 124 confirmed and 4 rejected; CR-4 and local verification complete. Consolidated report: `kask/docs/research/greptile-kask-review-report-2026-12-12.md`. Remediation awaits separate approval.
**Date:** 2026-12-11
**CLI smoke result:** `greptile review --agent --json --base --branch origin/main` completed with `effort: "base"`, `confidence: 0`, and 7 `comments[]` (4 P1, 3 P2). JSON: `/tmp/greptile-kask/cli-smoke.json`; local verification: `/tmp/greptile-kask/cli-smoke-verification.json`. All 7 findings were confirmed against the reviewed commit; the documentation finding was already fixed in the concurrently edited working tree. The smoke exposed a CLI-vs-REST schema mismatch in the new adapter, which was corrected and re-verified on the real artifact (Algedonic review card `6d1f7266-d315-455e-8d67-9b65df2ee510`, closed).
**CLI access verified:** `greptile` 3.9.0, signed in as `mdz@axolotl.partners`; `greptile init --json` reports `mdz-axo/zed-kask` enabled with `canManage: true`. No API key is needed for the CLI's OAuth session.
**Planning HEAD:** `774916573f75bfff15eba785c571b2d14049582e` (re-freeze at execution; the working tree has concurrent edits)
**Scope authority:** `kask/docs/security/security-review-plan.md` §1.1 and §2.1 (58-crate inventory); `kask/docs/research/refactor-architecture-plan-2026-12-10-d.md` §2 (reconciled package/test inventory); `AGENTS.md` (validation gates).

## 1. Purpose and non-goals

Use Greptile as an **independent, cross-file review lens** over the kask core, built-in MCP servers, and kask GPUI panel/widget crates. The output is not "Greptile said so": every actionable finding must be normalized through the installed `code-review` external-review intake and verified against local source before it enters a remediation queue.

This is deliberately **not**:

- a repeat of the security review's threat model or its SR-2026-001…017 register;
- a repeat or substitute for refactor plan D's D1–D11 / D-X execution;
- a review of upstream Zed outside the registered D-seams, third-party SDK internals, or the dependency-advisory surface;
- an auto-fix, auto-approve, or Greptile-score-chasing exercise;
- a TREX browser/UI test campaign. TREX is deferred: the targets are GPUI desktop surfaces with a heavy Rust build, while the documented environment flow is service/port oriented.

The existing security and refactor documents are context and deduplication inputs, not findings to re-report.

## 2. Scope and coverage ledger

The scope is the 58-crate inventory already established in the security review, not a fresh guess:

| Class | Count | Coverage treatment |
|---|---:|---|
| Top-level `kask/crates/*` | 28 | Every crate assigned to a review unit below |
| `kask/mcp-servers/*` | 11 | Every server assigned; split the largest by module |
| Kask GPUI panels/widgets/support under root `crates/` | 16 | Every production crate assigned; the two benchmark-only crates are inventory-only unless the operator opts in |
| `hkask-won/interop/*` | 3 | Compile/smoke coverage; independent protocol-conformance harnesses, not refactor targets |
| **Total** | **58** | A crate is not "reviewed" until a completed review exists or an explicit exclusion is recorded |

Out of scope unless the operator expands it: `outline_panel`, `project_panel`, upstream Zed code outside D-seams, generated files, third-party dependencies, runtime penetration testing, and uncommitted working-tree edits.

Planning size estimate (`tokei`, current working tree, to be regenerated at execution): about 358,500 Rust code-lines across the kask, MCP, and panel/widget paths. The largest units are `hkask-mcp-media` (~39.9k), `kask_bridge` (~32.1k), `hkask-mcp-corpus` (~27.4k), `media_panel` (~17.7k), `hkask-mcp-research` (~16.8k), `hkask-mcp-curator` (~15.3k), and `nostr_panel` (~14.3k).

## 3. Existing evidence to reuse

- **Security review** (`kask/docs/security/security-review-plan.md`): threat model TB-1…TB-10, assets A1…A8, attacker profiles, per-crate inventory, and SR-2026-001…017. Use its register to suppress duplicate reports and to focus Greptile on independent cross-file evidence.
- **Refactor plan D** (`kask/docs/research/refactor-architecture-plan-2026-12-10-d.md`): reconciled 55 active + 3 interop packages and the D1–D11 / D-X work. Greptile findings that merely restate selected refactors are deduplicated, not counted as new.
- **Validation canon** (`AGENTS.md`): `bash kask/scripts/test`, `bash kask/scripts/check-clippy.sh`, `./script/clippy`, the MCP registration/tool-test gates, and `cargo check -p zed` on main pushes. Greptile is an additional lens; it does not replace these deterministic checks.
- **Repository visibility:** `gh repo view mdz-axo/zed-kask --json isPrivate,visibility` returned `isPrivate: false`, `visibility: PUBLIC`. This lowers confidentiality risk but does not remove the need for explicit consent before sending diffs to a third-party service. No secrets, database files, media, or user data are in scope.

## 4. Greptile configuration to add (separate change)

Add `.greptile/` only after the operator approves the review. Keep the rules semantic; mechanical gates already in CI stay in CI.

### Root `.greptile/`

- `config.json`: `strictness: 2`, `effort: "base"` as the default, `autoReview: ["open"]`, `commentTypes: ["logic", "syntax"]`, `shouldUpdateDescription: false`, `statusCheck: true`, and auto-approve disabled. Set ignore patterns for build output and generated/vendored artifacts after checking the tree.
- `rules.md`: concise cross-file rules derived from `.rules`, `AGENTS.md`, `DIVERGENCE.md`, the security trust boundaries, and plan D. Require `file:line` evidence, distinguish a defect from a preference, and tell the reviewer not to re-report SR-2026-001…017 or plan-D items without new evidence.
- `files.json`: `.rules`, `AGENTS.md`, `DIVERGENCE.md`, the security review plan, refactor plan D, `kask/docs/architecture/core/PRINCIPLES.md`, `kask/docs/architecture/core/co-research-environment.md`, and `kask/docs/architecture/core/magnifica-humanitas.md`.

### Child `.greptile/` overlays

- `kask/.greptile/`: no Python; no `Result<_, String>` in hkask library code; no source-shipped DB passphrase; explicit secret/credential boundaries; SQLCipher construction and NUL handling; SSRF/URL validation; bounded resources; no anonymous agency.
- `kask/mcp-servers/.greptile/`: tool-schema/registration consistency; idempotency and replay behavior; bounded tool output; timeouts/cancellation; path containment; credential env allowlists; outcome-unknown semantics for state-changing calls; loopback admission controls.
- Panel/widget directories under root `crates/`: GPUI lifecycle and focus behavior; stale-response generation guards; `hkask-tool-invoker` outcome-unknown handling; private-block stripping; untrusted markdown/media rendering; no script/HTML execution; media/FFmpeg resource bounds.

The `.greptile` cascade is documented at <https://www.greptile.com/docs/code-review/greptile-config>: settings override downward, rules and context accumulate, and each file is reviewed with its own resolved config.

## 5. Execution design

### 5.1 Freeze and prepare

1. Record `HEAD`, `git status --short`, the Greptile CLI version (`3.9.0` at planning), and the API schema version. Uncommitted edits are a disclosed coverage gap.
2. Run the deterministic floor first and retain the logs: `bash kask/scripts/test`, `bash kask/scripts/check-clippy.sh`, `./script/clippy`, the MCP registration/tool-test gates, and `cargo check -p zed` when practical. A Greptile finding is additional evidence, not a substitute for these.
3. Build a slice manifest from `git ls-files` at the frozen HEAD, not from the dirty working tree. For each slice record: id, paths, code-line estimate, diff bytes, base/head keys, tier, instructions, review id, status, findings, verification counts, and report refs.
4. Send only source/config paths needed for the review. Before every request, scan the generated diff for private keys, `nsec`, API tokens, `.env` content, and database/user-data material; refuse the slice on a hit.

### 5.2 Baseline-diff mechanism

Greptile is change-centric. For a baseline review, use the API's `changeType: "DIFF"` rather than inventing commits or a second clone:

1. `git archive HEAD <slice paths> | tar -x -C /tmp/greptile-kask/<slice>` produces the committed snapshot. This is an archive, not a second working tree.
2. From that directory, generate unified add-diffs with repo-relative paths (`git diff --no-index /dev/null <path>` per path, concatenated). `git diff --no-index` returns 1 for differences; capture and validate that rc instead of treating it as a pipeline success. Validate the combined patch with `git apply --numstat` and the path list, and require it to be below 2.5 MB (the API hard limit is 3,000,000 UTF-8 bytes).
3. `POST /v1/code-reviews` with `repositoryId`, `changeType: "DIFF"`, the diff, `commitKeys` oldest-first, `sourceBranch`, `targetBranch`, `tier`, and focused `instructions`. **`commitKeys` must be real commits on the remote.** The empty-tree object shown in the docs example is rejected with `commit_not_found`; for a baseline add-diff, use the parent of the first commit that introduced the slice's paths (verified for `hkask-panel-ui`).
4. Poll `GET /v1/code-reviews/{id}` every 30 seconds, save the final JSON under `/tmp/greptile-kask/<slice>.json`, and treat `FAILED` or `SKIPPED` as **not reviewed**. `COMPLETED` with zero findings is a valid clean result, not proof of correctness.

**Smoke gates (required):**

1. **CLI real-diff smoke — executed.** The CLI session is authenticated and the repository is enabled. `greptile review --agent --json --base --branch origin/main` completed for the 16-commit `origin/main...HEAD` diff at `effort: "base"`. The actual CLI envelope is root `summary`, `confidence`, `confidenceReasoning`, `securitySummary`, `instructions`, `effort`, and `comments[]`; each comment uses `id`, `path`, `startLine`, `endLine`, `severity`, `title`, `body`, `suggestion`, `hunk`, and `securityIssue`. It is not the REST `result.findings[]` shape. The external-intake adapter now maps both shapes; 7 comments were locally verified and forwarded by CR-4. Cost: 1 credit. Uncommitted files were excluded (the CLI warned about 6).
2. **API baseline-diff smoke — executed and verified.** Review `dbe768c6-0fcb-4b04-a09b-ef67acf925b5` completed at Base for `crates/hkask-panel-ui` (note: root `crates/`, not `kask/crates/`) with base `403aab1abff984dd9ebbacda2030f9078b3d3975` (the parent of the commit that introduced the crate) and head `1e4240fe54d72671e413e29fe10e9e1b38b0dbf7`. It returned 3 findings: 2 confirmed locally (cross-split action lookup; self-matching source test) and 1 rejected (the root workspace already declares the crate, inherited version, and `hkask_panel_ui` dependency; `cargo test -p hkask-panel-ui` passes 3 tests). The false positive shows that baseline add-diffs omit root-manifest context; every finding must be checked against the full local tree. Verification: `/tmp/greptile-kask/baseline-panel-ui/verification.json`. Cost: 1 credit.

   For the batch, generate each slice's diff from the same pinned head and use a base commit that predates the slice's paths (the parent of their first addition, or an equivalent real ancestor). If a slice spans paths with different introduction commits, use the earliest parent and verify the add-diff does not duplicate files already present at that base.

### 5.3 Review units

The manifest may split a unit further, but may not drop a crate silently. The planning shape is 28 units (27 Greptile reviews plus one inventory/compile-smoke unit):

| Unit | Scope | Tier | Review emphasis |
|---|---|---|---|
| A1 | `kask_bridge` core (`settings`, `wallet_approval`, inference IPC, env/credentials) | Apex | Authority boundaries, approval/HMAC, credential filtering, IPC peer identity |
| A2 | `hkask-won`, `hkask-wallet-core`, `hkask-mcp-wallet` | Apex | Spend/signing authority, replay, policy enforcement, mint/network failure paths |
| P1 | `kask_bridge` mcp_servers, goals, memory, passphrase_rotation | Plus | Cross-module state, rotation, error propagation |
| P2 | `hkask-mcp`, `hkask-mcp-server`, `hkask-mcp-test-support` | Plus | Spawn/handshake/reconnect, outcome-unknown retry taxonomy, loopback, SSRF |
| P3 | `hkask-keystore`, `hkask-storage`, `hkask-types`, `hkask-ipc-wire` | Plus | Secret custody, SQLCipher, wire contracts, FFI boundary |
| P4 | `hkask-mcp-media` tools: jobs, voice, gallery dispatch | Plus | Subprocess argv/lifetime, bounded jobs, voice/gallery authority |
| P5 | `hkask-mcp-media` gallery, layers, video, transcripts | Plus | File/path handling, EDL/transcript invariants, media parsers |
| P6 | `hkask-mcp-corpus` conversion, OCR, backend | Plus | External binaries, PDF/OCR resource bounds, storage |
| P7 | `hkask-mcp-corpus` tools: chunk, embed, tag, semantic query | Plus | Corpus provenance, embedding/DB consistency, tool schemas |
| P8 | `hkask-mcp-research` providers and run ledger | Plus | SSRF/redirect policy, provider failures, evidence provenance |
| P9 | `hkask-mcp-curator` | Plus | Memory/regulation/algedonic/goal authority and idempotency |
| P10 | `hkask-nostr-core`, `hkask-nostr-signer`, `hkask-git-nostr`, `hkask-kanban-nostr`, `hkask-mcp-nostr-client` | Plus | Editor-only signing, publish/DM/zap paths, key exclusion, relay failure behavior |
| B1 | `hkask-regulation`, `hkask-lisp`, `hkask-rubric` | Base | Loop/dampener correctness, evaluator limits, decision semantics |
| B2 | `hkask-memory`, `hkask-condenser`, `hkask-inference` | Base | Store invariants, condensation, inference routing |
| B3 | `hkask-bridge-ontology`, `hkask-forecast`, `hkask-media` | Base | Ontology resolution, forecast math, transcript/media models |
| B4 | `hkask-mcp-nostr-relay`, `hkask-mcp-nostr-blossom` | Base | Loopback admission, Origin/Host policy, blob handling |
| B5 | `hkask-kata-kanban`, `hkask-mcp-kata-kanban` | Base | Goal/task authority, idempotency, replay across restart |
| B6 | `hkask-experimentation`, `hkask-mcp-experimentation` | Base | Seal/fingerprint, budget, selection semantics |
| B7 | `dme-harness`, `wa-read` | Base | CLI boundaries, read-only WhatsApp access |
| B8 | `media_panel` non-viewer surface | Base | GPUI lifecycle, focus, dispatch, generation guards |
| B9 | `hkask-media-widget`, `hkask-panel-ui` | Base | Decoder/parser bounds, panel primitives |
| B10 | `nostr_panel` | Base | DM rendering, private content, publish/sign request UX |
| B11 | `scenarios_panel`, `hkask-scenarios-widget` | Base | Scenario mutation guards, stale responses, block parsing |
| B12 | `kanban_panel`, `hkask-kanban-widget` | Base | Board/goal mutations, drag/move behavior, idempotency keys |
| B13 | `composition_panel`, `hkask-composition-graph-widget`, `hkask-graph-widget`, `hkask-viz-core` | Base | Private-block stripping, fenced-block dispatch, graph propagation |
| B14 | `hkask-steer`, `hkask-tool-invoker`, `hkask-steer-core` | Base | Steer surface, tool invocation, outcome-unknown semantics |
| B15 | `hkask-mcp-scenarios` | Base | Scenario/forecast/calibration tools and persistence |
| B16 | `hkask-won/interop/*`, `hkask-media-benchmarks`, `hkask-scenarios-benchmarks` | inventory/compile smoke | No Greptile review by default; independent harnesses and benchmark-only crates are not production review targets |

The two Apex units target the highest-authority surfaces; the ten Plus units cover the MCP/network/media boundaries; Base covers the remaining production surface. If the manifest shows a diff over 2.5 MB, split that unit rather than truncating it.

### 5.3.1 Executed baseline (2026-12-12)

The 28-unit planning shape was consolidated into 14 baseline reviews (A1, A2, P1, P2, C1A, C1B, C2, C3, C4A, C4B, C5A, C5B, C6A, C6B) plus the two smoke reviews. C4 (2,826,760 bytes), C5 (2,927,662 bytes), and C6 (2,919,871 bytes) exceeded the 2.5 MB split threshold and were split without dropping a path. Final baseline diff: 18,926,775 bytes; largest unit 2,237,215 bytes. All 780 in-scope code files are covered with zero omissions. Base `b400449a58507cca1fa007197929c2cfd6beabbe`, head `1e4240fe54d72671e413e29fe10e9e1b38b0dbf7`; local verification ran against the later working tree `c6270b5c8b`.

Results: 128 baseline findings — 124 confirmed, 4 rejected, 0 unverified; CR-4 forwarded 124 with `invalid_confirmed: 0`. Including the two smokes: 138 findings, 133 confirmed, 5 rejected. Three P1 duplicates were removed (P1 `366255431`→A1 `366303081`, `366255432`→`366303084`, `366255433`→`366303083`); one confirmed interop finding (`366281387`) is scope-adjacent and excluded from the production queue; five smoke findings were already remediated. The open production queue is 124 items (72 P1, 52 P2), grouped by root cause in the consolidated report. The five rejected findings were baseline-diff context omissions (root manifests/fixtures/ontology sources), not code defects.

Reviews ran sequentially because concurrent same-head submissions cancel one another. Six cancelled attempts were superseded by completed same-unit reviews and spent no credits. The campaign spent 46 baseline credits plus the two 1-credit smokes = 48 of the 80-credit cap. A 401 during one poll was recovered through the CLI's OAuth refresh. No finding was auto-applied.

### 5.4 Per-review instructions

Every request carries the same core instructions plus a unit-specific focus:

- Review the whole cited file/module context, including unchanged lines and cross-file callers/callees; use the codebase graph rather than commenting only on the added-line diff.
- Report only actionable, evidence-cited findings with `filePath`, `lineStart`, `lineEnd`, severity, and a concrete failure scenario. Separate correctness/security from style; do not invent APIs.
- Treat the existing security and refactor documents as context; report only new evidence or an unresolved gap, not a paraphrase of an existing register entry.
- If a concern depends on a runtime, parser, OS, or provider precondition that cannot be established statically, label it `inferred` and name the check that would settle it.
- Do not propose broad rewrites when a small root-cause fix exists; do not auto-apply anything.

For panel units add: GPUI lifecycle, focus/keyboard behavior, stale-response generation, `hkask-tool-invoker` outcome-unknown handling, private-block stripping, and untrusted-content rendering.

## 6. Finding intake and local verification

1. Save each review JSON and record its review id, tier, status, and credit cost in the manifest.
2. Feed the JSON through `code-review`'s new external-review intake (Greptile adapter) to produce `verification_rows`; run CR-4. Only `forwarded_rows` reach adjudication.
3. For each forwarded finding, re-read the cited local file and line, then classify confirmed / rejected / unverified with local verbatim evidence. A Greptile severity or confidence score never sets local severity.
4. Route confirmed findings:
   - security boundary → `security-audit`;
   - reproducible defect → `diagnose` / `bug-hunt`;
   - architecture/duplication → `refactor-architecture` / `deep-module`;
   - everything else → `code-review` adjudication and a fix task with the existing consent gates.
5. Deduplicate against SR-2026-001…017 and plan D before counting a finding as new. Rejected findings retain the reason; unverified findings are listed as coverage gaps, not dropped.
6. A human or independent local check labels a sample of findings so precision can be reported descriptively. Any provider-vs-provider or tier-vs-tier efficacy claim requires the experimentation MCP lifecycle; otherwise no comparative efficacy claim is made.

## 7. Deliverables and coverage acceptance

- A frozen slice manifest (CSV/JSON) with every in-scope crate and its review/exclusion status.
- Per-review JSON artifacts under `/tmp/greptile-kask/<date>/`, plus local verification records.
- A consolidated report at `kask/docs/research/greptile-kask-review-report-<date>.md`: coverage matrix, verified findings by severity and trust boundary, rejected/unverified findings, precision sample, cost, and residual risk.
- A remediation queue grouped by root cause, each item carrying file:line, local evidence, a falsifier, and the validation command that would prove the fix.
- Proposed `.greptile/rules.md` updates only for recurring confirmed classes; operator review before changing the configuration.

Acceptance requires: every in-scope crate has a completed review or explicit exclusion; every reported finding passed local verification; every `FAILED`/`SKIPPED` review is either rerun or listed as unreviewed; all diffs were within the 3,000,000-byte limit; no secrets or user data were sent; and no finding was auto-applied.

## 8. Cost, limits, and operator gates

Published Greptile rates: Base 1 credit, Plus 3, Apex 10; TREX adds 3. The planning shape was 27 Greptile reviews: 15 Base + 10 Plus + 2 Apex = **65 credits ($65)**, plus the two 1-credit smoke tests (CLI real-diff and API baseline) and any retries. The executed consolidated shape spent **48 credits** (46 baseline + 2 smoke), leaving **32** under the approved 80-credit cap. Only completed reviews spend credits; cancelled same-head attempts were not charged.

The API is beta and rate-limited (700 review creations/hour/organization; poll at the returned `Retry-After`). Batch two or three reviews at a time and retain request/response metadata. An API key must have Member or Admin on the repository; supply it as `GREPTILE_API_KEY` in the environment, never in a command argument or a committed file.

Operator gates before execution:

1. Approve cloud processing of the selected source diffs and the provider-audit/retention review (the CLI smoke was separately approved and executed).
2. **Done:** API baseline-diff smoke executed with the CLI's stored OAuth session; no environment API key was required.
3. **Done:** batch tier allocation and 80-credit cap approved by "proceed with the greptile code review requested"; baseline executed and verified at 48 credits total, 32 remain. Consolidated report: `kask/docs/research/greptile-kask-review-report-2026-12-12.md`.
4. Approve any remediation separately; `fix_mode` is never inferred from a Greptile finding. The 124-item open queue is recorded in the consolidated report and remains unstarted.

## 9. Open questions for the smoke gates

- The CLI smoke confirmed the CLI 3.9.0 envelope (`comments[]`, root `confidence`/`effort`), not the REST `result.findings[]` envelope. The adapter now maps both; this was a real schema defect caught by the smoke and fixed under card `6d1f7266-d315-455e-8d67-9b65df2ee510`.
- **Resolved:** `commitKeys` must be real remote commits. The empty-tree object was rejected with `commit_not_found`; the parent of the path-introducing commit works for a baseline add-diff.
- Greptile commented outside the added-line diff during the smoke (the root `Cargo.toml` finding), so baseline add-diffs can yield whole-context findings. This is useful but also produced a false positive because the root manifest was not in the slice diff; local verification remains mandatory.
- Which Greptile knowledge-base documents exist for this repository, and do their architecture/glossary claims match the local tree? Treat them as secondary evidence until verified.
- Does the current Greptile plan include CLI/API reviews at the required tier? The CLI requires a paid plan; verify before the smoke run.

## Sources

- Greptile API review walkthrough: <https://www.greptile.com/docs/api-reference/run-a-review> (raw `DIFF`, 3,000,000-byte limit, `commitKeys`, polling, findings).
- Greptile CLI: <https://www.greptile.com/docs/code-review/greptile-cli>; installed `greptile --help`, v3.9.0.
- Greptile `.greptile/` configuration: <https://www.greptile.com/docs/code-review/greptile-config>.
- Greptile knowledge base / MCP: <https://www.greptile.com/docs/how-greptile-works/knowledge-bases>, <https://www.greptile.com/docs/mcp/overview>.
- Greptile tiers/billing: <https://www.greptile.com/docs/code-review/review-tiers>, <https://www.greptile.com/docs/account/billing-seats>.
- `kask/docs/security/security-review-plan.md`; `kask/docs/research/refactor-architecture-plan-2026-12-10-d.md`; `AGENTS.md`; `DIVERGENCE.md`.
- Research runs: `59b9875706f0690b` (Greptile features/CLI), `8c5dfe48d818af3f` (baseline-review mechanism).