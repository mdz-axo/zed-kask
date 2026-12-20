---
title: "Ardia Browser Agent Integration — Option A Findings and Recommendations"
audience: [operators, architects, developers, agents]
last_updated: 2026-12-19
version: "1.4.0"
status: "Proposed"
domain: "Ardia / native agent integration"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# Ardia Browser Agent Integration — Option A

**This is a plan only, not an implementation record. Implementation is not yet authorized.**
EVAL is a conditional documentation/design pass, not permission
to enable browser capability. GATES remains open. Nothing in this report
authorizes T01, a browser launch, public navigation, or page-content return.
The terms `BrowserPort` and `BrowserAuthority` below name proposed contracts,
not existing implemented types.

## 1. Executive summary and recommendation

Retain **Option A: a narrow native, foreground browser port**, rather than
exposing Ardia's CLI/MCP or raw engine to agents. Subject to the assigned D5
lower-level-crate comparison, place `BrowserPort` and its signature types in
`crates/agent`, with its implementation in `crates/ardia_browser`. Retain the
concrete `AppCoordinator` alongside the existing host's engine. This keeps
the agent-facing interface narrower than its implementation, following the
deep-module and explicit-API design references, not an assertion that the
proposed interface has already passed their gates.[^ousterhout][^rust-api]

The existing dependency direction rules out adding `agent -> ardia_browser`:
`crates/ardia_browser/Cargo.toml:16-18` already depends on `agent` and
`agent_ui`. The current hosted startup is also not a safe automation profile:
`crates/zed_ardia_host/src/lib.rs:200-223` uses a persistent `ardia-browser`
data directory and opens `https://example.com` with no explicit profile.
Do not reuse that startup unchanged for agent work.

R1 is deliberately limited to separately gated status/open/read/snapshot/close
operations, separate root/child profiles, host-derived authority, fresh
confirmation, bounded untrusted evidence, and tracked cleanup. It is not R2
browser driving. Preserve this start sequence:

**Corrected plan and fixture designs → EVAL → GATES → T01.**

This handoff consolidates findings; it does not replace the operative artifact
package identified in §8. The operator retains navigation/action decisions
and the veto; the proposed tools must expose evidence and limits rather than
silently borrowing personal browsing state.

## 2. What Ardia's agents, CLI, MCP, and plugins mean

Ardia's public description says “Zero built-in AI — bring your own agent,”
and its CLI page identifies Claude Code, Codex, and shell agents as callers.
In that documented architecture, “agents” means **external coding agents or
harnesses**, not a native Ardia multi-agent runtime. This is a claim about the
documented integration, not proof that no other upstream experimental runtime
exists.[^ardia][^cli-site]

The Command Line manual's **Process model** states that each `ardia browse`
session has a background daemon owning the CDP connection, refs, opened tabs,
and mouse state; clients communicate with it over a Unix socket. Its documented
session-tab bookkeeping can re-adopt tabs after Ardia restarts. **That behavior
is not the approved Option A restart policy** and must not be imported into
this driver.[^cli-manual]

The inspected upstream MCP entry point describes `ardia mcp` as a server on
stdin/stdout, using newline-delimited JSON-RPC or Content-Length framing,
driving the browse daemon. Its `mcpMain` calls `serveStdio` with `process.stdin`
and `process.stdout`. This is **stdio MCP, not an MCP network listener**;
the underlying daemon/CDP transport is a separate matter.[^mcp-index]

Its tool definitions expose:

| Upstream tool | Inspected surface | Option A disposition |
| --- | --- | --- |
| `browser_repl` | Persistent JavaScript REPL, evaluation, navigation, click/fill, screenshots, active-tab attachment | Do not expose or wrap as the R1 agent boundary |
| `browser_act` | General browse command, CDP, cookies/storage, profiling and other DevTools commands | Do not expose or equate with R1 read/open tools |

These broad tool schemas and stdio transport are **not the Option A permission
sandbox**. They do not establish this plan's caller, operation, provenance,
sensitive-sink, or fresh-confirmation controls. Upstream has its own controls;
the finding is that their presence does not prove the approved zed-kask
contract. `tools.ts` explicitly describes driving the user's tabs/logins, and
`server.ts` includes active-tab probing/selection, unlike this R1's exclusions.[^mcp-tools][^mcp-server]

The **official Command Line plugin** is Ardia's bundled CLI program, distinct
from writing a custom Ardia plugin. Its README describes the official/always-on
program and control permission, says it runs as the user outside Ardia's
sandbox, and says it has no helper, page, or tools. The plugins repository also
documents settings-oriented `plugin.json` add-ons. **No custom plugin is needed
for Option A**: the recommendation uses the existing embedded host and native
agent seam, not the official CLI or a new plugin.[^plugins][^cli-plugin]

Upstream source inspection is pinned to plugins commit
`bd99f13071b797561003d461d0278063314e2398` for MCP code citations. The manual
and product pages are moving documentation, inspected on 2026-12-18. They do
not prove behavior of the locally vendored Ardia revision or any runtime.

## 3. Findings in the zed-kask tree

The following are source findings, not new runtime acceptance. The engine API
is an implementation surface; narrow APIs must not imply thread-safety or
permissions that their signatures do not provide.[^rust-api]

| Finding | Current repository evidence | Consequence |
| --- | --- | --- |
| Dependency cycle | `crates/ardia_browser/Cargo.toml:16-18` depends on `agent` and `agent_ui` | Put the proposed port/signatures on the agent side; do not reverse the dependency |
| Host already carries engine | `crates/ardia_browser/src/ardia_browser.rs:39-79` stores `Arc<dyn BrowserEngine>` and derives page identity from host/store state | Reuse the host seam, not a new CLI/CDP bridge; raw engine access is not the agent API |
| Owner-thread affinity | `vendor/ardia/crates/ardia-engine/src/desktop.rs:1722-1727` stores an owner `ThreadId` and a thread-affinity marker; `vendor/ardia/crates/ardia-engine/src/lib.rs:60-62` declares `BrowserEngine` without `Send`/`Sync` supertraits | Treat the engine handle as foreground/owner-thread-bound, not a `Send + Sync` service; `Arc` alone supplies no such guarantee |
| Persistent hosted startup | `crates/zed_ardia_host/src/lib.rs:200-223` uses persistent data, `profile: None`, and `https://example.com` | T01 needs a fresh isolated path/profile, no restore and `url: None`, not the current startup defaults |
| Linux coordinator retention now exists | Current shared-tree startup clones the coordinator and supplies `.with_coordinator(...)` at `crates/zed_ardia_host/src/lib.rs:240-245`; the adapter holds a private Linux `Option<Arc<AppCoordinator>>` and setter at `crates/ardia_browser/src/ardia_browser.rs:41-64` | Reuse and review this existing retention/lifetime path; do not add duplicate retention. This concurrent source change is not an agent port or authority proof |
| Lifecycle is more than raw engine calls | `vendor/ardia/crates/ardia-app/src/coordinator/closing.rs:213-224` asks before leaving; `vendor/ardia/crates/ardia-app/src/coordinator/closing.rs:338-347` rechecks the pages being closed | Preserve coordinator lifecycle and before-unload policy rather than bypassing them with raw close calls |
| Engine is too broad | `vendor/ardia/crates/ardia-engine/src/lib.rs:255-256` exposes `evaluate_js`; `vendor/ardia/crates/ardia-engine/src/lib.rs:301-308` exposes DevTools calls/layout | Do not delegate the raw engine or arbitrary command strings to models |

**Precision on thread safety:** the inspected trait object supplies neither
`Send` nor `Sync` guarantees, and the concrete desktop owner marker prevents
cross-thread ownership transfer. This is sufficient to reject a background
`Send + Sync` driver design. It is not a compiler-checked assertion in this
session that every concrete backend independently implements neither trait.

**Current capability boundary:** `DIVERGENCE.md:172` (D139) says agents receive
no ambient page access or browser-driving capability. Murmur is a user-driven
sanitized composer-insertion path, not the proposed agent read API. D144 at
`DIVERGENCE.md:176` records unresolved real-engine DevTools, JavaScript,
visual-content and Murmur evidence gaps. D144 also records prior separately
authorized launches: this report does not erase that history or count it as
R1 acceptance. No such launch was performed in this documentation pass.

