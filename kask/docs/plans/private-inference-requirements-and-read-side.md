---
title: "Private inference — D-2 requirements contract and the FR-4 read-side (M5) execution record"
audience: [operators, architects, developers, agents]
last_updated: 2026-12-01
version: "2.0.0"
status: "Active"
domain: "Private inference / MCP servers"
mds_categories: [domain, trust, lifecycle]
---

# Private inference — D-2 requirements and the FR-4 read-side (M5)

> **Merged 2026-12-01** from the two documents listed in §0: the D-2 functional
> requirements and the M5 recall/export-filters plan and its execution record.
> Both original paths are deleted; git history is the archive.
>
> **Current state (2026-12-01):** FR-3 (private-thread routing) and FR-4 (memory
> privacy) are in force and are cited by the code under those labels. FR-1,
> FR-2 and FR-5 (the kask-side serving stack) were superseded by operator
> ruling 2026-11-11 — private inference is served by the local Ollama or
> llama.cpp install through the editor's built-in providers; the live record is
> `DIVERGENCE.md` rows D9 and D100. The M5 read-side work **landed 2026-11-05**
> (Part B, §9 execution record); the corpus/media/kata-kanban stated limits
> stand as ruled (Part B, §4). No open operator decisions remain in this
> document.

## 0. Document map

- **Part A — the D-2 requirements contract.** What was required, per requirement,
  with its verification oracle and falsifier, plus PI rulings and the 2026-11-05
  store-separation amendment. FR-1/FR-2/FR-5 are superseded (kept for the record —
  the labels FR-3/FR-4 are cited by code).
- **Part B — the FR-4 read-side (M5).** The design of the recall/export
  filters, the routing plan, the adjudications, and the execution record of the
  approved M5-A implementation (2026-11-05).

### FR status at a glance (2026-12-01)

| FR | Subject | Status |
| --- | --- | --- |
| FR-1 | Provisioning lifecycle | **Superseded 2026-11-11** (serving stack removed; local Ollama/llama.cpp via the editor's built-in providers) |
| FR-2 | Secure connection profile | **Superseded 2026-11-11** (same ruling) |
| FR-3 | Routing, surfaced and PI-controlled | **In force, implemented** (D100; fixed routing set `PRIVATE_THREAD_LOCAL_PROVIDERS`; pinned) |
| FR-4 | Memory privacy invariants | **In force, implemented** (ingest + injector landed; store-split amendment 2026-11-05; read side landed 2026-11-05 — Part B §9) |
| FR-5 | Collaborative model selection | **Superseded 2026-11-11** (same ruling) |

## Part A — the D-2 requirements contract


- **Status (as of this merge):** folded into this document 2026-12-01. Originally revised after PI review — 2026-10-30; the three rulings (all three
  platforms in V1, single-user V1 with group access deferred, privacy boundary sounded
  out during the build) are folded in below. Companion deliverables: research
  syntheses (folded 2026-11-18 into `kask/docs/architecture/zed-host-architecture-plan.md` §22),
  architecture plan + kata record, and the point-of-view memo (historical
  pre-simplification plans in git history).
- **Form:** every requirement is a falsifiable outcome claim tied to a hKask principle
  (P1–P12, `kask/docs/architecture/core/PRINCIPLES.md`) or a charter value (V1–V8,
  `kask/docs/architecture/core/magnifica-humanitas.md`), with a **named verification
  oracle** and a **falsifier**. "Private by design" is used per its published anchor
  `dpv:PrivacyByDesign` (W3C DPV 2.3): "practices regarding incorporating data protection
  and privacy in the design of information and services."
- **Verification oracle:** each FR names the test or operator drill that adjudicates it. FR-4's read side was adjudicated by the M5 landing (Part B, §9); FR-3's routing pins live in the code and DIVERGENCE.md D100. FR-1/FR-2/FR-5 oracles are moot (superseded 2026-11-11).
- The standing test throughout: does this capability deepen the PI's seat at the bench
  (`kask/docs/architecture/core/co-research-environment.md`), or automate the PI out of
  it? Every FR answers it the same way: the MCP proposes and walks the PI through; the
  PI decides, holds the credentials, and owns the routing policy.

---

## FR-1 — Provisioning: a guided lifecycle, not a silent one

**Claim.** Through the `hkask-mcp-private-inference` guided intake, a PI holding provider
credentials can bring up and tear down a GPU instance on **any of the three supported
providers** (Runpod / Hetzner / ArubaCloud — all three in V1, PI ruling 2026-10-30)
running vLLM serving a PI-selected model set — and the intake **presents the three
platforms for comparison** (price, region, GPU catalog, connection profile) so that
selecting a platform is a designed step of the workflow, not a code path — where every
state-changing step (provision, deploy, teardown) executes **only after an explicit
approval input** that names provider, instance type, region, model set, and a priced
estimate, and each stage's outcome is verified before the workflow advances (the
build-corpus-pipeline intake model: bind identities, parameters and approvals at intake;
verify each stage before expansion; halt after three no-progress attempts).
Reference: `.agents/skills/build-corpus-pipeline/SKILL.md` Stage 0 + execution loop
(`kask/scripts/`-adjacent, cited as the internal reference model).

