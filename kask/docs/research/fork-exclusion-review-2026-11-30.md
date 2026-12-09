---
title: "Fork-Principles Review and Zed-Side Exclusion Proposals"
audience: [operators, architects, agents]
last_updated: 2026-12-04
version: "0.42.1"
status: "Active"
record_kind: "Decision register"
domain: "Cross-cutting"
mds_categories: [composition, trust, lifecycle]
---

# Fork-Principles Review and Zed-Side Exclusion Proposals

> **What this is:** the decision register for the 2026-11-30 doctrine shift —
> from *minimal divergence* to *minimal-cost divergence* — and the review of
> other Zed forks' principles (Zedless in particular) for zed-side
> eliminations worth adopting. §4's Z-series proposals were written before
> the same-day operator rulings; see **§0 Resolution** for what was executed
> (D118–D124), which of §4's dispositions were superseded, and what remains
> open. The rejections in §4.3 are recorded to prevent repeat proposals,
> mirroring DIVERGENCE.md's "Rejected Wu divergences" section.

## 0. Resolution (2026-11-30, same day)

The operator rulings D118–D124 executed a broad elimination program under the
adopted doctrine — broader in places than §4's proposals, and overriding two
of its retain dispositions:

- **Z1 → D121 (partial):** the Zed-cloud search provider
  (`crates/web_search_providers`) was removed; the `search_web` tool and
  `crates/web_search` were deliberately left intact to avoid patching
  `crates/agent` (D121's stated cost). Reopening that half is a new operator
  decision, not an oversight.
- **Z2 → D119 (partial):** six unused proprietary/subscription provider
  crates (`mistral`, `deepseek`, `opencode`, `x_ai`, `x_ai_subscribed`,
  `openai_subscribed`) were removed; the Zed Cloud LLM provider stack
  (`crates/language_models_cloud`, `crates/cloud_llm_client`, provider
  `cloud.rs`) remains, with Z2's free-tier trade-off still open.
- **Superseded retains:** §4.3's `crashes` retain was overruled by **D120**
  (Sentry/minidump plumbing removed) and its `onboarding` retain by **D123**
  (Zed onboarding + Help-menu promos removed) — removal as a *value*
  decision (privacy, audit surface), the case §1's cost model reserves for
  operator judgment.
- **Realized as designed:** §4.3's deferred structural telemetry option landed
  as **D122** — an inert upload sink in `crates/client/src/telemetry.rs`
  (Ned pattern) that keeps `telemetry`/`telemetry_events`/`hang_telemetry`
  intact for D89 while suppressing all outbound uploads.
- **Beyond §4:** **D118** removed the AWS Bedrock stack (`bedrock`,
  `aws_http_client`) — not flagged in this review — and **D124** added the
  banned-crate denylist CI gate (`kask/scripts/check-banned-crates.sh`)
  that now enforces all 26 operator-deleted crates stay deleted.
- **Held:** `feature_flags` (49 files) remains rejected by cost, untouched,
  as §4.3 predicted.

## 1. The doctrine shift (minimal → minimal cost)

- **Old question:** "can we avoid diverging?" — divergence counted by seams,
  and the smallest seam won by default.
- **New question:** "does this divergence's user-visible value justify its
  recurring maintenance cost?" — divergence is welcome when it pays rent.
- **The cost model (what "cost" prices):**
  1. Additive `kask/` code and new zed-kask-side crates: upstream never
     touches them → ≈ zero cost per merge.
  2. Untouched upstream crates (no fork edits inside): they merge clean →
     ≈ zero cost per merge. A crate's mere existence costs nothing at merge
     time — removing one is a *value* decision (privacy, attack surface,
     build time, duplicate tooling), not a cost decision.
  3. Edits inside upstream files: cost ≈ (upstream churn in that file) ×
     (re-application effort). A small guard in a hot upstream file can
     outprice a large feature in a cold one.
  4. Whole-crate/surface removals: bounded — paid once as a removal record
     plus a cheap re-delete at each merge (the D90/D114/D116/D117 class).
- **Where the doctrine lives now:** the DIVERGENCE.md header and
  Status-at-a-glance; the `upstream-rebase` skill's Step 0 per-seam decision
  (every retire/simplify/retain call is now priced by recurring cost); this
  register for *proposed new* divergences.

## 2. What the leading forks hold, and what transfers

Evidence: research runs `c04a2576efc84956` (fork landscape, 2026-11-30) and
`86d0c5cc6e9e4626` (fork principles). Star counts observed 2026-11-30.

### Zedless — the closest principled sibling (old-school fork 1,279★ archived; current patch-overlay repo 65★)

Principles (README, old-school-zedless, superseded by the current repo's):

1. **No reliance on proprietary cloud services** — components that strictly
   rely on non-selfhostable cloud services are removed.
2. **No spyware** — telemetry and automatic crash reporting are removed.
3. **BYO infrastructure** — network-service features take a configurable
   provider, carry no "default providers" list, and are disabled by default.
4. **No CLA.**

**The mechanism lesson is bigger than the list:** Zedless abandoned its full
fork (archived June 2026 as "(old variant)") for ast-grep patch scripts
"to keep up with the fast pace of upstream development." Divergence cost is
re-application effort against upstream churn — which is exactly the
minimal-cost thesis, demonstrated externally. Their exclusion *list* maps
almost one-to-one onto what zed-kask has already done or deliberately
defaulted off (§3); their *cost anatomy* is the transferable part.

### Gram — subtraction by ideology (Codeberg, 1,744★)

Manifesto: no AI, no telemetry, no proprietary server component or
"collaboration", no CLA, no ToS, no subscriptions, no automatic
installation/updates; hard fork, GPLv3; also published a PSA that Zed's
extension sandboxing was broken before Gram 3.4.0 (extensions could download
and run executables).

- **Aligned:** value-by-subtraction (hKask P5), no telemetry/collab/auto-update, license hygiene.
- **Anti-aligned:** Gram bans AI and agents outright — it deleted the agent
  stack. For zed-kask that is precisely the **W4 operator rejection**
  (2026-11-30): the agent panel *is* the platform. Gram's direction is a
  boundary marker, not a direction to borrow.
- **Lesson:** hard-fork subtraction is viable only if you accept permanent
  upstream isolation. Gram pays it deliberately; zed-kask's whole design
  (tracked fork, named seams) exists to not pay it.

### Wu — the productized fork (863★, detached, `fork: false`)

Fast, native editor/agent workspace; detached from GitHub's fork network —
product identity over mergeability, paying full manual upstream absorption.
The W-series rulings already encode what transfers: **W1 adopted** (D117
copilot/codestral removal), **W2 adopted** (D116 ai_onboarding/feedback
removal), **W4 rejected** (agent/agent_ui replacement; `vim`, `audio`,
`edit_prediction*` stay).

### Glass — the cautionary tale (Glass-v1 910★ archived; v2 = "complete rebuild")

Glass v1 was a Zed fork product; the current app is a from-scratch rebuild
and the org now maintains its own `gpui`. Unpriced divergence accumulation
ends in an expensive rewrite — the outcome the minimal-cost doctrine exists
to avoid. D90's collab removal is the same instinct applied early, while the
seam was still cheap.

## 3. Zedless's four exclusions, reviewed against zed-kask's own state

1. **No proprietary cloud reliance — partially adopted, deliberately bounded.**
   Already removed: real-time collab/calls/LiveKit/channels (D90), GitHub
   Copilot + Codestral providers (D117), and private threads already exclude
   the Zed cloud provider (D100). **Not adopted:** the Zed *account* stays —
   P12 makes it the host identity source, and the 2026-10-02 correction
   reverted "accountless fork" divergence as invented (D88 precedent).
   Identity is kept; proprietary *capability* surfaces are the candidates
   (Z1, Z2 below).
2. **No spyware — satisfied at the defaults layer, and that is the ruling.**
   `assets/settings/default.json:1739-1748` ships `telemetry.diagnostics:
   false` and `telemetry.metrics: false` with the fork comment ("noise on
   Zed's dashboards and a minor information leak for the user"); crash-report
   upload is gated by the same `diagnostics` flag (the setting's own
   comment: "Send debug info like crash reports"). Structural crate removal
   is *not* proposed: `telemetry`/`hang_telemetry` are load-bearing for D89's
   durable local hang-incident record
   (`crates/zed/src/reliability/hang_detection.rs:92` —
   `HangTelemetry::new(startup, telemetry::send_event)`), and crates we never
   edit cost ≈ nothing at merge time. **Zedless deletes; zed-kask
   defaults-off and keeps — a deliberate cost-based divergence from
   Zedless, not an oversight.**
3. **BYO infrastructure / no default providers — already kask practice.**
   KaskSettings, `INFERENCE_PROVIDERS` with user-owned keys, D5's single
   keychain namespace, and network features behind explicit settings. One
   known, operator-ruled deviation from the Zedless rule: D69's DeepInfra
   `openai_compatible` pre-seed in `default.json` is exactly the "default
   provider" Zedless forbids — retained because the operator uses DeepInfra.
   Recorded here as the standing deviation, not a proposal.
4. **No CLA — already true.** Nothing to do.

## 4. Proposed zed-side eliminations (Z-series)

### 4.1 Z1 — remove the native Zed web-search stack (`search_web`)

- **What:** `crates/web_search`, `crates/web_search_providers` (including its
  `cloud.rs`), `crates/agent/src/tools/web_search_tool.rs`, the production
  registration `self.add_tool(WebSearchTool)` at
  `crates/agent/src/thread.rs:3104` (import at `:9`), the `"search_web":
  true` entries in all three default profiles
  (`assets/settings/default.json:1327,1363,1367`), the tool-permissions
  settings arm (`crates/settings_ui/src/pages/tool_permissions_setup.rs:313`
  and `:1391`), the `tools.rs` mod/re-export (`crates/agent/src/tools.rs:42,255`),
  and the workspace members.
- **Evidence:** the tool is registered and enabled in every default profile,
  and its runtime depends on Zed's proprietary cloud client —
  `crates/web_search/src/web_search.rs:4` imports
  `cloud_llm_client::WebSearchResponse`. It duplicates the governed research
  server's `web_search` (run-ledgered, RRF across user-keyed providers, D5
  keychain discipline) — a second search credential/dependency surface for
  the same capability. Observed in this session's live Z-K agent surface:
  the research server's `web_search` is the visible tool; the native
  `search_web` is not, despite its profile entries — the removal PR should
  confirm the visibility/availability gating before cutting.
- **Alignment:** Zedless principle 1 (a component strictly reliant on a
  non-selfhostable cloud service) + P5 (duplicate surface) + D5 credential
  consolidation.
- **Cost:** bounded removal, D117-class — one removal record plus re-delete
  per merge. It also removes a currently-churning upstream surface (web
  search is under active upstream development) from every future merge.
- **Disposition: proposed for adoption — operator ruling required.**
  *(Resolved: the Zed-cloud provider half executed as D121; the tool half
  deferred by D121's cost ruling — see §0.)*

### 4.2 Z2 — remove the Zed-billed LLM provider cluster

- **What:** `crates/language_models_cloud` (the `Zed` provider;
  `ZED_CLOUD_PROVIDER_NAME` at `crates/language_models/src/provider/cloud.rs:18`
  and `:32`), `crates/cloud_llm_client`, the `x_ai_subscribed` and
  `openai_subscribed` provider modules
  (`crates/language_models/src/provider.rs:21,27`;
  `crates/language_models/src/language_models.rs:30,35`), and their
  settings-UI surfaces. With Z1, this orphans `cloud_llm_client` entirely.
  `cloud_api_client`/`cloud_api_types` remain (onboarding, account UI).
- **Evidence:** Zed-Pro-resold models require a subscription the platform
  does not use; private threads already exclude the Zed cloud provider
  (D100's `PRIVATE_THREAD_LOCAL_PROVIDERS`); the D93 fake-credential test
  seam and the D83/D49 seam edits live inside these crates.
- **Alignment:** Zedless principle 1; P5.
- **Cost:** bounded (D117 is the provider-removal precedent), and it *retires
  existing fork seams* (the D83/D49 cloud edits and D93's test seam) — a net
  recurring-cost reduction that shrinks the D36/D83 rebase surface.
- **Counter-value (the honest reason to keep it):** the zero-configuration
  free tier — a fresh zed-kask install with a Zed account and no API keys
  can still chat. Removing it makes user-key configuration the only path.
  That is a product decision, not a cost decision.
- **Disposition: operator decision** (lean remove — the operator's own flow
  is OpenRouter/DeepInfra/RunPod/Ollama — but the free-tier trade-off makes
  this the operator's call, not a cost ruling).
  *(Partially resolved: the six standalone provider crates removed under
  D119; the Zed Cloud LLM stack remains open — see §0.)*

### 4.3 Considered and rejected by cost or by prior ruling (do not re-propose)

- **`feature_flags` removal** — 49 files reference it
  (`grep -rln "feature_flag" crates --include="*.rs" | wc -l` = 49);
  unsigned sessions get defaults, so the server-control surface is idle for
  the un-signed case, and removal cost ≫ value. **Rejected by cost.**
- **`crashes` removal** — local minidump evidence has live diagnostic value
  (the D89-adjacent incident stream), upload is already gated off by
  `telemetry.diagnostics: false`, and the crate carries no fork edits →
  ≈ zero merge cost. **Retain.** *(Superseded same-day: removed under D120.)*
- **`onboarding` removal** — first-run keymap/theme/basics modal; zero fork
  edits → ≈ zero merge cost; mild value for fresh installs (its
  `cloud_api_types::Plan` import only renders the signed-in user's plan).
  **Retain.** *(Superseded same-day: removed under D123.)*
- **`github_releases` removal** — load-bearing tooling downloader (DAP
  adapters, ESLint, agent-server store, extension host): BYO-infra aligned,
  not cloud-slop. **Retain.**
- **`vim`, `audio`, `edit_prediction*`, replacing `agent`/`agent_ui` with
  Wu's harness** — the W4 operator rejection (2026-11-30) is binding.
- **Account sign-in removal** — P12 host identity; the 2026-10-02 D88
  correction is binding.
- **Structural removal of `telemetry`/`session`/`system_specs`** —
  default-off + D89 dependency ⇒ cost > value today; revisit only if a
  privacy audit names the upload path as a live leak.

### 4.4 Audit notes (no proposal; watch at the next upstream-rebase Step 0)

- `eval_cli` / `edit_prediction_cli` — upstream eval harnesses as standing
  workspace members; D80 exists *because* eval_cli must compile in scoped
  runs, and D56 covers their build scripts. If the fork never runs
  upstream's evals, their bounded removal would retire D80's eval_cli
  pairings and D56's entries — a cost-simplification to price during the
  next rebase, not now.
- `cloud_api_client` / `cloud_api_types` survive Z2 (onboarding + account UI).

## 5. Standing obligations if Z1/Z2 are ruled in

Each becomes a removal record of the D90/D114/D116/D117 class: a DIVERGENCE.md
row with DELETED/STRIPPED columns, a per-merge re-delete obligation, and the
pin pattern from D117 (`test_keymap_assets_only_bind_registered_actions` +
`cargo check -p zed -p language_models -p …`).

## 6. Sources

- **In-repo (authoritative):** `DIVERGENCE.md` (header doctrine, Status at a
  glance, D90, D91, D92, D93, D100, D114, D116, D117, Rejected Wu
  divergences, Upstream-sync runbook);
  `kask/docs/architecture/core/PRINCIPLES.md` (P5, P12);
  `assets/settings/default.json:1739-1748`;
  `crates/zed/src/reliability/hang_detection.rs:92`;
  `crates/zed/src/main.rs:24,284,478,1417`;
  `crates/agent/src/thread.rs:9,3104`; `crates/agent/src/tools.rs:42,255`;
  `crates/settings_ui/src/pages/tool_permissions_setup.rs:313,1391`;
  `crates/language_models/src/provider.rs:21,27`;
  `crates/language_models/src/language_models.rs:30,35`;
  `crates/language_models/src/provider/cloud.rs:18,32`;
  `crates/web_search/src/web_search.rs:4`.
- **External (research runs `c04a2576efc84956`, `86d0c5cc6e9e4626`):**
  Zedless old-school and current READMEs (github.com/zedless-editor);
  Gram README + manifesto (codeberg.org/GramEditor/gram); Wu
  (github.com/dstrml/wu); Glass-HQ repos; HN reception via Algolia.