## 4. Recommended architecture and enforcement boundary

The following is **future state**, conditional on GATES and the assigned D5
comparison, not implemented wiring. A smaller interface should hide lifecycle
complexity without exporting the entire engine.[^ousterhout][^rust-api]

```mermaid
flowchart TD
    A[Agent or Curator caller]
    B[Agent-owned native tool shell]
    C[Host-derived BrowserAuthority and operation decision]
    D[Foreground BrowserPort in agent]
    E[Implementation in ardia_browser]
    F[Retained AppCoordinator]
    G[ArdiaBrowserHost engine on owner thread]
    H[Isolated profile and owned tab]
    I[Bounded UntrustedExternal evidence]
    J[Classification and destination controls]
    A --> B --> C --> D --> E
    E --> F --> G --> H
    H --> I --> J --> A
```

- **Port:** agent-owned foreground `BrowserPort` and typed signatures in
  `crates/agent`; implementation in `crates/ardia_browser`, using
  `ArdiaBrowserHost.engine` plus retained concrete `AppCoordinator`. Keep
  engine/runtime details out of the model-visible interface. The current Linux
    host already retains the concrete coordinator; preserve/reuse that path,
    rather than creating duplicate retention. Do not add a
  leaf crate or relocate Murmur without the additional-consumer justification
  required by D5.
- **Tools:** `ardia_browser_read` covers status/read/snapshot;
  `ardia_browser_open` covers open/close. Both begin **model-unoffered and
  direct-dispatch-denied for every caller**. Tool exposure never enables all
  operations. `ardia_browser_act` is a separate, unauthorized R2 successor.
- **Authority:** host-issued `BrowserAuthority` generations are revalidated
  at offer, dispatch, after input/approval, before every engine effect, and
  before content return. Model-supplied grants do not confer authority.
  Capability grants, approval grants and per-operation native decisions are
  distinct contracts. Bind ownership and refs to run/thread/tab and relevant
  navigation/document/frame/snapshot generations; reject rebound identities
  and role/name fallback.
- **Isolation and lifecycle:** separate data directories/profiles for each
  concurrent root or child; no shared live tenancy. The pre-launch cleanup
  manifest persists operation intent **before dispatch**. It carries opaque
  owner/run/profile/tab/operation and terminal-receipt metadata, never page
  content or credentials. Same-run late replies remain tracked. A full panel
  restart creates a fresh run/profile; old manifests support only manual
  cleanup, never adoption or resumed authority/receipts.
- **Strict D4:** classification and destination controls precede the first
  callable content operation; missing marks or unclassified operations fail
  closed. Cover model requests, raw outputs, UI, history, logs/audit, memory
  and child boundaries. Use the versioned sensitive-sink catalog; its existing
  ratified inventory and proposed browser-specific extensions must not be
  conflated with implemented enforcement.

The catalog covers shell/subprocess, out-of-root file writes, network egress,
credentials/keychain, destructive gallery/Git/kanban changes, Nostr signing or
publication, wallet operations, goal closure/correction and skill/template
installation. Browser extensions add navigation/committed origin, page-content
return, input/forms, downloads/uploads/private windows/active-tab borrowing,
eval/CDP/secret services, close/cleanup and child delegation. Excluded sinks
remain excluded, not silently enabled by displaying an approval prompt.
The catalog's pure approval predicate is explicitly **not proof of a live
enforcement point**. CP4 must prove that coverage.[^nist]

## 5. Operator decisions to preserve

These are the approved package's rules, **not runtime observations**. The
approval/evidence distinction is essential to a secure-development handoff:
a design review cannot stand in for implementation verification.[^nist]

| Decision | Binding scope for this plan |
| --- | --- |
| A3 / D4 | A3 withdrawn; D4 strict. No observe-only waiver. Missing provenance marks and sensitive-sink gaps block content |
| D12 | No automatic recovery after a full panel restart; start fresh, show manual cleanup, never adopt old tabs or continue old receipts |
| D6 | Status uses ordinary permission; open requires a fresh exact-target/origin decision; **every R1 read, snapshot and model-initiated close requires fresh confirmation**, with no scoped-approval exception. Internal cleanup alone uses original ownership authority |
| D1 | Separate profiles/data directories for concurrent roots and children; shared live tenancy unauthorized |
| D7 / CP3 | No public-network open before CP3; earlier work is blank-only or a named contained loopback fixture with independently disabled external egress |
| D4 / CP4 | No general page/AX content capability or public release before CP4. T08/T09 bounded fixture evidence is solely for independent evaluation after operation gates and control-first ordering, not general release |
| D2 / D9 | Intended root exposure first; ordinary children need host-derived default-deny grants; durable children need introspectable read contracts; private/restricted/compact contexts remain denied. Browser-specific private-parent denial does not authorize blocking all ordinary siblings |
| D10 | No R2 click/type/input, screenshots, arbitrary eval/CDP, cookies/storage/auth, personal active-tab borrowing, downloads/uploads, private windows or Nostr publishing |
| A7 | Corrected plan and fixture designs → EVAL → GATES → T01; EVAL adds no execution authority |

**Numeric homework stays with implementation.** D11's conservative starting
guards are uncalibrated limits, not measured SLOs: one owned tab per thread,
two editor-wide browser sessions, one in-flight operation per tab, ten browser
operations per turn, 30-second operation timeout, five-minute session timeout,
64 KiB raw capture, 32 KiB model-facing projection, 256 KiB persisted history
per operation, and seven-day metadata-only receipt retention. Reuse existing
`ResourceLimits` only where semantics match; apply the stricter root/durable
limit, never a widening union. T04 must expose every default and the current
composition in `browser_status`, including changed-limit fixtures. Exactly
one terminal receipt per operation is required; no silent retries of uncertain
effects. These are approved design defaults, not already-enforced behavior.

## 6. Verification status and residual risk

Keep document review, mechanical graph validation, implementation tests and
runtime acceptance separate; none substitutes for the next evidence class.[^nist]

**Prior recorded work, not rerun by merely citing it:**

| Evidence | Recorded result and limitation |
| --- | --- |
| EVAL | Fresh technical and human-factors evaluators conditionally passed the documentation/design; both confirmed their tracked findings closed. Fresh sessions, not a cross-model independence claim |
| Graph | Corrected `check-graph.sh`: `graph ok: 32 nodes; acyclicity and declared depths verified`. An earlier checker bug produced `unknown dependency: 0` and was fixed; that failure remains in the record |
| JSON | `jq empty` passed for `corrected-graph.json` and `fixture-manifest.json` |
| Artifact hygiene | `bash kask/scripts/check-skill-artifact-hygiene.sh` recorded rc=0 |
| Layout audit | `bash kask/scripts/audit/zk-data-layout-audit.sh` recorded rc=0 **with many pre-existing findings**, not a clean bill. Adding this run's manifest removed its missing-manifest finding; other findings remained |
| GATES | Open/start-blocking. The previous session lacked `lisp_eval`, `render_template`, `mcda_weight_score` and LSP tools |

The prior results are in `evaluation-record.md`, `technical-confirmation.md`
and `human-factors-final-confirmation.md` in the package indexed in §8.
Their confirmations close design findings, not runtime risks. Tool availability
must be reassessed in the executing session; the prior absence is not a claim
that these tools can never be used.

**Not established:** PMB/TB/CG/DM/ESS/IR/MCDA/PS/PC/FAL/SA/CR as applicable,
scoped compiler/clippy/LSP gates, security probes with known-positive controls,
build/test/runtime gates, actual profile isolation, complete egress/request
enforcement, sensitive-sink coverage, real Curator prompts and cancellation,
or real-engine acceptance. No browser launch, browser public-network access,
page-content return or external-provider review was performed for this Option A
documentation pass. Reading public primary-source documentation to compose
this report is not a browser-driver acceptance run.

Residual risks are concrete: the current startup is persistent and navigates;
engine affinity and coordinator semantics constrain execution; transport/tool
exposure can bypass an offer-only filter; request classes need independently
observable enforcement; ownership does not itself isolate profiles; provenance
must survive every content destination; uncertain close/cancel outcomes need
honest tracking. Each needs its assigned evidence, not a stronger adjective
in the report. Current-session documentation checks and any GATES attempt are
recorded below when run; no green status is inferred from prior records.

