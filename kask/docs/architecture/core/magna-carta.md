---
title: "The Magna Carta of hKask"
audience: [architects, users, agents]
last_updated: 2026-12-29
version: "0.42.5"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# The Magna Carta of hKask

## hKask 0.42.5 — A Sovereign In-Process Agent Platform for Human Users with AI Tools

**User Sovereignty is Non-Negotiable.**

---

## Contents

| Section | Description |
|---------|-------------|
| [The Contract](#the-contract) | Core principles of user sovereignty |
| [IS vs OUGHT Status](#is-vs-ought-status) | What is enforced in code today vs the charter's intended surface |
| [Principle 1: User Sovereignty](#principle-1-user-sovereignty) | SOLID-grounded data ownership and atomic consent |
| [Principle 2: Affirmative Consent](#principle-2-affirmative-consent) | Default deny, scoped consent, fail-closed |
| [Principle 3: Generative Space](#principle-3-generative-space) | Settings exposure, user curation, open-source commitment |
| [Principle 4: Clear Boundaries](#principle-4-clear-boundaries) | Capability enforcement of principles 1–3 |
| [Catch and Release](#catch-and-release) | Data sovereignty catch-and-release model |
| [The Curator as Enforcer](#the-curator-as-enforcer) | Curator role in enforcing the Magna Carta |
| [Regulation Integration](#regulation-integration) | Algedonic alerts and sovereignty monitoring |
| [Magna Carta Verifier](#magna-carta-verifier) | Intended (OUGHT) verification skill, triggers, and resolution |
| [Implementation](#implementation) | Code-level enforcement mechanisms |
| [The Promise](#the-promise) | The pledge to users |
| [Enforcement](#enforcement) | Runtime enforcement and audit |
| [References](#references) | Citations and references |
| [Version](#version) | Document version history |

---

## The Contract

hKask operates under a Magna Carta — a charter of liberties that honors user sovereignty above all else. This is not a feature. This is the foundation.

### Core Principles

1. **User Sovereignty** — Data is owned by the user, correctly categorized, portable, and consent is atomic. Grounded in Berners-Lee's SOLID architecture principles.[^solid]
2. **Affirmative Consent** — Default is deny. Nothing passes without an explicit yes. Consent is scoped, versioned, and expiring.
3. **Generative Space** — Within boundaries, hKask is maximally generative. Inference and tooling expose all probabilistic/generative settings to users. No privileged engineer access. Open-source only.
4. **Clear Boundaries** — Principles 1–3 are enforced through explicit capability boundaries. Every agent and template invocation operates within in-process capability allowlists.[^miller-ocap]

---

## IS vs OUGHT Status

The Magna Carta is a **charter (OUGHT)** — it states the sovereignty principles hKask is built to uphold. Some of the surface it names is **live in code (IS)**; the rest is **intended design (OUGHT)** that is not yet enforced. This section is the single source of truth for which is which, so a reader (human or agent) never implements an OUGHT type as if it were live code. Every status claim below was verified by grep of `kask/crates/**/*.rs` and `kask/mcp-servers/**/*.rs` on 2026-09-04 and re-verified 2026-09-28.

### Core-review decision — 2026-09-04

The operator reaffirmed **parent-held delegation grants**: a child request may
narrow, never enlarge, its grant. Implemented and checked
through dispatch plus settings/launch tests: `delegation_grants::parent_allows`
is checked before `McpRuntime::invoke`, independently of the request allowlist.
Configuration is explicit and empty by default (`kask.mcp.delegated_tools`).
Same-UID Unix processes are not OS-isolated by this protocol; tokens are not
PID-bound. See the settings reference for provisioning and revocation behavior.

### Live enforcement (IS)

| Surface | Location | Role |
|---|---|---|
| `Visibility` enum (`Private`/`Shared`/`Public`) | `kask/crates/hkask-types/src/visibility.rs:34-39` | Per-h_mem data-category classification |
| Parent-held delegated-tool grant intersected with the request's tool narrowing | `kask/crates/kask_bridge/src/delegation_grants.rs:28` (mint), `:54` (revoke), `:67` (`worktree_tools` intersection) + the `create_worktree_thread` dispatch (`kask/crates/kask_bridge/src/inference_ipc_server.rs:1431-1445`) | Refuses a `server/tool` outside the intersection before a sibling thread is created; missing grant or narrowing denies. Settings unload revokes before child stop. |
| Per-server MCP env / credential allowlists | `kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS` and `kask/crates/kask_bridge/src/mcp_servers/env.rs:373@build_mcp_server_env` | Scopes credentials per server |
| Call meter / runaway-loop breaker | `hkask-regulation::CallCapManager` (`kask/crates/hkask-regulation/src/energy.rs:132`), charged in `McpRuntime::invoke` (`kask/crates/hkask-mcp/src/runtime.rs`, `McpRuntime::invoke`) | Bounds non-terminating loops and meters usage. **Fail-open** on an unseeded agent — not an authorization gate |

> There is no longer a single "enforcement membrane." Authority is the allowlist
> boundaries whose list the checked caller cannot choose. IPC requests can
> narrow the parent-held grant, never enlarge it.

### Intended design (OUGHT) — NOT in code as of 2026-08-28

The following charter types are **design intentions, not verifiable code**. Each was verified absent by grep of `kask/crates/**/*.rs` and `kask/mcp-servers/**/*.rs` on 2026-09-04:

| Surface | Status | Note |
|---|---|---|
| `DataSovereigntyBoundary` | OUGHT — zero hits | Intended consent-boundary struct |
| `UserSovereigntyState` | OUGHT — zero hits | Intended per-user sovereignty tracking struct |
| `DefaultSpecCurator` / `check_sovereignty` | OUGHT — zero hits | The prior `hkask-pods::curator_agent::DefaultSpecCurator` was deleted with the pod abstraction; no successor exists |
| `SovereigntyConsent` / `DenyAllConsent` | OUGHT — zero hits | Intended consent port and fail-closed default |
| `require_sovereignty` | OUGHT — zero hits | Intended data-class policy gate; not yet enforced |
| `require_capability` | OUGHT — zero hits, and the concept is no longer live per-call | The `is_valid_for` check this once pointed at was removed as vacuous. Per-call capability gating is deliberately not implemented; capability *separation* is, via the allowlists above |
| `SovereigntyChecker` | OUGHT — doc-comment only | Appears only in doc comments at `kask/crates/hkask-types/src/visibility.rs:18-19` and `:29-31`; no struct or impl exists |

No `reg.sovereignty.*` span namespace is registered: with no emitter, the names were removed from `CANONICAL_NAMESPACES` (2026-09-25). Register one only together with the code that emits it.

The live default-deny enforcement is the **parent-held grant plus request narrowing** on `InferenceMethod::CreateWorktreeThread`: absence of either set refuses dispatch before the spawn port is reached (`kask/crates/kask_bridge/src/inference_ipc_server.rs:1542-1554`). Managed MCP tool calls separately pass through `KaskServerTool`/`McpRuntime` under per-server env/credential allowlists and native tool-permission checks (`crates/agent/src/tools/context_server_registry.rs:678,747-789`). A child cannot grant itself permissions by rewriting its request. The `Visibility` enum carries the per-category sovereign/shared/public classification but does not yet expose a `require_sovereignty` gate function. **Do not implement against the OUGHT types in the rest of this document as if they were live code.**

---

## Principle 1: User Sovereignty

Grounded in the SOLID architecture principles[^solid]: true data ownership, fine-grained access control, no implicit sharing, and interoperability.

### Data Sovereignty Boundary

Data sovereignty boundaries implement the principle of informational self-determination:[^westin-data]

> **OUGHT — not implemented.** `DataSovereigntyBoundary` is a charter design
> intention, not live code (zero hits in `kask/crates/`; see
> [IS vs OUGHT Status](#is-vs-ought-status)). The live per-h_mem enforcement is
> the `Visibility` enum at `kask/crates/hkask-types/src/visibility.rs:34-39` and
> the delegated-tool allowlists at the live dispatch surfaces: the
> `CreateWorktreeThread` parent-grant ∩ request-narrowing check and managed MCP
> tool invocation under `KaskServerTool`/`McpRuntime` (see IS vs OUGHT Status).

**Default hKask Configuration:**
- **Sovereign (Private):** episodic_memory, personal_context, capability_tokens, capability_boundaries
- **Shared:** semantic_memory, template_invocations
- **Public:** template_registry

### SOLID Alignment

| SOLID Invariant | hKask Implementation |
|---|---|
| True data ownership | SQLCipher-encrypted local store, `WebID`-scoped access |
| Fine-grained access control | `Visibility` enum on each h_mem (Private/Shared/Public) |
| No implicit sharing | Per-h_mem `Visibility` gating (OUGHT: `SovereigntyChecker::can_access()` + `SovereigntyConsent` port — not yet implemented) |
| Interoperability & portability | Open template registry, standard export formats |

### Atomic Consent

Consent decisions must be unbundled. Each term is a separate, specific consent decision. No bundling multiple complex decisions into a single "I agree." Each consent term must be described in no more than 5 sentences or a standard paragraph.

This is a structural requirement: the composition of consent terms is a sovereignty right. The user has the right to consent to each term individually. This is distinct from the ongoing affirmation of those terms, which is covered by Principle 2.

### Resource Verification

Every resource added to the platform undergoes an initial verification that it is correctly categorized (sovereign/shared/public) and gated at the appropriate level. Ongoing verification is a re-check of that initial verification, not a new analysis. When the set of resources grows large, verification is batched by category.

### Data Portability

Sovereign data must be exportable and not locked into a proprietary format. The verification manifest asserts that export paths exist and produce standard formats.

---

## Principle 2: Affirmative Consent

Default is deny. Nothing passes without an explicit yes. Consent is not a one-time checkbox — it is ongoing.

### Affirmative Consent Model

> **OUGHT — not implemented.** The struct below is the intended (OUGHT) design
> specification, not live code (`DataSovereigntyBoundary` has zero hits in
> `kask/crates/`; see [IS vs OUGHT Status](#is-vs-ought-status)). There is no
> `requires_affirmative_consent` runtime bool today.

The intended runtime type is a `bool` (`requires_affirmative_consent: bool`); the intended `DataSovereigntyBoundary::hkask_default()` would set it to `true`, satisfying the "default deny" charter.

**OUGHT — Not Implemented.** No `DataSovereigntyBoundary` exists in `kask/crates/` as of 2026-08-28.

```rust
// OUGHT — intended design; not yet implemented in hkask-types
pub struct DataSovereigntyBoundary {
    // ...sovereign_data, shared_data, public_data...
    pub(crate) requires_affirmative_consent: bool,
}

impl DataSovereigntyBoundary {
    pub fn requires_affirmative_consent(&self) -> bool {
        self.requires_affirmative_consent
    }
}
```

The name "Affirmative Consent" describes what the system *does* — require explicit affirmative consent. The default is deny, consent is required.

### Consent Scope, Versioning, and Expiration

Consent grants are not indefinite blanket permissions. Each consent grant is:

- **Scoped** to specific categories and resource versions
- **Version-bound** — consent must be re-affirmed when a resource used in a category is upgraded to a new version
- **Time-bound** — consent grants can have expiration dates and must be re-affirmed at expiration

When categories or resources change, existing consent grants for those categories are invalidated and must be re-granted.

### Hierarchical Consent Structures

A human user may define consent structures at different granularities:

| Level | Description |
|---|---|
| Master consent | Covers all agents for the user |
| Per-agent consent | Specific to a single agent |
| Per-agent-type consent | One structure for bots (A2A interaction), another for the user's agent (H2A bridging) |

Most-specific grant wins. The verification manifest asserts that consent resolution follows this hierarchy.

### Fail-Closed Default

`DenyAllConsent` is the **intended** default implementation (OUGHT — not yet implemented in code as of 2026-08-28; zero hits in `kask/crates/`, see [IS vs OUGHT Status](#is-vs-ought-status)) — it denies everything until explicitly granted. If the consent port is misconfigured or missing, the system denies all access. Sovereignty must fail closed. The intended `DataSovereigntyBoundary::hkask_default()` (OUGHT — not yet implemented) would set `requires_affirmative_consent = true`, which would be the structural expression of this default-deny principle. The live default-deny enforcement today is the parent-held grant ∩ request narrowing on `InferenceMethod::CreateWorktreeThread` (`kask/crates/kask_bridge/src/inference_ipc_server.rs:1542-1554`) plus the managed MCP tool permission/allowlist boundary (`crates/agent/src/tools/context_server_registry.rs:678,747-789`) — a worktree request outside the declared narrowing, or declaring none, is refused before dispatch. No generic `tool_invoke` method exists.

---

## Principle 3: Generative Space

Within boundaries, hKask is maximally generative. This is not a ban on constraints — it is a commitment to exposing all options and allowing the user to curate their own experience.

### Settings Exposure

Inference and tooling must expose all probabilistic/generative settings to users — temperature, top-k, top-p, repeat penalty, and any other parameters the underlying model or tool supports. No settings are hidden or admin-gated. After the in-process pivot, the user-facing inference settings surface is zed's `KaskSettings` (D9a), which configures the `LanguageModelInferencePort` in `kask_bridge` (`kask/crates/kask_bridge/src/inference_chat.rs:542-554`) over zed's `LanguageModelRegistry`. Whatever providers the user has configured in zed are the providers hKask uses: Zed Cloud, OpenRouter, local Ollama/llama.cpp/LM Studio, RunPod, explicitly configured compatible endpoints, and the restored Mistral/DeepSeek/OpenCode open-model frameworks. D131/D132 removed the direct Anthropic, OpenAI, Google/Gemini, xAI, Vercel, Copilot, and Codestral gateways; D133 restored the open-model frameworks. The old `InferenceRouter` with 9 hard-coded providers is gone entirely — zero hits in `kask/crates/` and `kask/mcp-servers/` as of 2026-08-28.

### No Privileged Engineer Access

Internal engineers and users must have equal access to generative settings. There is no "engineer mode" that exposes more options than what is available to users. The principle is: if an internal engineer can adjust a parameter, the user can too.

### Open-Source Commitment

Generativity requires that resource providers expose their weights and settings options to users in the same way they expose them to their internal engineers. Closed-weight and closed-code projects cannot satisfy this requirement — the decision to be closed makes sovereignty, consent, and generativity impossible to verify. hKask is fundamentally limited to partnering with and connecting to open-source projects.

### User Curation, Not System Imposition

Constraints are user-curated, not system-imposed. The user selects and adjusts these tools.

### Non-Normativity

User preferences are inherently idiosyncratic and diverge from LLM aggregate defaults. The system does not force alignment toward aggregate norms. One of the hardest elements of the alignment problem is the difference between the user's first-person perspective and the LLM's third-person aggregate design. Non-normativity means the user's first-person perspective takes precedence over the LLM's default programming.

---

## Principle 4: Clear Boundaries

Principles 1–3 are enforced through explicit capability boundaries — **allowlists
held outside the caller**, not per-call tokens.

### Dual Enforcement Gate

The charter specifies two gates for every resource access. **Neither is a
per-call capability token today.**

1. **`require_capability` (partially live — as separation, not per-call gating)** —
   The per-call token check this once named was removed on 2026-08-12 as vacuous
  : every production mint site set the token's `resource_id` from the
   tool name it then invoked, so the check compared a value against itself and
   denied nothing. What *is* live is capability **separation** — which tools a
   caller may reach at all:
   - the parent-held delegated-tool grant (`kask/crates/kask_bridge/src/delegation_grants.rs:28`)
     intersected with the request's tool narrowing at the inference IPC
     `create_worktree_thread` dispatch
     (`kask/crates/kask_bridge/src/inference_ipc_server.rs:1431-1445`), fail-closed on a
     missing narrowing;
   - the per-server MCP env/credential allowlists (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS`).
2. **`require_sovereignty` (OUGHT — not yet enforced)** — Verify the data
   category access is permitted by the user's sovereignty boundary and explicit
   consent. Zero hits in `kask/crates/` as of 2026-08-28; no `SovereigntyChecker`
   struct or `require_sovereignty` function exists. See
   [IS vs OUGHT Status](#is-vs-ought-status).

The charter's intent is that no code path bypasses both gates. **Today the live
authority is the allowlist set above**; the sovereignty gate is not implemented,
and per-call capability gating was deliberately removed rather than repaired — a
check whose authority list is chosen by the party being checked is not a gate.

### Boundary Properties

- **Caller-independent authority** — An allowlist is a gate only because the
  caller does not choose its contents. This is the property the deleted token
  lacked.
- **Enforced before dispatch** — `dispatch_create_worktree_thread` computes the
  parent-held grant ∩ the requested narrowing before the spawn port is reached,
  so the child cannot widen its own authority
  (`kask/crates/kask_bridge/src/inference_ipc_server.rs:1542-1554`).
- **Fail-closed on absence** — A `CreateWorktreeThread` request with no grant or
  no explicit narrowing is refused outright, never treated as an implicit
  grant-all. There is no generic `tool_invoke` method: managed MCP tool calls
  pass through `KaskServerTool`/`McpRuntime` under per-server env/credential
  allowlists and native tool-permission checks
  (`crates/agent/src/tools/context_server_registry.rs:678,747-789`).
- **No admin override** — There is no "god token" or admin bypass; there is no
  token at all. `McpRuntime::invoke` takes an `agent: WebID` used solely for call
  metering and span attribution.

### Capability and Generative Access

Access to generative settings (P3) is obtained through the affirmative consent
process (P2). The allowlist boundaries gate what an agent can reach, but P3
ensures those boundaries are equally and transparently accessible through the
consent hierarchy. No special role or elevated capability is required beyond what
P2's affirmative consent provides.

### Verification as Holistic Enforcement

Principle 4 is verified by checking that P1–P3 are correctly implemented as capability boundaries. This is the structural audit that confirms the gates exist and are not bypassable — authority is exercised only through caller-external allowlists; there is no per-call capability token to check (the token gate was removed 2026-08-12 as vacuous; see the Dual Enforcement Gate above).

---

## Catch and Release

| Catch | Release |
|-------|---------|
| Capability boundaries | Generative template space |
| Sovereignty enforcement | High-temp anti-normative generation |
| Affirmative consent | User-curated experience |
| Variety monitoring | Clean, merged code |
| Algedonic alerts | Tools for user sovereignty |

**The Catch:** We create boundaries that protect user sovereignty.

**The Release:** Within those boundaries, we provide the most generative tool surface possible — skills, MCP servers, and LLM access for human users.

The catch-and-release dialectic mirrors the Viable System Model's balance between regulation and autonomy:[^beer-vsm]

This is not a contradiction. This is the core.

---

## The Curator as Enforcer

The Curator is not just a quality gate. The Curator is the Magna Carta enforcer, maintaining requisite variety through curation decisions:[^ashby-law]

> **OUGHT — charter role.** The sovereignty and consent checking duties below
> are the Curator's intended charter duties. The live enforcement is the
> parent-grant ∩ request-narrowing check on `CreateWorktreeThread` and the
> managed MCP tool permission/allowlist boundary; the
> `SovereigntyChecker` / `require_sovereignty` surface is not yet implemented
> (see [IS vs OUGHT Status](#is-vs-ought-status)).

### Curator Responsibilities

1. **Capability Verification** — Verify capability tokens before any action
2. **Sovereignty Checking** — Ensure user sovereignty is not compromised
3. **Consent Verification** — Verify that affirmative consent is granted and current
4. **Variety Tracking** — Monitor Regulation variety counter
5. **Algedonic Alerts** — Trigger alerts when:
   - Variety deficit > 100
   - Sovereignty compromised
   - Consent violation detected
6. **Magna Carta Verification** — Review and resolve verification findings with the human user or the user's agent

### Curation Decisions

| Decision | Meaning | Sovereignty Impact |
|----------|---------|-------------------|
| Merge | Output is valid | Increases variety (good) |
| Discard | Output broken | Maintains variety |
| Revise | Needs work | Decreases variety (delay) |
| Defer | More info needed | Decreases variety (delay) |

---

## Regulation Integration

The Cybernetic Nervous System monitors, providing algedonic signaling from the Viable System Model:[^beer-vsm]

1. **Variety Counter (IS)** — Tracks governed tool and domain variety across `McpRuntime` invocations
2. **Sovereignty Alerts (OUGHT — not yet enforced)** — Charter intent: enforce Magna Carta; `require_sovereignty` not yet implemented
3. **Consent Alerts (OUGHT — not yet enforced)** — Charter intent: track consent scope, version, and expiration; `SovereigntyConsent` not yet implemented

**Algedonic Alert Threshold:** Variety deficit > 100

When triggered, the Curator escalates to:
- The human user or the user's agent (via the agent panel, where the Curator is a native in-process agent — D2)
- External audit trail (Regulation spans)

> **Note (v0.31.0, in-process pivot):** The "System administrator" escalation target is removed. hKask is single-user in-process; there is no sysadmin role. The Curator escalates to the user through the agent panel.

---

### Magna Carta Verifier

> **OUGHT — the verifier skill does not exist.** There is no
> `.agents/skills/magna-carta-verifier/` directory (verified 2026-09-04,
> re-verified 2026-09-28);
> the skill structure, manifests, and assertion tables below are the
> **intended design**, not a shipping surface. The former
> `principle-constraints` skill was deleted 2026-09-24 as one of five
> obsolete skills (commit `5eed0134bf`); the live principle-verification
> surface is the governance inventory
> `kask/docs/architecture/principle-constraints.yaml` (one approved
> principle, `self-change-acceptance`, with six active constraint entries),
> structurally validated by `kask/scripts/check-principle-constraints.sh`
> (which runs the `check_principle_constraints` binary from
> `hkask-regulation`). The assertions below
> reference `SovereigntyChecker` and `require_sovereignty` as the
> enforcement gate; both are charter design intentions, not verifiable
> code (`SovereigntyChecker` appears only in doc comments at
> `kask/crates/hkask-types/src/visibility.rs:18-19, 29-31`; `require_sovereignty` has
> zero hits). The manifest's `gate: require_sovereignty` field describes
> the intended (OUGHT) surface. The live denial gate is the delegated-tool
> allowlists at the two live dispatch surfaces: the worktree-thread
> parent-grant ∩ request-narrowing check
> (`kask/crates/kask_bridge/src/inference_ipc_server.rs:1542-1554`) and managed
> MCP tool invocation under `KaskServerTool`/`McpRuntime`
> (`crates/agent/src/tools/context_server_registry.rs:678,747-789`). No generic
> `tool_invoke` method exists. See
> [IS vs OUGHT Status](#is-vs-ought-status).

The intended verifier would verify each principle using YAML manifests and Jinja2 templates, anchored to the principles for stability as implementations evolve.

### Skill Structure

```
.agents/skills/magna-carta-verifier/
  SKILL.md                              # Skill definition, triggers, resolution process
  manifests/
    p1-user-sovereignty.yaml             # Assertions for User Sovereignty
    p2-affirmative-consent.yaml          # Assertions for Affirmative Consent
    p3-generative-space.yaml             # Assertions for Generative Space
    p4-clear-boundaries.yaml             # Assertions for capability boundary verification
  templates/
    verification-procedure.md.j2         # How to verify each assertion
    verification-report.md.j2            # Findings, gaps, status
    test-case.rs.j2                      # Rust test cases rendered as code blocks
```

### Manifest Structure

Each manifest declares assertions anchored to a principle:

```yaml
principle: user_sovereignty  # or affirmative_consent, generative_space, clear_boundaries
version: "0.1.0"
description: "..."

assertions:
  - id: p1a
    name: sovereign_data_gated
    claim: "Every code path to sovereign data is gated by SovereigntyChecker"
    method: structural_audit  # or behavioral_probe, resource_verification, absence_check
    targets:
      - crate: hkask-types (replaces deleted hkask-pods)
        module: visibility
        methods: [ingest_turn, recall_context, recall_thread]  # the live MemoryPort surface (kask/crates/hkask-types/src/ports/memory_port.rs:94,106,124)
        gate: require_sovereignty
```

### Verification Methods

| Method | Description |
|--------|-------------|
| `structural_audit` | Enumerate access paths and verify gates exist |
| `behavioral_probe` | Generate access attempts and verify denial |
| `resource_verification` | Verify resource categorization at onboarding; re-check on change |
| `absence_check` | Verify that prohibited constructs (hidden gates, admin overrides) do not exist |

### Assertion Summary

| ID | Principle | Assertion | Method |
|----|-----------|-----------|--------|
| p1a | User Sovereignty | Every code path to sovereign data is gated by `SovereigntyChecker` *(OUGHT — not yet implemented)* | Structural audit |
| p1b | User Sovereignty | Non-owner access to sovereign data is denied | Behavioral probes |
| p1c | User Sovereignty | Every resource is correctly categorized before platform entry | Resource verification |
| p1d | User Sovereignty | Sovereign data is portable and not locked into proprietary format | Structural audit |
| p1e | User Sovereignty | Consent terms are atomic — unbundled, specific, ≤5 sentences per term | Structural audit |
| p2a | Affirmative Consent | Default is deny — no access without explicit consent grant | Structural + behavioral |
| p2b | Affirmative Consent | Consent grants are scoped to specific categories and resource versions | Structural |
| p2c | Affirmative Consent | Consent grants expire by date or resource version upgrade | Structural + behavioral |
| p2d | Affirmative Consent | Consent structures are hierarchical (master → per-agent → per-agent-type) | Structural |
| p2e | Affirmative Consent | Fail-closed: misconfiguration or missing wiring defaults to deny | Behavioral |
| p3a | Generative Space | Inference and tooling expose all probabilistic/generative settings to users | Structural |
| p3b | Generative Space | Internal engineers and users have equal access to generative settings | Absence check |
| p3c | Generative Space | Generative resources are open-source with exposed weights and settings | Structural + behavioral |
| p3e | Generative Space | User preference overrides take precedence over LLM aggregate defaults | Absence check |
| p4a | Clear Boundaries | Every access path goes through capability-separation allowlists *(IS; per-call `require_capability` removed)* + `require_sovereignty` *(OUGHT — not yet enforced)* | Structural + behavioral |
| p4b | Clear Boundaries | Tool authority is allowlisted outside the caller (the parent grant intersected with the IPC tool narrowing, per-server env) — the per-call token check was removed as vacuous | Structural |
| p4c | Clear Boundaries | Generative settings tokens obtainable through P2's affirmative consent | Structural |
| p4d | Clear Boundaries | Connected inference providers expose settings (open-source requirement) | Structural |

### Triggers

Verification is triggered by (all OUGHT — no verifier runs at start-up today):

| Trigger | When |
|---------|------|
| Start-up | Intended: verification runs when zed-kask starts (composition root — `crates/zed/src/main.rs`) |
| Expiration | Consent grants expire → re-verification scheduled |
| User change | New consent, settings change, new API key → re-verify affected assertions |
| Resource/service change | New version of MCP server, inference provider, or model → re-verify affected assertions |

### Resolution Process

When an assertion fails, the verification report is escalated to the Curator. The Curator reviews the finding with the human user or the user's agent in a chat session. The resolution process is defined by the user in collaboration with the Curator — the user instructs the Curator on how to resolve issues, and the Curator follows that process.

---

### Implementation

> **IS/OUGHT reminder.** The code blocks below are **all OUGHT** (intended
> design, not live code). Every type named here —
> `DataSovereigntyBoundary`, `UserSovereigntyState`, `DefaultSpecCurator`,
> `check_sovereignty`, `SovereigntyChecker`, `SovereigntyConsent`,
> `DenyAllConsent`, `require_sovereignty` — has zero hits in `kask/crates/` and
> `kask/mcp-servers/` as of 2026-08-28 (see
> [IS vs OUGHT Status](#is-vs-ought-status)). The live per-h_mem enforcement is
> the `Visibility` enum at `kask/crates/hkask-types/src/visibility.rs:34-39`;
> the live denial gates are the worktree-thread parent-grant ∩
> request-narrowing check
> (`kask/crates/kask_bridge/src/inference_ipc_server.rs:1542-1554`) and managed
> MCP tool invocation under `KaskServerTool`/`McpRuntime`
> (`crates/agent/src/tools/context_server_registry.rs:678,747-789`), with the
> runaway-loop call breaker charged in `McpRuntime::invoke`
> (`kask/crates/hkask-mcp/src/runtime.rs`, `McpRuntime::invoke`). No generic
> `tool_invoke` method exists. Treat every block below as OUGHT, not IS.

### Sovereignty State Tracking

Sovereignty state tracking implements privacy-by-design principles:[^solove-taxonomy]

**OUGHT — Not Implemented.** `UserSovereigntyState` has zero hits in `kask/crates/` as of 2026-08-28.

```rust
// OUGHT — intended design; not yet implemented in hkask-types
pub struct UserSovereigntyState {
    pub boundary: DataSovereigntyBoundary,
    pub explicit_consent: bool,
    pub last_check: chrono::DateTime<chrono::Utc>,
}
```

### Curator Pipeline Integration (OUGHT — not yet implemented)

The `DefaultSpecCurator` is the **intended** curator that enforces the Magna Carta. It would record sovereignty checks as `reg.sovereignty.checked` `RegulationRecord`s when an event sink is wired. The per-user data directory's `SovereigntyChecker` (OUGHT) would enforce the sovereignty policy on every memory access. Neither type exists in code as of 2026-08-28 (zero hits in `kask/crates/`); the `hkask-pods::curator_agent::DefaultSpecCurator` was deleted with the pod abstraction and has no successor yet.

**OUGHT — Not Implemented.** Neither `DefaultSpecCurator` nor `SovereigntyChecker` exists in `kask/crates/` as of 2026-08-28.

```rust
// OUGHT — intended design; not yet implemented in zed-kask
impl DefaultSpecCurator {
    /// Record a sovereignty check for a spec evaluation.
    /// Emits a `reg.sovereignty.checked` RegulationRecord (CyclePhase::Compare).
    pub fn check_sovereignty(&self, spec_id: &str, categories: &[String]) { /* ... */ }
}

// OUGHT — intended design; not yet implemented in hkask-types::visibility
impl SovereigntyChecker {
    /// Enforce the Magna Carta's data-sovereignty policy on access.
    /// Complements `require_capability` with the data-class policy.
    pub fn require_sovereignty(
        &self,
        category: &DataCategory,
        requester: &WebID,
    ) -> Result<(), SovereigntyDenied> { /* ... */ }
}
```

---

## The Promise

**To Users:** Your sovereignty is non-negotiable. Your data is yours. Your agents serve you. You consent to each term individually — no bundling, no hidden terms, no indefinite grants.[^westin-data]

**To Builders:** Within these boundaries, build freely. All settings are exposed. All tools are available. User-curated, not system-imposed.

**To Acquirers:** Affirmative consent is required. Consent must be explicit, scoped, versioned, and expiring. No speculative judgment.

---

## Enforcement

The Magna Carta is not aspirational. It is enforced:

1. **Capability Boundaries (IS)** — The parent-held grant ∩ request narrowing on `CreateWorktreeThread` verifies authority before dispatch (`kask/crates/kask_bridge/src/inference_ipc_server.rs:1542-1554`), and managed MCP tools pass through per-server env/credential allowlists and native tool-permission checks (`crates/agent/src/tools/context_server_registry.rs:678,747-789`)[^miller-ocap]
2. **Sovereignty Checks (OUGHT — not yet enforced)** — The charter intent is that every invocation is sovereignty-checked; `require_sovereignty` is not yet implemented (see [IS vs OUGHT Status](#is-vs-ought-status))
3. **Consent Verification (OUGHT — not yet enforced)** — Scoped, versioned, expiring consent is the charter intent; `SovereigntyConsent`/`DenyAllConsent` are not yet implemented
4. **Regulation Alerts (IS)** — Violations of the live capability gate trigger `Regulation` alerts
5. **Magna Carta Verifier (OUGHT — not implemented)** — YAML manifests and Jinja2 templates are the intended verification surface; no `magna-carta-verifier` skill exists (verified 2026-09-04, re-verified 2026-09-28). The live principle-verification surface is the governance inventory `kask/docs/architecture/principle-constraints.yaml`, structurally validated by `kask/scripts/check-principle-constraints.sh`. (The deleted `kask sovereignty verify` CLI and the deleted `reg_verify_magna_carta` MCP tool from `hkask-mcp-regulation` are both gone. The former kask panel (D10) surface was also deleted.)
6. **Audit Trail** — All decisions recorded

---

## References

[^solid]: Berners-Lee, T. (2018). *SOLID: Social Linked Data*. https://solidproject.org/
[^beer-vsm]: Beer, S. (1972). *Brain of the Firm*. Penguin Books. Viable System Model, algedonic alerts.
[^ashby-law]: Ashby, W. R. (1956). *An Introduction to Cybernetics*. Chapman & Hall. Law of Requisite Variety.
[^miller-ocap]: Miller, M. S. (2006). *Robust composition: Towards a unified approach to access control and concurrency control* [Doctoral dissertation, Johns Hopkins University].
[^westin-data]: Westin, A. F. (1967). *Privacy and Freedom*. Atheneum. Foundational framework for data sovereignty and informational self-determination.
[^solove-taxonomy]: Solove, D. J. (2006). A taxonomy of privacy. *University of Pennsylvania Law Review*, 154(3), 477–560. https://doi.org/10.2307/40041379

- Companion charter: [`magnifica-humanitas.md`](magnifica-humanitas.md) — the values charter. This charter limits the system's power over the **user**; that charter grounds architecture principles P1–P12 in the dignity of the human **person**, distilled from *Magnifica Humanitas* (Leo XIV, 2026).

---



## Version

ℏKask v0.40.0 — A Sovereign In-Process Agent Platform for Human Users with AI Tools

*As simple as possible, but no simpler.*

*Rust is the loom. YAML is the thread. Sovereignty is the foundation.*