**Principle tie.** P2 — Affirmative Consent (default deny; state changes need explicit,
scoped, revocable consent); V4 — subsidiarity (the decision sits with the PI, the lowest
capable level); the charter test (guided, never silent).

**Oracle.** (a) Contract tests over the server's tool workflow with a mock provider-API
port, constructing the server **with the capability under test** (the mock provider
client; per the MCP test-protocol rule that capability-stripped constructors can only pin
degradation): a `provision`/`teardown` call without a bound approval fails closed with a
typed `failed_precondition` naming what is unbound; the approval record carries the
five-name binding (provider/instance/region/model-set/estimate); a stage gate refuses to
advance while its predecessor is unverified. (b) One recorded live drill per provider at
implementation acceptance — operator evidence attached to the FR, not CI.

**Falsifier.** Any provisioned instance with no approval record covering it; or any stage
transition with an unverified predecessor; or a cost-bearing action executed from an
agent-initiated call the PI never approved; or an intake that hardcodes one provider's
path while three are configured (the platform-selection pattern falsified).

## FR-2 — Secure connection, fail-closed credentials

**Claim.** A zed-kask session reaches the private inference endpoint only over a channel
meeting the requirements derived from R-1: TLS to the endpoint with certificate
validation; the vLLM surface restricted to its OpenAI-compatible `/v1` prefixes behind an
allowlisting front proxy (vLLM's `--api-key` is not a perimeter — research syntheses
F1.1); provider-cloud credentials resolve fail-closed (a missing credential is
`permission_denied` naming the env var, never a silent fallback); the vLLM endpoint key is
set via environment on the instance, never a CLI argument.

**Principle tie.** P2 (scoped credentials), P12 (accountable identity on every action);
`dpv:PrivacyByDesign` (protection built into the design, not added after); D5's
one-key-one-location discipline (credentials at their provider slot, injected from the
keychain through `build_mcp_server_env`).