### Current-session documentation checks

Executed 2026-12-18 against the shared working tree. Commands below are
relative to the repository root unless an absolute package path is specified.
No check output is an implementation or browser permission grant.

| Exact command | Observed result |
| --- | --- |
| `find kask/docs -type f \| wc -l` | 72 files |
| `find kask/docs -type f -name '*.md' \| wc -l` | 71 Markdown documents |
| `bash kask/scripts/check-docs-count-gate.sh` | Initially rc=1 because README's separate checklist still said 71; corrected that count only, rerun **rc=0**, 72 files below 80; working target exceeded by 2 |
| `bash kask/scripts/check-docs-frontmatter.sh` | **rc=1**: 1 violation across 71 documents, the pre-existing untracked `rattle-won-lean-rust-correspondence.md` lacks its header |
| `bash kask/scripts/check-docs-citations.sh` | **rc=1**: 1726 resolved, 2 rotted, 2 line-drift and 35 ambiguous-name warnings. The two failures are `artifact.rs` and `carried.rs` references in that peer report, not this plan |
| `bash kask/scripts/check-docs-citation-anchors.sh` | **rc=1**: 1 mismatch, 129 annotated matches, 220 unannotated scoped citations across 71 documents. Mismatch is `RealMemoryPort::recall_from` in the existing memory specification |
| `bash kask/scripts/check-docs-citation-drift.sh` | First batch timed out at 200 seconds during this command, with no completed exit status. Separate bounded rerun completed **rc=1**: 41 mismatches, 187 shifted-region warnings, 38 ambiguous-name warnings, 0 orphaned continuation forms. No mismatch names this plan; its shifted-region warnings were checked by source reads in this session |
| `bash kask/scripts/check-code-docs-citations.sh` | **rc=0**: 168 resolved, 0 rotted, 4 historical-record warnings |
| `bash kask/scripts/check-diagram-registry-parity.sh` | Initially rc=1, 81 fences versus 78 records; corrected this plan's exact conceptual-exception wording. Rerun **rc=1**, 80 implementation fences versus 78 records. The two peer Rattle reports each contain an unmatched fence; no registry/source changes made to them |
| `bash kask/scripts/check-mcp-readme-counts.sh` | **rc=0**: 12 servers, 0 failed |
| `bash kask/scripts/check-mcp-servers.sh` | **rc=0**: installer, runtime and on-disk roster agree at 12 |
| `bash kask/scripts/check-mcp-registration.sh` | **rc=0**: 12 servers, 0 failed |
| `bash kask/scripts/check-d-seam-audit-ledger.sh` | **rc=0**: 110 live seams, 96 active + 14 removal, 34 retired |
| `DOCS_ROOT=kask/docs/plans bash kask/scripts/check-docs-citations.sh` | **rc=0**: 9 resolved, no failures or warnings across the 3 plans; this mechanical parser is not a semantic citation proof |
| `DOCS_ROOT=kask/docs/plans bash kask/scripts/check-docs-frontmatter.sh` | **rc=0**: all 3 plans carry seven fields |
| `git --no-pager diff --check -- kask/docs/README.md` | **rc=0**, no whitespace diagnostics |
| `git --no-pager diff --no-index --check /dev/null kask/docs/plans/ardia-browser-agent-integration-2026-12-18.md` | **rc=1**, no whitespace diagnostics; the no-index comparison reports a different/new file, not a whitespace-clean zero exit |
| Section-local `awk` scan for `##` headings and footnote references | **rc=0**, all 8 sections contain a footnote reference; this is a presence check, not source-quality assessment |
| `bash kask/scripts/check-skill-artifact-hygiene.sh` | **rc=0**: 120 source files, 51 companions; no runtime residue/symlinks/unreferenced resources in its scope |
| `bash kask/scripts/audit/zk-data-layout-audit.sh` | **rc=0, read-only, findings remain**: 35 top-level-outside, 3 direct-family files, 451 run directories, 422 missing manifests, 11 symlinked entries, 22 empty directories; runtime directories/files 0. Not a clean-bill result |

The three workflow citation commands were selected from
`.github/workflows/kask-invariants.yml:82-84`; this was not a full CI run.
During the initial documentation-only pass, per-server compiled
`tool_surface_pin!` suites, builds, clippy and runtime acceptance were **not
run**; the later baseline commands are recorded in the follow-up below. The README's
unrelated verification prose is retained, not silently replaced by these
broader current measurements. In particular its prior four drift mismatches
are not the current full-corpus result. Corpus-wide documentation is **not
green**; fixing peer reports or unrelated citations is outside this change.

### Initial GATES attempt — partial, stopped before implementation

The former tool-absence blocker no longer describes this session:
`render_template` and `lisp_eval` executed, and LSP `go_to_definition` resolved
`ArdiaBrowserHost` at its declaration. `mcda_weight_score` is exposed but was
not invoked: no scored decision is claimed and no model call was made merely
to test availability. A lookup is not a compiler, IR, or full LSP gate.

| Gate or probe | Actual input/result and limitation |
| --- | --- |
| Template | `render_template`, `product-manager/intake-brief`, with approved-decisions §2's functional outcome, ratification-matrix §2's four criteria, spec provenance and approved constraints: rendered with `missing_fields: []`; not an independent evaluation |
| PMB-1 / PMB-2 | Exact forms from the loaded `product-manager` skill through `lisp_eval`: both **true**, using missing-count 0, four recovered criteria, explicit approved-package provenance and no new intake round. Completeness only, not outcome acceptance |
| TB-1 | Exact `task-breakdown` skill catastrophic-condition form through `lisp_eval`: **[]**. Input projected T01–T20 descriptions/evidence cells from the operative plan and dependencies from the corrected graph, without adding tasks or invented scope estimates |
| TB-COUNT | Exact skill form through `lisp_eval`: **20 tasks, penalty 0.0**. Checkpoints and EVAL/GATES are graph nodes, not implementation slices |
| TB-2 / full TB | **Blocked/unrun**: operative rows have no `estimated_scope` annotations and the package has no independent seven-criterion `base_gate_scores`/directive result required by the current TB contract. TB-1 is a coarse catastrophic-condition check, not validation of those missing fields. Do not convert EVAL prose to invented independent scores |
| CG / DM / ESS / IR / MCDA / PS / PC / FAL / SA / CR | **Not executed in this stopped pass**, pending completion of the TB review inputs and explicit applicability/evidence mapping. No blanket pass or silent not-applicable ruling. D5's named alternative comparison and D7's mechanism evidence remain open |
| Compiler, clippy, build/test and security probes with known-positive validation | **Not run**: this pass changes documentation only and stops at the pre-implementation review-input boundary; no driver implementation exists in this change to accept. These remain required at their applicable seams/slices, not waived |

Additional actual package checks were rerun, without editing the package:

- `bash /home/mdz-axolotl/Documents/zk-data/skills/task-breakdown/2026-12-18-ardia-native-browser-driver-approved/check-graph.sh`
  — **rc=0**, 32 nodes, acyclicity and declared depths verified.
- `jq empty /home/mdz-axolotl/Documents/zk-data/skills/task-breakdown/2026-12-18-ardia-native-browser-driver-approved/corrected-graph.json /home/mdz-axolotl/Documents/zk-data/skills/task-breakdown/2026-12-18-ardia-native-browser-driver-approved/fixture-manifest.json`
  — **rc=0**.

The first temporary `jq` TB projection failed rc=5 (`Cannot index string with
string id`); corrected array scoping produced exactly T01–T20 before either TB
form ran. No failed or empty projection was accepted. The mechanical checks
above do not supersede either independent evaluator or finish GATES.

**Initial stop (follow-up below):** obtain explicit task-sizing annotations and
an independent TB quality result, then run TB-2 and the remaining applicable
gate contracts.
The task projection and tool results do not amend the approved plan; any
proposed re-slicing must return through review rather than silently changing
its accepted tasks.
The program owner coordinates this evidence with the module and Ardia/engine
owners; no new numeric homework is assigned to the operator. No canonical
approved-package file was changed, no T01 work started, and no browser launch,
public navigation, content return or external-provider review occurred.

### Follow-up GATES — TB-2 failed; implementation remains blocked

On the operator's instruction to proceed with TB inputs and remaining gate
contracts, a separate evidence dossier was created at:

`/home/mdz-axolotl/Documents/zk-data/skills/task-breakdown/2026-12-18-ardia-option-a-gates/`

The approved package was not rewritten. `tb-annotations.json` supplies honest,
unmeasured sizing estimates and likely-file annotations; `prepare-inputs.sh`
projects the unchanged T01–T20 task/evidence cells and graph dependencies.
A fresh, memory-isolated critic session—not the author—returned
`tb-critic.json`; no cross-model independence is claimed. Canonical forms were
extracted verbatim from the current skill and executed through `lisp_eval`.

| Contract/check | Follow-up result and boundary |
| --- | --- |
| PMB-1 | **true**, four recovered criteria, explicit current approved-package provenance and zero new intake rounds; completeness only |
| TB-1 / TB-COUNT | **[]** / **20 tasks, count penalty 0.0** |
| TB-2 | **Failed with valid input and complete directives:** weighted deficiency **0.18 > 0.15**; sizing **0.60 > 0.30**. Other positive criteria: target coverage 0.15 and acceptance specificity 0.20. No compensation or score editing |
| CG | CG-1 **blocked**, not fabricated from coarse size labels: concrete traced work packages and credible per-step change estimates are still absent. CG-2 needs an actual authorized implementation diff |
| DM | D5 alternative/caller/deletion evidence still **open**; no speculative port function count is represented as measured existing-module depth or three-iteration convergence |
| ESS | Existing-artifact reduction gate **not applicable to this additive, unimplemented driver**. Reassess if D5 identifies an actual reduction target; no deletion or autonomous mode is authorized |
| IR | Current source/compiler/LSP probes below ran, but **no full IR pass**. IR-1 inquiry/facts contract not completed; canonical clippy baseline is red. IR-2 remains design-only/undetermined without an applied candidate |
| MCDA | **Blocked:** no source-grounded named D5 alternatives/criteria or provider/data/cost scope for scoring; approved Option A and D1–D12 are not reranked. No invented weights/scores |
| PS-3 | **Passed routing presence:** 9 steps, 5 D / 4 P, no unrouted steps or unnamed oracles. Human plan approval is outside computation routing; no PS provenance floor is used to claim unverified runtime truth |
| PC | Runtime loop/variety/VSM evidence **deferred**; planned disturbance/response classes are not observations, and no driver viability is claimed |
| FAL-1 | First circular compliance conditional **false**; first concrete revocation/restart reformulation **true**. Testability only; no observations or FAL-2 elimination/corroboration result |
| SA-1 / SA-2 / SA-3 | Scoped static-report contracts completed: zero open completeness fields, validated harness floor **26 probes**, and correct deterministic **conditional** report/count reconciliation. This is not a security pass for the driver: 6 lexical FYIs, 6 narrowly checked surfaces, 4 not checked |
| CR | Future driver-code review **deferred** until there is an authorized relevant diff. Shared-tree code edits are not this run's implementation; document/annotation review cannot substitute for driver review |

The critic's substantive findings are preserved, not converted into a pass:

- T01/T03/T07/T08/T11/T15/T17 contain distinct implementation and verification
  contracts that need bounded, source-grounded technical work packages.
- T03/T11/T18/T20 need explicit phase/state/budget/cancellation expected-outcome
  matrices, not only fixture family names.
- T09/T12/CP9 need an explicit URL-linkage assertion and final approved-public-page
  smoke acceptance; F10's contained local fixture alone does not demonstrate
  that functional outcome. Public execution still stays behind CP3/CP4 and
  fresh operation confirmation.

`proposed-refinement.md` answers these findings with candidate technical
boundaries and acceptance matrices. **It is a review proposal, not an operative
amendment or re-scored plan.** It preserves the parent tasks and checkpoints,
strict D4, separate profiles and no restart adoption. If adopted as actual new
slices, re-run count penalties, graph/fixture joins, EVAL scope and TB-2 over
the real revised task set; do not conceal new tasks beneath 20 parent labels.

Additional commands actually run in the follow-up (logs retained in the dossier):

| Exact command | Result |
| --- | --- |
| `cargo check --offline -p agent -p ardia_browser -p zed_ardia_host` | **rc=0**, six GPUI documentation warnings; current-source compilation, not future-driver acceptance |
| `GITHUB_ACTIONS=1 CARGO_NET_OFFLINE=true ./script/clippy -p agent -p ardia_browser -p zed_ardia_host` | **rc=101**, four `E0004` non-exhaustive `RemoteConnectionOptions::Mock` matches in existing `recent_projects` sources; no unrelated fix attempted |
| `ZED_HEADLESS=1 CARGO_NET_OFFLINE=true bash kask/scripts/cargo-test-nonzero.sh -p ardia_browser --lib` | **rc=0**, 18 passed, 0 failed/ignored/filtered; existing mock/headless tests, no real engine |
| `bash kask/scripts/security-audit-probe-suite.sh --selftest` | **rc=0**, known-positive instrument validation |
| `bash kask/scripts/security-audit-probe-suite.sh --target crates/ardia_browser --surfaces S2,S3,S4,S5,S7,S8` | **rc=0**, 5 production lexical matches; hash-stable rerun retained |
| `bash kask/scripts/security-audit-probe-suite.sh --target crates/zed_ardia_host --surfaces S2,S3,S4,S5,S7,S8` | **rc=0**, 1 production lexical match; hash-stable rerun retained |
| `bash kask/scripts/security-audit-report.sh --selftest` | **rc=0**, 5 cases including malformed-narrative refusal |

The exact report-assembly command, artifact hashes and gate applicability are
retained in the dossier. `go_to_definition` resolved `ArdiaBrowserHost`;
`get_code_actions` returned three actions and `find_references` returned 19
references. None was applied; those observations alone are not IR convergence.
The lint errors are at `crates/recent_projects/src/remote_connections.rs:334`,
`crates/recent_projects/src/remote_connections.rs:395`,
`crates/recent_projects/src/remote_servers.rs:407`, and
`crates/recent_projects/src/recent_projects.rs:1919`, as captured in the log.

The static harness's match previews were empty despite valid file/line rows;
that tool defect was reported, and every retained excerpt was manually reread.
Concurrent adapter edits shifted two initial match lines, so the first capture
was not treated as verified: before/after source hashes bracketed the rerun.
These limits remain visible in `sa-report.json`; SA's conditional verdict does
not establish live D4/D7 or profile/authority enforcement.

**Follow-up stop (candidate review below):** TB-2 failed, CG/D5 inputs remained
open and the canonical lint baseline was red. The next authorized work was
candidate preparation/review, not T01 or browser capability.

### Reviewed candidate — bounded revisions, EVAL scope and current stop

The operator subsequently authorized turning the refinements into a reviewed
candidate and rerunning the applicable gates. The resulting versioned package is:

`/home/mdz-axolotl/Documents/zk-data/skills/task-breakdown/2026-12-18-ardia-option-a-candidate/`

The current reviewed candidate is `revision-3/plan.md`, with phase-grouped
`todo.md`, frozen `candidate-plan.md`, graph, fixtures, concrete verification
tables, source observations, a named D5 lower-crate/port comparison, raw reviewer
records and gate results. Earlier candidate revisions, failed scores and the
original approved package/EVAL are preserved—not overwritten or adopted.