**Oracle.** `private_inference_connection_verify` (the server's own probe tool) plus
tests: (a) the probe's TLS handshake validates the cert and a plaintext `http://` request
is refused; (b) non-`/v1` endpoints are unreachable from the client position (allowlist
pinned by an integration test against a local vLLM fixture behind the configured proxy);
(c) the credential-absent path returns the typed `permission_denied` naming the env var
(unit test over the resolve chain); (d) `VLLM_API_KEY` never appears in any generated
instance command line (source-structure pin over the deploy-template generator).

**Falsifier.** Any successful unencrypted or unauthenticated inference call path; any
credential-absent path that yields an empty result or a fallback rather than the named
`permission_denied`; a vLLM endpoint reachable on its unauthenticated surfaces.

## FR-3 — Routing: surfaced, PI-controlled, never silent

**Claim.** A thread marked private resolves its inference to the private leg — the local
`ollama` provider or the private cloud endpoint, per a routing policy owned by the PI in
settings; unmarked threads keep the current providers unchanged; the routing decision is
surfaced in-thread (at first private use and on policy change), and the agent/thread
cannot rewrite the policy or widen its own routing (the boundary is written by someone
other than the caller). When the private leg is unavailable, a private thread fails with
a typed, named error — it never silently falls back to a public provider.

**Principle tie.** P4 — Clear Boundaries (capability separation; authority attenuates,
never amplifies; a caller-supplied value is not a boundary — hence the policy lives in
PI-owned settings, not in thread-reachable state); P1 — User Sovereignty; P10.

**Oracle.** Cross-crate pin tests at the enforcement point (pinned to the exact file by
the kata record in the architecture plan): (a) a thread marked private whose resolved
model is not a private-leg model fails the test (private-thread→public-provider is
structurally impossible); (b) the unavailability path returns the typed error and never
a public fallback (mock-provider test); (c) the surfacing path renders the decision text
(unit pin) and the policy setter lives in the settings surface, not in a tool the thread
calls.

**Falsifier (global, also feeds FR-4a).** Private-thread content (prompt or memory)
reaching any public provider — observed in any test or live session.

## FR-4 — Memory privacy invariants, per surface

**Claim.** For every memory surface, content produced by threads routed to private
inference is marked private at ingest, excluded from non-private recall, and blocked from
public export paths. **Scope (PI ruling 2026-10-30):** V1 covers a single zed-kask
user; group membership and credential sharing are deferred, and the per-user vs
group-shared boundary is sounded out during the build (P7) — the initial marking keys on
the existing `owner_webid` field and no group abstraction is built before the build shows
one is needed. The stated V1 use — the PI interacting with the private cloud through the
Curator — makes the Curator context-injection path the primary recycling risk this FR
closes. The marking predicate extends the existing `Visibility` /
`AccessControl` model (`kask/crates/hkask-types/src/visibility.rs` — Private/Shared/Public
already exists on `HMem`) with a private-inference provenance attribute; no parallel
predicate is invented (P5.5: a new instance of an existing pattern consolidates it).

| Surface | Marking predicate | Recall filter | Export block |
|---|---|---|---|
| Curator h_mems (`hkask-memory`, ingest via `kask_bridge` `RealMemoryPort::ingest_turn` + curator tools) | `Visibility::Private` + provenance attribute recording private-inference origin; `owner_webid` (the existing field — V1 single-user, PI ruling) | Curator recall paths (`curator_federated_search`, `curator_semantic_search`, `curator_memory_recall`, the bridge's curator-scoped injector) exclude private-inference-marked rows from non-private recall contexts | No curator export path emits private-inference rows into a public path |
| Corpus chunks + embeddings (`hkask-mcp-corpus`) | Intake-bound corpus privacy policy marks chunk/entity rows and their embeddings | `corpus_query` filters private-marked corpora out of non-private query contexts | `corpus_export_bundle` refuses private-marked corpora into public export paths |
| Transcripts (`hkask-mcp-media`, educt) | Transcript record attribute set when the recording's thread was private | `educt_search_transcripts` / `layers_search` exclude private transcripts from non-private search contexts | `educt_export` (`corpus_text`) refuses private transcripts |
| Goal records (`hkask-mcp-kata-kanban`) | Goal attribute carried on the service record | The `curator:goal:<id>` recall row and goal index exclude private goals from non-private recall | Goal history exports refuse private goals |
| QA and export paths (`hkask-mcp-corpus`) | Dataset/export mark inherited from source corpus policy | QA retrieval filters private corpora | `corpus_ingest_qa` output and grounding bundles refuse private-marked corpora |

**Principle tie.** P11 — Digital Public/Private Sphere ("users … can explicitly control
what is private versus shared; visibility is consent-governed"); P2.1 — Shared vs Public
Visibility (the `Visibility` enum is the live classification; its consent gates are
explicitly OUGHT-not-implemented today — these filters are the first enforcement leg of
that OUGHT); P1; P6.1 (per-user data directories as isolation); V7 — the limit as
positive.

**Oracle.** Per-surface unit tests at each filter/ingest point, plus three named global
falsifier tests (cross-crate): **(a)** private-thread content in a public provider's
request — a marked thread's model resolution can never be public (joins FR-3); **(b)** a
public thread **or public Curator thread** recalling private memory — the named
enforcement path is the Curator context-injection seam (`kask_bridge`'s
`BridgeCuratorContextInjector` → `RealMemoryPort::recall_context_curator`) plus the
curator recall tools (`curator_federated_search`, `curator_semantic_search`,
`curator_memory_recall`): a recall in a non-private context returning a
private-inference-marked row fails the test, while a private-marked Curator thread (the
PI's stated use) can recall its private rows; **(c)** private memory in a public export
path — an export tool emitting a private-marked row fails the test. Each surface's test
constructs the store with the capability under test.

**Honest limits, stated.** (1) Confidentiality against a host-level attacker on the
private cloud instance is out of scope — no TEE exists at these providers (research
syntheses F1.6); the boundary is tenancy + transport + keys, mirroring P11.1's corrected
claim style (name the actual boundary). (2) Falsifier (a) is adjudicable at the routing
seam; a hypothetical MCP-tool-mediated exfiltration path (an agent deliberately posting
private content through a public tool) is a taint-tracking problem — P4.2 records that
information flow is **not gated** by decision; the FR's claim is routing and memory
invariants, not general taint control, and the plan says so rather than implying
otherwise.

## FR-5 — Collaborative model selection: the MCP proposes, the PI decides

**Claim.** The `private_inference_model_brief` tool guides a research process in which
candidate models for the PI's task profile are presented across five dimensions —
benchmarks, licensing, VRAM fit, context length, maintenance status — each dimension
carrying its source identity (research-run discipline; leaderboards are 2026-10 snapshots
and must be re-sourced at run time, never hardcoded); the PI's selection is recorded as
the decision record, and FR-1's intake binds provisioning to that recorded selection.

**Principle tie.** P8 — Semantic Grounding (claims traceable to sources; an unsourced
dimension is labeled, never blank); the charter test (PI decides); V4; V2 — truth as a
common good (the brief presents evidence, including license restrictions the PI may not
like).

**Oracle.** (a) Unit test: for any candidate the brief emits all five dimensions, each
either carrying a source citation or explicitly `not_checked` — a blank or fabricated
dimension fails; (b) FR-1's intake contract test asserts the approval record references
the PI's recorded decision (the join is pinned); (c) VRAM-fit arithmetic (weights ×
quantization + KV cache vs card memory) is deterministic and computed by the server, not
narrated by the model — pinned by property tests over the fit function.

**Falsifier.** A provisioned model set with no decision record; a brief dimension
asserted without a source or a `not_checked` label; a license restriction material
(usage-limiting license chosen for a deployment that violates it) and not surfaced by
the brief.

---

## Cross-cutting constraints (from `.rules`, binding all FRs)

Kask-side Rust under `kask/`; no `mod.rs`; `[lib] path` in `Cargo.toml`; per-variant
error classification (`not_found` naming the missing thing; `permission_denied` naming
the env var; closed-set `invalid_argument` naming valid values); `{"content": <value>}`
envelope responses via `unwrap_tool_envelope`; `AnyJsonValue` for arbitrary-JSON inputs;
no `unwrap()` in production code; settings defaults in `Default` impls only; **no
`*_enabled` toggles — the credential's presence is the toggle**; the canonical
`HKASK_DB_PASSPHRASE` chain via `hkask_mcp_server::server::resolve_db_passphrase`;
`write_credential` changes followed by `nudge_mcp_servers`.

## PI rulings (2026-10-30) — recorded; no open questions block the plan

1. **Privacy boundary scope — sounded out during the build.** The per-user vs
   group-shared boundary is deliberately not fixed in advance (P7 — evolutionary
   architecture). The initial marking keys on the existing `owner_webid`; the build's
   named probe points: the recall-filter implementation (does owner-keying suffice for
   the single-user case?) and the credential-set shape (would a group credential need a
   boundary construct?). No group abstraction is built before the evidence shows one is
   needed.
2. **All three platforms in V1 — the platform-selection pattern is part of the
   design.** The provider abstraction, the intake comparison surface, and the per-cloud
   connection-profile differences (RunPod Secure-cloud pods; Hetzner private network +
   mandatory TLS/overlay; Aruba dedicated K8s GPUs) are load-bearing, not incidental
   (PI: removing a platform removes a critical layer of complexity that belongs in the
   MCP design). Functional consequence: a workload moves platforms by a new intake,
   not a code change.
3. **Group membership deferred; V1 is a single zed-kask user.** The initial capability:
   one user sets up a private AI cloud, marks threads private (native or Curator), and
   interacts with it through the Curator — with the invariant that private memories are
   never recycled into context injection in public model or public Curator threads
   (sharpened falsifier (b) above). Group-membership and credential-sharing constructs
   are deferred, not deleted; the revisit point is the architecture plan's §10.

## Traceability

| FR | Research stream | Architecture module (plan §) | Oracle type |
|---|---|---|---|
| FR-1 | R-1 (F1.1–F1.7), R-2 (F2.1 control-plane shape) | `hkask-mcp-private-inference` workflow | Contract tests + live drill |
| FR-2 | R-1 (F1.1, F1.3, F1.7) | Connection profile + provider clients | Probe tool + integration fixture + unit pins |
| FR-3 | R-2 (F2.2, F2.3), R-3 (F3.2) | Routing hook (Seam A) + settings policy | Cross-crate pin tests |
| FR-4 | repo analysis (P2.1/P11) | Visibility extension + per-surface filters | Per-surface tests + 3 global falsifier tests |
| FR-5 | R-3 (F3.1, F3.3) | `model_brief` tool + decision records | Unit + property + join pins |
---

## Amendment 2026-11-05 — the FR-4 boundary's primary shape is store separation (operator ruling)

The PI ruled in-session (2026-11-05) that FR-4's primary boundary is a
**separate private curator memory database**, not row filtering alone:
content produced on privacy-marked threads writes to
`agents/curator/curator-private.db` (write routing at the bridge's ingest
seam, keyed on the producing thread's D100 mark — never caller-set); a
private-marked context's recall federates both stores; a public context
never touches the private store. The public DB — backups, exports, the
curator MCP server's tools — is clean by construction.

The `InferenceProvenance` mark (this doc's marking predicate, unchanged)
remains the routing signal and the in-store belt, recorded on rows inside
each store. Degrade-not-leak holds until a local embedding/classification
model serves the private leg: private chunks and private queries never
cross to the configured cloud models (stored/recalled keyword-only,
surfaced). Landed as D100's store-split leg (commit `fe9ab1f696`; pins in
the D100 DIVERGENCE.md register row). **The embedding half of that degrade
LIFTED (2026-11-05, the operator's local-ollama directive — D100 item 3):**
private chunks and private-context queries embed through a dedicated local
port bound to the ollama descriptor (default
`ollama/qwen3-embedding:0.6b`, the stores' 1024 width natively) — zero
cloud calls, semantic recall live for private content on the host recall
path; unwired (or the explicitly empty setting), the keyword-only degrade
persists, surfaced. The classifier half remains degraded, and the curator
MCP child's tool-side query embed still routes via the cloud IPC
(`curator_semantic_search`/`consult`/`curator_federated_search` embed every
query through the inference IPC regardless of call provenance) — the named
follow-up, evidence-cited in the item-3 change record. The FR-4 table's rows stand as
written for the surfaces the mark reaches; the M5 plan
(Part B of this document)
records the read side, the per-call `_meta` channel, and the off-axis
stated limits (corpus, media, goals — PI-approved).

Recorded as a dated amendment, not a silent edit of the committed D-2
text — the same form as the architecture plan's 2026-11-04 amendment.

## Part B — the FR-4 read-side (M5): design and execution record

> Folded verbatim (apart from this paragraph) from
> `private-inference-m5-recall-export-filters-plan-2026-11-05.md`, deleted in the
> same 2026-12-01 consolidation. The M5 read-side work was **approved and
> landed 2026-11-05** — see §9. The recall/export filters carry a 2026-11-11
> context note carried with this fold: private inference is served by the local
> Ollama/llama.cpp install through the editor's built-in providers; the live
> record is `DIVERGENCE.md` rows D9 and D100. FR-3 and FR-4 remain in force and
> are cited by the code under those labels.

## 1. Direction (kata step 1)

FR-4's falsifiers bind this design (requirements D-2, verbatim):

- **(b)** a public thread or public Curator thread recalling private
  memory fails — the named enforcement path is the Curator
  context-injection seam (`BridgeContextInjector` →
  `recall_context_curator`) **plus the curator recall tools**
  (`curator_federated_search`, `curator_semantic_search`,
  `curator_memory_recall`): a recall in a non-private context returning
  a private-marked row fails, while a private-marked Curator thread can
  recall its private rows;
- **(c)** private memory in a public export path — an export tool
  emitting a private-marked row fails.

Honest limits carried over unchanged: confidentiality against a
host-level attacker is out of scope; a tool-mediated exfiltration path
(an agent posting private content through a public tool) is taint
tracking — **not gated** (P4.2); this design enforces routing and
memory invariants, and says so rather than implying general taint
control.

## 2. Current condition (kata step 2) — the landed vs the open

### Landed and verified (cite-checked at draft time)

1. **The mark type.** `InferenceProvenance::{PublicProvider,
   PrivateInference}` (`kask/crates/hkask-types/src/visibility.rs:99-107`)
   with a fail-closed parse: a present-but-unknown stored mark reads as
   `PrivateInference` — privacy fails closed (V7); the legacy
   `DEFAULT 'public_provider'` backfill is honest history
   (`visibility.rs:125-140` — `kask/crates/hkask-types/src/visibility.rs`).
2. **The ingest stamping** (`2f8a5705a3`): the producing thread's
   routing state is the only source — `TurnRecord.inference_provenance`
   (`kask/crates/hkask-types/src/ports/memory_port.rs:44-56`), every
   chunk h_mem stamped on the write path; `memory_insert` inherits the
   cited evidence row's provenance (the request schema offers no field
   to claim — `kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:1145-1146`);
   distillation taints a batch private when any source chunk is private
   (`kask/mcp-servers/hkask-mcp-curator/src/distillation.rs:583-640`).
3. **The injector leg (falsifier (b), context-injection half).** The
   calling thread's D100 mark rides `inject_context(…
   private_context: bool)` from the turn loop
   (`kask/crates/kask_bridge/src/context_injector.rs:316-320`) into
   `recall_context_curator`/`recall_thread_curator`
   (`kask/crates/kask_bridge/src/memory.rs:729-748,757-776`), where
   both recall legs filter `inference_provenance == PrivateInference`
   rows out of non-private contexts **with surfaced exclusion counts**
   — an empty result must not read as "no memory found"
   (`kask/crates/kask_bridge/src/memory.rs:1258-1516@RealMemoryPort::recall_from`, `kask/crates/kask_bridge/src/memory.rs:1604-1690`). Pinned by
   `private_context_injection_recalls_its_private_rows` and the public-
   context counterpart (`kask/crates/kask_bridge/src/context_injector.rs:839`).

### Open (verified by grep at draft time — zero hits for provenance
handling outside the ingest/injector legs)

1. **The curator recall tools** (`curator_semantic_search` at
   `kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:399`,
   `curator_federated_search` at `:472`, `curator_memory_recall` at
   `:639`) take no caller-context signal:
   a public-marked session calling `curator_memory_recall` receives
   private-marked rows today. **Falsifier (b)'s tool leg is unadjudicated.**
2. **The export paths** (falsifier (c)): the recall/search tools'
   outputs are exports in the (c) sense and share the same gap; the
   corpus/kata-kanban servers carry zero `InferenceProvenance`
   references.
3. **The caller-context plumbing** — the load-bearing question: the
   curator MCP child is process-global (one stdio child serves every
   session), so the requesting thread's mark cannot ride the spawn env
   (the `HKASK_WEBID` pattern fits only process-global identity); it
   must be per-request and parent-set.

## 3. The caller-context plumbing (the one design decision that
gates the rest)

The MCP call envelope carries a protocol-level metadata channel:
`CallToolRequestParams.meta` (`_meta`, SEP-1319 — present in the
workspace's rmcp 3.8.0, on the `CallToolRequestParams` struct's
`meta` field — a cargo-registry file, cited structurally here; the
field is `Option<RequestMetaObject>` under `#[serde(rename = "_meta")]`),
set by the CALLER of the tool and
invisible to the tool's arguments. The two options:

- **M5-A (recommended): `_meta`-ridden provenance.** The zed-side
  dispatch (`McpRuntime::invoke`) sets
  `meta.inference_provenance` from the calling thread's D100 mark
  before every curator-server call; `hkask-mcp-server`'s dispatch reads
  it into the per-call `ServerContext`; the curator tools filter on it
  exactly as the injector does (private caller → private rows
  included; public → excluded, with the surfaced-exclusion discipline).
  Security: the stdio channel is the trust boundary (the same trust
  the spawn-time `HKASK_WEBID` rides) — the parent sets the mark, the
  agent never sees a field to claim it (the ingest side's no-field
  rule, applied to the read side). Cost: a small fork-owned protocol
  extension at both ends (both are kask crates — no upstream surface),
  plus one context read in `run_turn`'s dispatch path.
- **M5-B (the minimal alternative): tools are public-only in v1.** The
  three tools unconditionally exclude private rows (surfaced as a
  note); the injection seam remains the only private-recall path — the
  PI's private Curator sessions get their private rows via injection
  but cannot query them by tool. Zero plumbing; a real capability loss;
  the falsifier (b) tool leg passes on the public side only.

**Recommendation: M5-A.** The plumbing is small and entirely
fork-owned, and the PI's stated V1 use (a private-marked Curator
session working with private content) needs tool recall, not just
injection. M5-B is the fallback if the protocol extension is judged
not worth the surface.

## 4. The surfaces the mark does not reach in v1 (adjudications for the operator)

The D-3 M5 row lists four surface groups; the thread-routing mark
honestly reaches one and a half of them today. The rest derive from
content that is **not thread-routed**, and the requirements' honest
limits rule general taint tracking out of scope — so each needs an
explicit ruling, not a silent assumption:

1. **Corpus** (`corpus_query`, `corpus_export_bundle`,
   `corpus_ingest_qa` outputs): corpus passages and QA pairs derive
   from ingested documents and server-side model calls, not from the
   requesting thread's route. A private thread's *report* saved into
   the corpus is a tool-mediated flow (the excluded taint class).
   **Proposed v1 ruling:** corpus content is not on FR-4's
   thread-routing axis — no mark, no filter, recorded as a stated
   limit; a corpus-level privacy field (an intake-time mark on
   documents/bundles) is the future mechanism if you want it.
2. **Media** (`educt_search_transcripts`, `layers_search`,
   `educt_export`): transcripts derive from recordings — no routing
   axis exists at all. **Proposed v1 ruling:** same stated-limit
   record; an intake-time privacy field on recordings is the future
   mechanism.
3. **Kata-kanban goals**: goal records are operator-authored
   lifecycle artifacts; the assessment reads local artifacts, not
   thread routes. **Proposed v1 ruling:** not on the axis; stated
   limit.

If any of these three rulings is wrong for your intent, that surface
needs its own marking design (an intake field + filters) — a separate
engagement, sized per surface.

## 5. The falsifier test plan (per leg)

- **(b) tool leg, public side:** a `curator_memory_recall` call with
  `_meta.inference_provenance = public` never returns a private-marked
  row, and the exclusion is surfaced (never a silent empty).
- **(b) tool leg, private side:** the same call with the private mark
  returns the private rows (the positive control — the gate must not
  over-block).
- **(c):** every tool whose output emits h_mem-derived rows (the three
  recall/search tools; any future export tool) is pinned the same way;
  the surfaced-exclusion note is part of the contract.
- **The plumbing pin:** the agent-facing tool schemas expose NO
  provenance field (the no-field rule, pinned by a schema assertion),
  and a missing `_meta` value fails closed (public — the strictest
  read for recall: no mark claimed, no private rows shown; the child
  treats an absent parent signal as a public context).

## 6. Routing plan (steps, regions, gates)

| # | Step | Region | Gate |
|---|---|---|---|
| 1 | The zed-side `_meta` write: `McpRuntime::invoke` rides the calling thread's D100 mark on curator-server calls | Sem-D | a pin that the mark reaches the wire only parent-side (the request fixture asserts `_meta`; a schema assertion that no tool takes a provenance arg) |
| 2 | `hkask-mcp-server` dispatch: read `_meta` into the per-call `ServerContext`; absent → public (fail-closed for recall) | SD | the decode/parse pin over the closed set (the `visibility.rs` parse, reused — never a second parser) |
| 3 | The three curator tools filter on the per-call provenance with surfaced exclusions (the injector's pattern, one helper — no copy) | Sem-D | the (b) falsifier tests, both sides + the exclusion surfacing |
| 4 | `curator_federated_search`: the same filter over its memory leg (the sealed-source leg is corpus content — the §4 ruling) | Sem-D | the same pins over the federated path |
| 5 | The stated-limits records: FR-4's doc row + the corpus/media/kata sections gain the v1 rulings verbatim | Sem-P | operator checkpoint: approve or amend each ruling |
| 6 | DIVERGENCE.md: the M5 seam registration (the `_meta` provenance extension + the tool filters) | SD | the register's file list + pins in the same change |

## 7. Claim labels

| Claim | Mode | Force | Provenance |
|---|---|---|---|
| The ingest stamping and the injector filter are landed and pinned | IS | Evidence | `2f8a5705a3` + the cited file:line set (§2) |
| The curator tools return private rows to public callers today | IS | Evidence | grep: zero provenance handling at the three tools (draft time) |
| `_meta` exists as a parent-set per-request channel | IS | Evidence | rmcp 3.8.0's `CallToolRequestParams.meta` (SEP-1319) |
| The `_meta` leg never surfaces a private row to a public call | — | **Hypothesis** | not admitted until the (b) pins run |
| Corpus/media/goal content is off the thread-routing axis in v1 | OUGHT→ruling | Proposal | §4 — the operator's checkpoint, never a silent assumption |

## 8. Open items for the operator

1. **M5-A vs M5-B** — the `_meta` plumbing (recommended) vs
   tools-public-only v1.
2. **The three §4 rulings** — approve the stated limits for corpus,
   media, and kata-kanban, or name the surface that needs its own
   marking design.
3. **Implementation gating** — on approval this becomes an engagement
   of steps 1–4 + 6; step 5 is the rulings record.

## 9. Implementation record (2026-11-05, the approved M5-A execution)

The operator approved M5-A and the three §4 stated-limit rulings
("proceed as recommended"); steps 2–6 landed the same day.

- **Step 2 — the child-side plumbing** (`hkask-mcp-server`'s new
  `server/call_provenance.rs`): the per-call provenance task-local, the
  request-claim parser (ONLY the exact closed-set private string claims
  private — absent, null, non-string, or unknown values all read
  PUBLIC; fail-closed for recall, the request-direction mirror of the
  stored-mark parser's own fail-closed), the `with_call_provenance`
  test seam, and the `ProvenanceScopedService` decorator — a
  `Service<RoleServer>` wrapper that scopes the provenance from the
  tools/call request's `_meta` around the inner service, wired ONCE in
  `run_stdio_server` (every kask MCP server gets the M5 read side by
  construction, zero per-server edits). Pins:
  `absent_or_unknown_request_marks_read_public`,
  `the_exact_private_string_claims_private`,
  `the_scope_reaches_handlers_and_absence_reads_public`,
  `the_call_params_shape_parses_from_wire_json`.
- **Steps 3–4 — the curator tools**: the shared `call_admits` predicate
  + per-site surfaced exclusion counts. `exact_recall_leg` filters and
  surfaces `excluded_private_rows` (covers `curator_memory_recall`'s
  legs, `curator_consult`'s fallbacks, and
  `curator_semantic_search`'s degraded leg — the fallback filters too,
  degradation and the privacy boundary compose);
  `semantic_recall_fragments_for_vector` filters at the push loop and
  carries `excluded_private` on `SemanticRecall` (covers
  `curator_semantic_search`'s KNN leg, `curator_consult`, and
  `curator_federated_search`'s curator leg — the federated status's
  `reason` names the exclusions); the ontology leg filters the same
  way. Pins: `public_call_contexts_never_receive_private_rows`
  (falsifier (b), public side — the exclusion surfaced, never silent),
  `private_call_contexts_receive_their_private_rows` (the positive
  control — the gate must not over-block),
  `semantic_search_filters_private_rows_by_call_context` (the KNN
  path, both sides), `no_tool_request_exposes_a_provenance_field`
  (the no-field rule pinned at the SCHEMA surface — all four request
  types' JSON schemas expose no provenance property).
- **Step 5 — the rulings record**: the three §4 rulings stand as
  written (the operator's "proceed as recommended"): corpus, media, and
  kata-kanban content is not on FR-4's thread-routing axis in v1 —
  stated limits, with the intake-time privacy field as the named
  future mechanism.
- **Step 6 — DIVERGENCE.md**: D100's row extends with the M5 read-side
  sentence and the full pin list.
- **Step 1 — the zed-side `_meta` write** (landed 2026-11-05, two
  commits: the kask leg then the zed leg):
  `ToolCallEventStream` captures `calling_provenance` at construction from
  the calling thread's D100 mark (the D68 capture discipline — host-derived
  inside the dispatch update, never from tool input; un-tied test streams
  default `PublicProvider`); `KaskToolSource::invoke` carries it as an
  explicit host-set parameter; the governed runtime's
  `invoke_with_call_provenance` threads it into the request params —
  agent-driven calls stamp `_meta.inference_provenance` under the one-home
  key `hkask_types::META_INFERENCE_PROVENANCE`, while hkask-mcp's plain
  `ToolPort::invoke` path stays un-stamped (non-thread-routed callers keep
  the pre-M5 wire form; the child reads them public, fail-closed).
  Parent-side pins:
  `calling_provenance_is_captured_from_the_threads_d100_mark` (thread.rs),
  `kask_server_tool_passes_the_calling_threads_provenance`
  (context_server_registry.rs — with the input-spoof falsifier, the
  no-field rule's parent-side leg),
  `call_request_params_serialize_the_calling_provenance_meta` (the
  request-fixture wire pin, hkask-mcp),
  `from_private_flag_maps_the_d100_flag_both_ways` +
  `the_meta_key_is_the_exact_wire_spelling` (hkask-types). FR-4 falsifier
  (b)'s tool legs now compose end-to-end at the wire with the child-side
  pins (bc1170dcff unchanged) over the same serialized form — the interim
  strictest-default period closed: a private-marked thread's curator tool
  calls now read its private rows. The `:NNNN@sym` thread.rs/agent.rs
  citations in skills-and-composition.md and lisp-eval-dialect.md were
  re-anchored against the shifted tree in the same change.

**Hypotheses adjudicated:** H-M5.1 (a public call context never
receives a private row — corroborated on both the exact and semantic
legs); the falsifier (c) leg (export paths) is covered by the same
predicate over every fragment-emitting site — the three tools' outputs
plus consult are the h_mem-emitting surface in this server.