| Current result | Evidence and limitation |
| --- | --- |
| Candidate structure | **46 actual tasks / 82 graph nodes**; five source-only tasks and 41 future implementation/reservation tasks, not twenty parent IDs. Graph/schema/depth/GATES-ancestry, original-parent dependency and fixture-coverage checks pass. Validator unit selftests include one valid and six rejecting cases; not a security or runtime proof |
| New EVAL scope | Fresh authorship-independent technical/TB and machine human-factors reviews, followed by same-reviewer confirmations across revisions. Both final dispositions are **conditional_design_pass**, with no remaining findings within their bounded design scope. Not blinded/cross-model independence, operator acceptance, feasibility or runtime validation |
| Corrections actually reviewed | Child actual-path synthetic controls precede its first real read; source-only preflight cannot require runtime execution; unsupported AX work is honestly L/blocked; common guards precede first allocation/effect and T18 is later durable composition; new semantics require explicit operator adoption; acknowledgement cannot imply closure, hide unknown residue, discard unresolved records, release live reservations or restore authority |
| Canonical TB | TB-1 **[]**; TB-COUNT **46 / 0.10 penalty**; TB-2 valid inputs/directives, **weighted 0.12, effective sizing 0.60, gate_pass=false**. The 0.30 per-criterion ceiling fails even though the weighted score is below 0.15; no compensation or relabeling |
| DM and other applicable gates | Prospective DM-1 **EXTRACT/guardrail** and DM-2 structural inventory check **true** for seven proposed functions, one error/config and nineteen total public items. No measured depth/API/compiler/convergence/final-D5 proof. PMB-1 completeness and PS-3 routing pass; FAL-1 admits concrete revocation/acknowledgement tests only. Full blocked/deferred/inapplicable dispositions for CG/ESS/IR/MCDA/PS/PC/FAL/SA/CR are in `revision-3/gate-status.json`, not silently counted as passes |
| Current existing-source baseline | Offline compiler check **rc=0**; headless adapter regressions **20/20, rc=0**; canonical selected-package all-target/all-feature Clippy **rc=101**, the same four `recent_projects` Mock-pattern exhaustiveness errors. No unrelated fix attempted; these tests do not implement or accept this candidate |
| Current static floor | Prior audit fingerprints no longer match two current source files, so prior adjudication is not reused as current. Fresh known-positive selftest and both directory sweeps **rc=0**, five files hash-stable during capture, SA-2 **floor_met / 26 probes**. Eight raw production matches have empty previews from the known instrument issue; semantic adjudication and full SA-1/SA-3 were not rerun or claimed green |

`revision-3/observed-results.json` records commands, outputs and limitations;
`review-inputs.sha256` binds each reviewed snapshot. TB-1 initially exceeded
its default 100000 work budget; the unchanged form returned [] on the canonical
tasks-only environment with an explicit bounded 500000 budget. No failure was
promoted to a pass. Post-review source fingerprints are a consultation snapshot,
not a claim that every underlying code citation was bound by design review.
Current hosted startup still uses persistent `ardia-browser` data and
`https://example.com` at `crates/zed_ardia_host/src/lib.rs:200-217`; no launch
was performed here. The later source reread also found a material concurrent
change: Linux startup now supplies `.with_coordinator(...)` at
`crates/zed_ardia_host/src/lib.rs:240-245`, backed by a private concrete Arc
in `crates/ardia_browser/src/ardia_browser.rs:41-64`. The live findings above
are re-anchored; frozen candidate evidence retains its historical source basis.
`revision-3/post-review-source-addendum.md` records the consequence: reuse this
existing retention, do not duplicate it or claim that its absence is still a
current gap. Re-anchor D5 lifetime/API evidence before implementation; this
source change is not browser authority, isolation or strict-D4 proof.

**Candidate-review stop (source inquiry below):** no further wording-only refinement in that bounded pass.
T07-B, T08-E and T08-F remain L/blocked because complete request enforcement,
strict sink implementation and engine no-rebinding AX mechanisms are not
established. P02/P03/P04 must supply usable mechanism evidence before bounded
re-decomposition and renewed graph/fixture/EVAL/TB/CG checks; P01 isolation and
P05/final D5 evidence also remain open. The candidate's new clock, terminal
retention and potentially indefinite metadata-only cleanup acknowledgement
semantics are **pending operator adoption**, not earlier approvals. That
adoption cannot substitute for the failed gates or missing mechanisms.
No source implementation, T01, browser launch/navigation/content, R2, external
provider review/scoring, staging or commit occurred. README is unchanged by
this candidate-review pass; corpus-wide inherited documentation failures are
not converted to green.

### P02/P03 source inquiry — 2026-12-19

The subsequent source-only investigation is retained at:

`/home/mdz-axolotl/Documents/zk-data/skills/gradient-hunter/2026-12-19-ardia-p02-p03-source/report.md`

**The core P03 retrieval gap is partly resolved.** The recorded upstream pin
resolves to `9bba5d7d248be7a3733acef21f3f3f218c64a5e5`; its untruncated tree
contains the internal implementations absent/unretrieved in the local subset.
Two sampled local bridge files match the pinned tree, and six selected bodies
were retrieved and matched to their tree identities. No source was imported
into the repository, built or executed; this is not loaded-engine attestation.

Recovered [RefStore source](https://github.com/ardia-browser/ardia/blob/9bba5d7d248be7a3733acef21f3f3f218c64a5e5/engine/chromium/src/chrome/browser/ardia/ac_cli_ref_store.cc#L54-L142)
separates identity-based `RefFor` allocation from `Resolve`'s exact unique
same-frame role/name fallback. The [snapshot dispatch/finalization body](https://github.com/ardia-browser/ardia/blob/9bba5d7d248be7a3733acef21f3f3f218c64a5e5/engine/chromium/src/chrome/browser/ardia/ac_cli_tab_ops.cc#L234-L345)
uses that resolver conditionally for ref-bearing geometry; ordinary matched
snapshot wrappers forward no existing ref. This supports investigating a closed
ref-free R1 route, **not** asserting that all R1 healing is already unreachable.
`kSnapshot` alone is insufficient: excluded screenshot geometry also uses it.
Public argument defaults, `FinalizeTabSnapshot`/helper routing, the full host
authority/generation tuple, native/loaded-engine correspondence and later fixture
proof remain open. Total serialized bounds are not proved by `maxTextBytes`
alone; the source internal 15s timer is not a measured SLO or new approved
host default. Do not strip approved semantics or patch the engine merely from
a broad feature description; first establish the exact reachable call path.

**P02 remains open.** The network ring at
`vendor/ardia/engine/chromium/src/chrome/browser/ardia/ac_cli_network_ring.cc:123-175`
is selected completed-load observation, not a request veto or complete independent
journal. Download-target cancellation and ending a control session likewise do
not establish each request-class dispatch boundary. The existing sandbox maps
`NetworkAccess::None` to `--unshare-net` at
`crates/sandbox/src/linux_bubblewrap.rs:312-324`, but Ardia process-tree/fixture
containment and independent journaling are not established. Local-fixture
containment and full CP3 production request policy are distinct evidence
obligations for future review—not a gate/graph change or permission here.

**P02/P03 source-pass stop (P03 links below):** that bounded local-plus-pinned-source query is complete.
Attach the new positive evidence and trace the named remaining defaults/finalizer/
native-route links before re-estimating AX work; obtain the actual D7 dispatch
and independent containment/journal chain. No PF-D7/PF-AX closure, new EVAL/TB
score, candidate adoption, T01, browser/fixture/CDP execution or permission
change follows. The reviewed candidate and approved artifacts remain frozen.

### P03 defaults, finalizer and native source links — 2026-12-19

The next authorized source-only inquiry is retained at:

`/home/mdz-axolotl/Documents/zk-data/skills/gradient-hunter/2026-12-19-ardia-p03-source-links/report.md`

**The specific defaults/finalizer retrieval slots are now resolved.** At the same
exact pin, [TabOpArgs defaults](https://github.com/ardia-browser/ardia/blob/9bba5d7d248be7a3733acef21f3f3f218c64a5e5/engine/chromium/src/chrome/browser/ardia/ac_cli_tab_ops.h#L33-L50)
make `ref` empty and `geometry_only=false`; omitting `sinceGen` selects fresh
full-snapshot formatting. The ordinary handler does not assign ref/geometry.
The [actual finalizer](https://github.com/ardia-browser/ardia/blob/9bba5d7d248be7a3733acef21f3f3f218c64a5e5/engine/chromium/src/chrome/browser/ardia/ac_cli_tab_report.cc#L341-L436)
is in `ac_cli_tab_report.cc`: CaptureSnapshotRecord uses identity-based RefFor,
and RenderSnapshotFromRecord serializes stored items. This specified inspected
ordinary path avoids semantic Resolve; it is **not** global ref immutability,
safety of every R1 path or proof of an unimplemented host-generation wrapper.

The new source evidence also makes the remaining R1 envelope obligations
concrete: the file-page request flag defaults true, so the approved R1 target/
file exclusion must be enforced explicitly; generic ServiceArgs checks at
`vendor/ardia/crates/ardia-engine/src/services.rs:124-145` are not a closed R1
schema. Normal full/full-fallback finalizer branches lack the delta branch's
whole-JSON byte check. Approximate text/ref limits and engine cache record-count
limits do not prove raw/model/persisted-agent-history byte budgets. A separate
layer could supply the cap, but that mechanism was not demonstrated here.
Do not substitute metadata-only delta output or invent a bound to close this gap.

The pinned Linux host source now supplies the table initializer and route through
ApiEngineCall, profile resolution and native `ac_engine_call`; the inspected
generator/GN sources describe its name-to-service registry. Five dispatcher
arguments versus four selected-service arguments are intentional. This is a
**declared source pipeline**, not observed generated/linked ABI behavior. The
local C API-table header also matches the pinned Linux public header. Ten new
reference files were retrieved/identified; generator/key-script references were
read as third-party text, never executed or imported as repository implementation.

**Source, distribution and loaded identity are separate:** installer constants
at `kask/scripts/build/install.sh:1073-1113` declare a Linux archive/key/digest,
but the Linux catalog at that source pin has no exact selected-key entry. The
macOS catalog is not Linux corroboration. This does not establish a nonexistent
release, an incorrect installer pin or a corrupt/loaded artifact. No archive,
installed engine/custom-host binary or live process was inspected. Actually
loaded identity is a separately authorized acceptance observation—not another
source fetch this no-runtime inquiry can provide.

**Current source conclusion:** defaults/finalization and native registration
design are no longer blanket missing-source blockers. Use the new evidence for
a closed R1 input/output envelope with explicit file denial, target/field/method
validation, complete host-generation mapping and exact byte-bound placement.
P02, strict D4/profile/D5 readiness, PF-AX adjudication, failed GATES and operator
adoption remain unchanged. No candidate revision, new EVAL/TB score, T01,
repository source implementation, build, browser/fixture/CDP execution, provider
review/scoring, staging or commit follows from this source-only result.

### R1 envelope design continuation — 2026-12-19

The source/design-only envelope proposal is retained at:

`/home/mdz-axolotl/Documents/zk-data/skills/deep-module/2026-12-19-ardia-r1-envelope/`

`contract.md` specifies closed tool/field/target selection, fixed file denial,
private authority/witness checks, three distinct byte budgets, strict D4
content destinations and receipt failure semantics. `requests.schema.json` and
`results.schema.json` are **shape proposals**, not registered tools, implemented
Rust types, authorization or verified runtime limits. The request schema root
rejects all instances; trusted registration must select the separate read/open
definition. `verification-matrix.json` specifies 22 proposed positive/negative
cases with named oracles; none has been executed as an adapter/browser test.

**The pre-copy blocker is now located precisely.** The callback ABI at
`vendor/ardia/crates/ardia-engine/src/abi.rs:18-33` supplies a C-string pointer,
not a payload length. Text conversion/ownership at
`vendor/ardia/crates/ardia-engine/src/abi.rs:55-78` and raw copying at
`vendor/ardia/crates/ardia-engine/src/abi.rs:86-103` precede adapter handling.
`vendor/ardia/crates/ardia-engine/src/services.rs:180-203` decodes later.
An adapter-side length check therefore cannot establish the approved raw-ingress
bound. The proposal requires a bounded first receiver under an explicit valid
pointer/lifetime contract **and** a whole-success/error producer bound; neither
mechanism is implemented or proved. Missing bounded ingress must refuse before
content dispatch, not collect an oversized reply and truncate afterward.
Service-event topic/payload conversion at
`vendor/ardia/crates/ardia-engine/src/abi.rs:350-363` is a separate ingress
obligation if relied upon; a reply cap is not whole-process protection.

**Identity labels are not witnesses.** Current host page lookup at
`crates/ardia_browser/src/ardia_browser.rs:67-79` resolves window/tab metadata,
not the complete authority/run/profile/tab-incarnation/document/frame tuple.
URL/loading and document notifications at
`vendor/ardia/crates/ardia-engine/src/events.rs:138-145` and
`vendor/ardia/crates/ardia-engine/src/events.rs:194-196` do not by themselves
prove capture-correlated generations. The proposal maps required private
witnesses and invalidation points but leaves missing engine correlation open.
The ordinary source-traced snapshot route does not establish every read/open/
close route, producer bound, actual isolated profile, D7 request veto or D4 sink.

The existing report/index and clean worktree were observed at this continuation's
start; their earlier results were not rerun merely by reading them. The approved
package and reviewed revision-3 remain unchanged. No candidate adoption,
independent EVAL, re-scoring or GATES pass follows from the new envelope.
Re-running unchanged TB scores would not cure the failed sizing criterion.
Complete mechanism evidence, revise real task/fixture/dependency inputs under
review, then reassess EVAL and rerun TB/dependent gates. This continuation runs
no build, browser/fixture/CDP, live-process inspection, provider review/scoring,
staging or commit. Its documentation checks are recorded in the envelope's
`documentation-checks.log`; these are not implementation gates.

### Envelope-continuation documentation checks — 2026-12-19

Executed this continuation, not inferred from earlier results. Exact command
arguments and all outputs are retained in the envelope's `verify-docs.sh` and
`documentation-checks.log`; the full batch returned **rc=1** (three nonzero
checks). Counts remained **72 files / 71 Markdown**, below the 80-file cap.

| Command (repository root) | Result |
| --- | --- |
| `bash kask/scripts/check-docs-count-gate.sh` | rc=0, 72 files; README measurement consistent |
| `bash kask/scripts/check-docs-frontmatter.sh` | rc=0, 71 Markdown documents |
| `bash kask/scripts/check-docs-citations.sh` | rc=0, 1741 resolved, 0 rotted, 2 line-drift and 35 ambiguous-name warnings |
| `timeout 90 bash kask/scripts/check-docs-citation-anchors.sh` | rc=124, timed out; emitted a pre-existing `RealMemoryPort::recall_from` mismatch before timeout. No completed totals or pass claimed; not retried with a longer limit |
| `timeout 210 bash kask/scripts/check-docs-citation-drift.sh` | rc=1, 41 mismatches, 203 shifted-region warnings, 36 ambiguous-name warnings, 0 orphaned continuation forms |
| `bash kask/scripts/check-code-docs-citations.sh` | rc=0, 168 resolved, 0 rotted, 4 historical-record warnings |
| `bash kask/scripts/check-diagram-registry-parity.sh` | rc=1, 80 implementation fences versus 78 records; no diagram changed in this continuation |
| `bash kask/scripts/check-mcp-readme-counts.sh` | rc=0, 12 servers, 0 failed |
| `bash kask/scripts/check-mcp-servers.sh` | rc=0, installer/runtime/disk roster agrees at 12 |
| `bash kask/scripts/check-mcp-registration.sh` | rc=0, 12 servers, 0 failed; static registration check, not compiled tests |
| `bash kask/scripts/check-d-seam-audit-ledger.sh` | rc=0, 110 live seams, 96 active + 14 removal, 34 retired |
| `DOCS_ROOT=kask/docs/plans bash kask/scripts/check-docs-citations.sh` | rc=0, 24 resolved, 0 failures/warnings across 3 plans |
| `DOCS_ROOT=kask/docs/plans bash kask/scripts/check-docs-frontmatter.sh` | rc=0, all 3 plans |
| `bash kask/scripts/check-skill-artifact-hygiene.sh` | rc=0, 120 files / 51 companions in source scope |
| `bash kask/scripts/audit/zk-data-layout-audit.sh` | rc=0, **findings remain**: 469 run directories, 429 missing manifests, 35 top-level-outside, 3 direct-family files, 1 runtime file, 11 symlinked entries, 21 empty directories; read-only, not a clean bill |
| `git --no-pager diff --check -- kask/docs/README.md kask/docs/plans/ardia-browser-agent-integration-2026-12-18.md` | rc=0 |

The batch wrapped the ten initial documentation/roster checks in `timeout 90`;
only the anchor check hit that limit. The JSON files parsed, their internal
references resolved, declared object variants were closed, and the matrix
contained 22 unique unexecuted cases. These are **limited jq structural checks**,
not complete Draft 2020-12 schema validation, example-instance validation,
independent review, or execution of those acceptance cases. This report is
updated but **corpus-wide documentation verification remains incomplete/red**;
no EVAL, TB/dependent GATES or implementation authorization is inferred.

### Post-rebuild landing and route-source follow-up — 2026-12-19

The source fixes are present at `208924e64f`; the current tracking ref agrees.
A fresh string-error gate and citation-drift gate both returned rc=0 (zero symbol
mismatches; shifted/ambiguous warnings remain). Editor executable modification
and process-start times postdate that commit, corroborating the operator's
rebuild/restart. This is **not exact binary-to-source or loaded-engine proof**;
Curator child-store readiness likewise does not establish browser readiness.
The earlier failed-check tables above remain historical observations, not the
current status of the repaired string-error/citation-drift classes.

The bounded source follow-up is retained at:

`/home/mdz-axolotl/Documents/zk-data/skills/gradient-hunter/2026-12-19-ardia-r1-route-source/report.md`

- **Producer and callback lifetime:** two new production files match the existing
  pinned tree. `ac_engine.cc`'s [ordinary reply serialization](https://github.com/ardia-browser/ardia/blob/9bba5d7d248be7a3733acef21f3f3f218c64a5e5/engine/chromium/src/chrome/browser/ardia/ac_engine.cc#L32-L106)
  constructs JSON and passes a temporary string's C pointer to the callback;
  no R1 whole-reply cap is visible there. The bounded first receiver must run
  synchronously while that pointer is valid, not retain it for later checking.
- **Profile argument is not a snapshot capability:** pinned
  [AC_ARGS_CALL](https://github.com/ardia-browser/ardia/blob/9bba5d7d248be7a3733acef21f3f3f218c64a5e5/engine/chromium/src/chrome/browser/ardia/ac_engine.h#L25-L49)
  constructs ArgsCall without the supplied profile path, and TabWithId globally
  resolves numeric session-tab IDs
  ([lookup body](https://github.com/ardia-browser/ardia/blob/9bba5d7d248be7a3733acef21f3f3f218c64a5e5/engine/chromium/src/chrome/browser/ardia/ac_engine.cc#L258-L272)).
  The snapshot uses that route at
  `vendor/ardia/engine/chromium/src/chrome/browser/ardia/ac_cli_tab_ops_calls.cc:20-23`.
  Complete host-owned tab/profile/incarnation witnesses remain required; no
  runtime cross-profile exploit or claim about every service is implied.
- **Open:** `NewTab` has explicit profile and required-profile fields at
  `vendor/ardia/crates/ardia-state/src/actions/action.rs:39-54`, but its handler
  can fall back to the window profile at
  `vendor/ardia/crates/ardia-state/src/actions/tab_ops.rs:15-39`. A supplied
  profile alone is not fail-closed isolation, nor does state insertion prove
  native engine creation or D7 enforcement.
- **Close:** `dispatch_action` returns a default successful outcome while a
  before-unload close is pending at
  `vendor/ardia/crates/ardia-app/src/coordinator.rs:1844-1849`. Deferred close
  work and re-dispatch at
  `vendor/ardia/crates/ardia-app/src/coordinator/closing.rs:213-274` and
  `vendor/ardia/crates/ardia-app/src/coordinator/closing.rs:374-405` need
  effect-boundary authority/cancellation mapping. Final-tab handling can create
  a replacement tab or take window/profile branches at
  `vendor/ardia/crates/ardia-state/src/actions/closing.rs:786-819`.
  Neither dispatch acknowledgement nor a chosen close flag proves the required
  close receipt or absence of other effects.
- **Read:** current Murmur capture calls `Runtime.evaluate` and then a screenshot
  at `crates/ardia_browser/src/murmur.rs:79-145`; its DOM check follows clone/
  outerHTML materialization at `crates/ardia_browser/src/murmur.rs:201-215`.
  Do not call that combined operation as R1 read. An adequate separately reviewed
  text-only route is still unestablished; fixed internal capture and exposing
  arbitrary model evaluation are not identical, but this source observation
  authorizes neither a CDP route nor screenshot work.

The approved package, reviewed candidate and original envelope remain unchanged.
These source findings establish no new EVAL/TB score or PF-AX/GATES pass and
provide no authorization for adoption, T01, source implementation, builds,
browser/fixture execution or provider review/scoring. A separately requested
documentation-only commit does not change those boundaries.
The same run's `mechanism-proposal.md` now specifies the bounded
producer/receiver, target witness, deferred-close context and text-only route
contracts for review. It is not a wrapper-only readiness claim or an adopted
candidate revision. Strict D4, separate profiles, fresh confirmations,
no restart adoption and CP3/CP4 remain binding. Concurrent media-panel test edits
were observed and left untouched.

## 7. Implementation sequence and evidence owners

The corrected graph owns dependencies, declared depths, checkpoint joins and
terminal evidence mapping; the table is a navigational summary, not a new
parallel execution schedule. Explicit APIs and verification at their boundary
remain the design references.[^rust-api][^nist]

| Task | Required slice and evidence boundary |
| --- | --- |
| T01 | Isolated profile/no restore/no startup URL; pre-launch cleanup manifest and pre-dispatch intent, with actual profile inspection |
| T02 | Universal direct-dispatch typed refusal and zero engine/network calls for every caller; opaque cross-crate construction/validation tests |
| T03 | Ratified root matrix and host-derived authority; preserve operation-level denial and test mid-turn narrowing/settings/UI |
| T04 | Honest host/engine/coordinator readiness/degradation and every D11 default/composed limit visible in status |
| T05 | Asynchronous blank-only open with opaque blank origin, foreground spawner and explicit native-driver authority, never connection `0`; CP2 prohibits public network |
| T06 | Contained loopback A-to-B redirect fixture; independent egress disablement, precursor journal, no content; move real acceptance to CP3 if containment cannot be proved |
| T07 | Initial-navigation and every page-request-class enforcement path/journal; CP3 can admit general approved open only after the complete path is proved; snapshot still denied |
| T08 | Classification/destination controls first, then snapshot enablement, then real AX fixture; generation-bound refs and injection/benign controls |
| T09 | Neutral Murmur-derived projection without composer insertion; UTF-8/bounds/truncation/seeded-secret controls; CP4 governs subsequent content capability/release |
| T10 | Stable owned-tab close after navigation, with before-unload policy, no foreign/replacement close, and one correlated terminal receipt; retain CP4 process edge |
| T11 | Same-run reconciliation and late replies; full restart starts fresh/manual-cleanup-only; no adoption or duplicate receipts |
| T12 | Real Curator read/snapshot/close with fresh confirmation, revocation and correct provenance; no action-tool leakage |
| T13 | Per-thread ownership and per-tab serialization, using T11 late-reply contract; CP6 before children |
| T14 | Browser offer/dispatch/resume denied for private parents before child grants, without an unratified all-sibling block |
| T15 | Default-deny ordinary-child grant and separate profile; creation/narrowing/return provenance; CP7 before durable work |
| T16 | Ordinary-child resume without widening authority, origins, ownership or provenance, and no duplicate effects |
| T17 | Introspectable durable read contract, T15 child-provenance proof, separate durable profile and benign real-engine read; CP8 before budget/resume/cancel work |
| T18 | Stricter root/durable budgets and checkpoints, precursor journals and exactly-once terminal receipt |
| T19 | Durable resume with original valid contract/generation; mismatch/revocation/duplicate controls |
| T20 | Durable cancel/revoke, idempotency, late replies and tracked cleanup, no automatic retry; CP9 joins every terminal branch |

CP1 follows T03; CP2 T05; CP3 T07; CP4 T09; CP5 T11; CP6 T13;
CP7 T15; CP8 T17; CP9 T20. CP9 separately maps Zed Agent evidence to T08–T11,
Curator to T12, ordinary children to T15–T16, durable children to T17–T20.
Checkpoint passage requires evidence and review; graph position alone is not
permission.

| Evidence-open assignment | Accountable owner | Required output |
| --- | --- | --- |
| V3 actual profile | Host/profile owner | Effective fresh isolated profile/data-directory inspection, without secrets |
| V4 acceptance environment | Acceptance owner | Named graphical/compositor environment and independent effect-journal location |
| V5 worktree baseline | Program owner | Fresh status and before/after numstat immediately before implementation |
| V6 / D5 alternative | Module owner | Named existing-lower-level-crate comparison and deletion test before final port ratification |
| V6 / D7 enforcement | Ardia/engine owner | Named independent egress-disablement mechanism and request-dispatch owner/path for initial URL, committed origin, redirects, subresources, WebSockets, forms, downloads and script-initiated requests |

These are assignments, not delivered evidence. T06/T10's Ardia/engine fixture
owner supplies the contained redirect fixture and the T10-owned before-unload
variant. Do not transfer profile inspection, environment setup or engineering
limit choices to the operator as new homework.

## 8. Operative package, next actions, and start block

This handoff preserves the distinction between a plan (`prov:Plan`: intended
actions toward goals) and evidence of execution. Secure-development guidance
supplies the verification rationale, not permission to execute this plan.[^prov][^nist]

The approved local package is rooted at:

`/home/mdz-axolotl/Documents/zk-data/skills/task-breakdown/2026-12-18-ardia-native-browser-driver-approved/`

| Artifact | Role and relevant locations within that artifact |
| --- | --- |
| `corrected-plan.md` | **Sole operative implementation plan**; architecture 24–32, tasks 34–57, checkpoints 59–73, start boundary 92–112 |
| `approved-decisions.md` | Operator authority and latest narrowing 11–20; D1–D12 30–45; defaults 47–65; cleanup 67–76; owners 78–89 |
| `ratification-matrix.md` | Ratified/withdrawn/conditional/evidence-open decisions; prevents treating an attestation as runtime proof |
| `fixture-manifest.json` | Required pre-EVAL fixture designs and assigned execution tasks/owners, including F15/T03 and F16/T04 |
| `sensitive-sink-catalog.md` | Existing inventory versus proposed extensions 11–40; CP4 coverage contract 43–51 |
| `corrected-graph.json`, `check-graph.sh` | Authoritative dependency graph and deterministic acyclicity/depth checker |
| `evaluation-record.md` | Conditional EVAL 11–15; recorded checks 28–40; open GATES 42–51 |
| `technical-rereview.md`, `technical-confirmation.md` | Technical findings/falsifiers and scoped closure; confirmation explicitly excludes runtime verification |
| `human-factors-rereview.md`, `human-factors-confirmation.md`, `human-factors-final-confirmation.md` | Human-factors findings and closure; final confirmation preserves GATES and later evidence conditions |
| `manifest.json` | Package identity/evidence inventory, not runtime acceptance |

The original `plan.md` and first `implementation-addendum.md` are archival
history only, not acceptance sources. Earlier decoupled reviews remain under
`/home/mdz-axolotl/Documents/zk-data/skills/code-review/2026-12-18-ardia-native-browser-driver-decoupled-review/`.
These absolute local locators identify the retained evidence; they are not
portable repository links, and the package must accompany a handoff to another
machine. Repository evidence in §3 is independently locatable in this tree.

**Exact next actions:**

1. Preserve the completed report/index and frozen approved/candidate packages.
   The R1 envelope is a separate unreviewed design input, not an operative
   amendment. Keep exact documentation-check receipts and final corpus counts;
   preserve concurrent edits and do not stage or commit.
2. Source-map the remaining read/open/close routes, complete generation witnesses,
   and a whole-reply producer bound plus indispensable pre-copy receiver design.
   Retain `bounded_io_unavailable` until usable mechanisms exist; do not weaken
   content or no-rebinding requirements to make the design appear complete.
3. Attach P01/P02/P04/P05 and V3–V6 evidence, including D5/D7 mechanisms. Revise
   actual tasks/dependencies/fixtures only through a reviewed candidate; reassess
   technical and human-factors EVAL scope, then rerun TB and dependent applicable
   gates against those exact inputs. Do not re-score missing evidence into a
   pass. No external provider review without provider/data-sharing/cost scope.
4. Only after EVAL **and** GATES pass, plus required operator adoption, may T01
   begin, then T02 and the operative graph order. Source feasibility and tool
   availability alone do not authorize that transition.
5. Hold public-network open behind CP3 and general content capability/public
   release behind CP4. Leave all excluded R2 and personal-state capabilities
   unauthorized. The operator's later checkpoint/closure judgment remains
   separate from executor claims.

**Why still blocked:** EVAL closed design findings, not the required GATES or
runtime evidence. The missing work is observable enforcement and acceptance,
not more approval language. If a required tool, evidence owner or enforcement
mechanism is not established, stop at that boundary and hand off the exact
missing evidence rather than weakening the approved contract.

[^ousterhout]: Ousterhout, J. (2018). *A philosophy of software design*. Yaknyam Press. https://web.stanford.edu/~ouster/cgi-bin/book.php. Design reference for a narrow interface hiding implementation complexity; no gate result is implied.
[^rust-api]: Rust Project. (n.d.). *Rust API guidelines: Checklist*. https://rust-lang.github.io/api-guidelines/checklist.html. API review reference, not a claim of compiler or guideline-gate completion.
[^ardia]: Ardia Browser. (n.d.). *Ardia* [Source repository]. GitHub. https://github.com/ardia-browser/ardia. Public description and architecture notes inspected 2026-12-18; moving upstream, not the vendored-runtime oracle.
[^cli-site]: Ardia Browser. (n.d.). *Ardia from the terminal*. https://ardia.dev/cli/. Names external coding-agent callers and distinguishes local CLI execution from an agent provider's data handling.
[^cli-manual]: Ardia Browser. (n.d.). *Command Line manual*, “Process model.” GitHub. https://github.com/ardia-browser/plugins/blob/main/plugins/cli/docs/cli.md. Inspected source text describes per-session daemons, CDP, Unix sockets and restart tab re-adoption; these are upstream descriptions, not Option A policy.
[^mcp-index]: Ardia Browser. (2026). *MCP entry point* [TypeScript source, commit bd99f13071b797561003d461d0278063314e2398]. GitHub. https://github.com/ardia-browser/plugins/blob/bd99f13071b797561003d461d0278063314e2398/plugins/cli/ts/src/mcp/index.ts. `MCP_HELP` and `mcpMain` identify stdio and the browse daemon.
[^mcp-tools]: Ardia Browser. (2026). *MCP tools* [TypeScript source, commit bd99f13071b797561003d461d0278063314e2398]. GitHub. https://github.com/ardia-browser/plugins/blob/bd99f13071b797561003d461d0278063314e2398/plugins/cli/ts/src/mcp/tools.ts. `TOOLS` and `INSTRUCTIONS` expose the broad REPL/command surface and user-tab/logins context.
[^mcp-server]: Ardia Browser. (2026). *MCP server* [TypeScript source, commit bd99f13071b797561003d461d0278063314e2398]. GitHub. https://github.com/ardia-browser/plugins/blob/bd99f13071b797561003d461d0278063314e2398/plugins/cli/ts/src/mcp/server.ts. `callTool`, `readResource` and `serveStdio` are the inspected dispatch/context/transport evidence.
[^plugins]: Ardia Browser. (n.d.). *Ardia plugins* [Source repository]. GitHub. https://github.com/ardia-browser/plugins. Distinguishes the bundled CLI from settings add-ons; no installation was performed.
[^cli-plugin]: Ardia Browser. (n.d.). *Command Line*. GitHub. https://github.com/ardia-browser/plugins/tree/main/plugins/cli. Official plugin packaging and execution description; not a recommendation to install it for Option A.
[^nist]: National Institute of Standards and Technology. (2024). *Secure software development practices for generative AI and dual-use foundation models: An SSDF community profile* (NIST SP 800-218A). https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-218A.pdf. Verification/provenance reference; neither a certification nor a source of operator authorization. The PDF, not the earlier unresolved landing-page URLs, is the retained reference.
[^prov]: World Wide Web Consortium. (2013). *PROV-O: The PROV ontology*. https://www.w3.org/TR/prov-o/#Plan. Published vocabulary for a plan as intended steps, distinct from execution evidence.
