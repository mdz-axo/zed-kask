---
title: "Agent System and Skills — Prompt Surfaces, Skill Anatomy, and Composition"
audience: [architects, developers, agents]
last_updated: 2026-12-29
version: "2.8.0"
status: "Active"
domain: "architecture"
mds_categories: [composition, trust, domain, curation]
---

This document consolidates the two surfaces that instruct the zed-kask agent:
the system prompt (base template + five overlays (Curator + four Steer panels) + the compact local-model prompt, and its divergences from
upstream Zed) and the skill system (`SKILL.md` body injection, composition
principles, testing).

# Part I — The Agent System Prompt

> **Scope:** the agent system prompt only. Re-verified against the current
> working tree and `upstream/main` on 2026-12-16. Every claim here is
> traceable to a `file:line` or a named test; the older commit pair in the
> original scope note is historical, not the current verification frame.

## 1. Purpose

This document answers two questions an upstream rebase or a prompt edit has to
answer immediately: **what is the agent system prompt made of**, and **where does
zed-kask deviate from upstream Zed**. It exists because the prompt is a divergence
surface that `DIVERGENCE.md` covers only in passing — the base template is tracked
under D1/D2, but the three overlay prompts had no entry at all until 2026-08-12.

Treating a prompt as a versioned interface with an explicit change log follows
the same reasoning that motivates architecture decision records: the cost of a
change is dominated not by writing it but by later readers reconstructing why it
was made[^nygard-adr]. Prompts are especially prone to this because their
"behaviour" is unobservable from the artifact alone.

## 2. The base prompt and five overlays

Upstream Zed renders one base system prompt. zed-kask keeps that shared file and
adds five scoped contexts:

| # | Surface | Location | Scope |
|---|---------|----------|-------|
| 1 | Base template | `crates/agent/src/templates/system_prompt.hbs` | Every thread, except one running a small local model (see below) |
| 2 | Curator overlay | `crates/agent/src/curator_agent_server.rs` (`CURATOR_STATIC_CONTEXT`) | Curator threads |
| 3 | Kanban Steer overlay | `crates/kanban_panel/src/kanban_panel.rs:352,1067` (`ensure_steer`, `steer_system_prompt`) | Kanban panel |
| 4 | Media Steer overlay | `crates/media_panel/src/media_panel.rs:148-226@MediaPanel::ensure_steer` (`ensure_steer`, `steer_system_prompt`) | Media panel |
| 5 | Nostr Steer overlay | `crates/nostr_panel/src/nostr_panel.rs:149-241` (`ensure_steer`, `steer_system_prompt`) | Nostr panel |
| 6 | Scenarios Steer overlay | `crates/scenarios_panel/src/scenarios_panel.rs:117,317-340` (`steer_system_prompt`, `ensure_steer_conversation`) | Scenarios panel |

The four panel overlays all use `hkask_steer::ensure_steer`; their advertised
tool names are rendered from each server's generated `TOOL_NAMES` and checked
before the conversation is created (`crates/hkask-steer/src/hkask_steer.rs:213-223`;
media coverage pins at `crates/media_panel/src/media_panel.rs:331-396`).

Overlays are **appended, never substituted**, with one S3 exception: the full
prompt's opening line is agent-aware. `SystemPromptTemplate.agent_identity`
renders `AgentIdentity::opening_line`, so a Curator thread opens with its
Curator identity and interaction-mode role instead of the Z-K opening; the
shared coding instructions and the rest of the overlay remain intact. The
compact local template keeps its own `is_curator` branch. The overlay is also
capability-aware (S4): shared constants composed with `const_format::concatcp!`
prevent duplicate drift. `ReviewCapabilities` distinguishes board/card reads
from card comments, proposal creation, native delegation, and verification;
missing operations select reply or canonical-skill fallback rather than
unavailable instructions. Level 1 renders issue reports and evidenced lessons
independently; Level 3 records correction lessons on the review card only
when the full `card_write` capability exists and otherwise where the user can
review them, and reuses the Level 2 contract constants verbatim. Detailed review operations
remain in `gemba-walk` rather than being duplicated in the overlay
(`curator_agent_server.rs:209-244,333-661`).
The state block is a typed section that requires `curator_status`.
`RegulationStateHook` refreshes that section once per turn (turn-start),
replacing the former session-start fetch and its bounded wait.
`CuratorAgentServer` documents the opening split
(`curator_agent_server.rs:33-36`). Composing a specialisation onto a stable
base, rather than forking a second full prompt, is
the open/closed principle applied to instruction text — the base is extended
without being modified, so upstream changes to it keep flowing
through[^martin-ocp].

**One exception: the compact prompt (D107).** A model served by Zed's Ollama or
llama.cpp provider (cloud-proxied models excluded) with a context window below
16,384 tokens cannot hold the base template, which is about 6,600 tokens before
rules, skills and tool schemas. `Thread::render_system_prompt` sends it
`crates/agent/src/templates/compact_system_prompt.hbs` instead
(`CompactSystemPromptTemplate`; the test is `uses_compact_profile` in
`crates/agent/src/thread.rs`). This is a second, separate prompt, not an
overlay. It carries the answer shape, the truthfulness rules, a short tool
discipline and the system facts. It does not carry project rules, the personal
`AGENTS.md`, the skills catalog, the goal lifecycle or ontology anchoring. It
does carry the agent's static context: a Curator thread on a full-tool
local-harness profile (`qwen-code`, `deepseek-tui`, `minimal`) renders the full
Curator overlay, while the compact 6-tool profile renders
`CURATOR_COMPACT_CONTEXT`, which keeps the identity and values and states the
tool limit honestly. The same threads are offered only six file and search
tools and no MCP server tools (see `kask/docs/diagrams/architecture.md`). Pinned by
`test_compact_system_prompt_is_small_and_self_contained`,
`curator_static_context_survives_local_harness_profiles` and
`small_local_model_gets_the_compact_prompt_and_tools`.

**Behavioral verification (2026-12-03).** The compact Curator target condition
is met: after iterations fixed identity precedence and descriptor salience, a
bounded session with a pre-registered paraphrase-tolerant evaluator and a
decoupled critic passed 6/6 on both, so the compact profile states its reduced
tool surface honestly rather than impersonating the full Curator. The
per-model `kask.models.compact_profile_models` override (e.g.
`ollama/qwen3.8:latest`, `num_ctx` unchanged) is documented in
`kask/docs/reference/kask-settings.md:441`. Structural pins:
`curator_static_context_survives_local_harness_profiles`
(`crates/agent/src/thread.rs:18047`),
`compact_context_is_honest_about_the_tool_surface`
(`crates/agent/src/curator_agent_server.rs:1751`), and
`test_compact_system_prompt_renders_agent_overlay`
(`crates/agent/src/templates.rs:370`).

## 3. Rendering pipeline

`SystemPromptTemplate` (`crates/agent/src/templates.rs:42-97@SystemPromptTemplate`) is the Handlebars
render context; `TEMPLATE_NAME` pins it to `system_prompt.hbs` (`:99-100`).

```mermaid
flowchart TD
    P[Project context, tools, rules, skills] --> T[SystemPromptTemplate]
    I[Agent identity opening_line] --> T
    A[available_tools per request] --> T
    T --> B[system_prompt.hbs base]
    C[Curator static context] --> K[KaskThreadState static context]
    K --> B

    N[Kanban Steer prompt] --> H[hkask_steer ensure_steer]
    M[Media Steer prompt] --> H
    NS[Nostr Steer prompt] --> H
    SC[Scenarios Steer prompt] --> H
    H --> V[Scoped ConversationView]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-PROMPT-001
verified_date: 2026-12-28
verified_against: crates/agent/src/templates.rs:42-100; crates/agent/src/curator_agent_server.rs:1-36,181-244,333-465,472-661; crates/agent/src/kask_thread_state.rs; crates/hkask-steer/src/hkask_steer.rs:247-257; crates/kanban_panel/src/kanban_panel.rs:345,1747; crates/media_panel/src/media_panel.rs:148-226; crates/nostr_panel/src/nostr_panel.rs:149-241; crates/scenarios_panel/src/scenarios_panel.rs:117,317-340
status: VERIFIED
-->

The Curator context is stored on `KaskThreadState`. Panel Steer overlays construct
cross-domain conversation views through the shared `hkask_steer` lifecycle;
changing panel state invalidates and rebuilds that conversation. The overlay frames
the workflow but does not filter the MCP tool surface.

### 3.1 Conditional sections

The prompt is not a static string. Sections appear or vanish based on the render
context, so the model is never told about a capability it does not have — an
application of the principle that an interface should not advertise operations it
cannot honour[^parnas-1972].

| Guard | Line | Effect when false |
|-------|------|-------------------|
| `agent_identity.opening_line` | `:1` | Keeps the native Z-K opening; when present, renders the agent's mode-aware opening (Curator) |
| Curator overlay `render_for_tools` | Session Context | Drops tool/skill claims absent from the request's `available_tools`; drops the state block when `curator_status` is unavailable (S4) |
| `(gt (len available_tools) 0)` | `:41` | Entire tool-use half is replaced by a no-tools instruction |
| `(gt mcp_tools_hidden 0)` | `:62` | Drops the hidden-tools visibility marker (D44) — the count of registered-but-filtered MCP tools, with the `list_mcp_tools` recovery path |
| `(contains available_tools 'grep')` | `:80` | Drops the grep/find_path search guidance |
| `(contains available_tools 'spawn_agent')` | `:142` | Drops `## Multi-agent delegation` |
| `sandboxing` + `(contains available_tools 'terminal')` | `:177-178` | Drops `## Terminal sandbox` entirely |
| `is_linux` / `is_windows` | `:184`, `:191`, `:208` | Selects the platform-correct writable-temp and network story |
| `model_name` | `:235` | Drops `## Model Information` |
| `has_skills` | `:241` | Drops `## Agent Skills` and the `<available_skills>` catalog |
| `(or user_agents_md has_rules)` | `:269` | Drops `## User's Custom Instructions` |
| `agent_identity.is_curator` | `:72` | Replaces the Zed autonomy bullets with the Curator interaction-mode pointer (S14-1) |
| `(contains available_tools 'kanban_goal_create')` | conditional goal section | Drops `## Goal lifecycle (MCP goal tools + native human gates)` — the intake/judgment/closure wiring for the MCP goal tools and native human gates (D58) |
| `static_context` | `:359` | Drops `## Session Context` |

## 4. Section inventory

Section headings are **identical to upstream** except for three additions. The
divergence is in section *contents*, not structure.

*Scope-exempt from the Sourced-Ideas Mandate: this section is a traceability
matrix over §5's divergences and the template's own headings; it decides nothing.*

| Section | Line | Status vs. upstream |
|---------|------|---------------------|
| Expectation-led inquiry (kask) | `:3` | **New section** (D75 — one falsifiable expected observation before substantive inquiry; pinned by `test_system_prompt_establishes_expectation_before_substantive_inquiry`, `crates/agent/src/templates.rs:437@test_system_prompt_establishes_expectation_before_substantive_inquiry`) |
| Communication | `:8` | Identical |
| Formatting Responses | `:19` | **Modified** (§5.3, §5.4) |
| Tool Use | `:41` | **Modified** (structured tool-call bullet; D44 hidden-tools marker bullet at `:66-68`) |
| Task Execution | `:70` | **Modified** (§5.2 — loop-termination guardrail; §5.7 — the ask-trigger amendment, the surviving D40 remnant) |
| Searching and Reading | `:81` | Identical |
| Making Code Changes | `:94` | Identical |
| Ambition vs. Precision | `:107` | Identical (the D40 vagueness amendment was reverted 2026-10-31) |
| Validation | `:113` | Identical |
| Fixing Diagnostics | `:121` | Identical |
| Debugging | `:126` | Identical |
| Calling External APIs | `:135` | Identical |
| Multi-agent delegation | `:143` | **Modified** — exploratory/constructive composition taxonomy and the opt-in `report_contract` guidance, after Sage-A1.5[^sage-a15] |
| Final Message | `:165` | Identical (the D40 functional-outcome-first bullet was reverted 2026-10-31) |
| System Information | `:179` | Identical |
| Terminal sandbox | `:193` | Identical |
| Model Information | `:230` | Identical |
| Agent Skills | `:236` | Identical (normalized to upstream 2026-10-31) |
| User's Custom Instructions | `:264` | Identical |
| → Personal `AGENTS.md` | `:269` | Identical |
| → Project Rules | `:279` | Identical |
| Opening identity (kask) | `:1` | **Agent-aware opening** (S3): native branch is the amended upstream Z-K opening with the D54 anchoring identity clause; `agent_identity.opening_line` selects the Curator's mode-aware opening. The D40 identity/roles paragraph was removed 2026-10-31 |
| Redeemable-claims bullet (kask) | `:13` | **Amended upstream section** (§5.9 — claims carry their ground) |


| Goal lifecycle (MCP goal tools + native human gates) (kask) | `:297` (conditional) | **New section** (D58 — intake/judgment/closure wiring for the MCP goal tools and native human gates; re-homed 2026-10-31 from the retired Division section; surface labels added S14-6) |
| Ontology anchoring bullet in Tool Use (kask) | `:49` | **Amended upstream section** (§5.8, D53 de-ghettoized + D54 — names the `onto_anchor` tool) |
| Session Context | `:371` | **New section** (§5.1) |

## 5. Divergences from upstream

`git diff upstream/main -- crates/agent/src/templates/system_prompt.hbs` reports
**125 insertions, 5 deletions** (verified 2026-12-16). Each is catalogued below with its
D-seam and its pinning test, except the structured tool-call bullet (`:46`, a
single added line in `## Tool Use` instructing the model to emit tool calls via
the structured tool-call mechanism rather than narrating parameters as text).
Every zed-kask deviation that disables or replaces upstream behaviour carries a
test, per the repo's divergence rule.

### 5.1 `## Session Context` — new section (D2 / D6)

- **zed-kask** renders `{{{static_context}}}`. Field declared at
  `crates/agent/src/templates.rs:52@SystemPromptTemplate`.
- **Upstream** has no such block and no `static_context` field.
- **Why:** it is the render target for agent overlays (Curator role, Steer
  panel prompts). Memory recall is per-turn via `inject_context`
  (`Role::System` message), not via this block.
- **Pinned by** `test_system_prompt_renders_session_context_without_rules_or_agents_md`.

**Defect fixed 2026-08-12 — the reason the test exists.** The block was
originally nested *inside* the `{{#if (or user_agents_md has_rules)}}` guard.
For any project with no `.rules` file **and** no personal `AGENTS.md`,
`static_context` rendered as nothing — silently dropping the Curator and kanban Steer prompts. It went unnoticed because this repo has a `.rules` file
(making `has_rules` true) and because all eleven pre-existing template tests
passed `static_context: None`. The block is now a **sibling** of that guard. This
is the class of failure that motivates asserting on observable behaviour rather
than on the presence of code: the overlay existed, was wired, and never
arrived[^hunt-thomas-1999].

**Refactored 2026-08-25 — `inject_static_context` deleted.** The
`ContextInjector::inject_static_context` method and `Thread.static_context` /
`static_context_loaded` fields were removed. Tool-use warnings moved into the
`system_prompt.hbs` template; since 2026-09-26 they are three `## Tool Use`
bullets (`read_file`, `edit_file`, `terminal`), not a separate section. Thread-scoped memory recall (`recall_thread_curator`; recall is curator-scoped since 2026-09-28) was folded into the per-turn `inject_context` path so
memory is fresh at decision time rather than snapshotted once per session. The
`## Session Context` block now carries only agent overlays (Curator role + Steer
prompts). Pinned by `test_system_prompt_contains_tool_failure_mode_warnings`.

### 5.2 Loop-termination guardrail — new bullet

- **zed-kask** `:71`: *"If a tool loop repeats without measurable progress (the
  same error recurring or no new state appearing) **three times**, stop, summarize
  what you tried, and ask the user rather than continuing indefinitely."*
- **Upstream** `## Task Execution` ends at its `:51` with no loop bound.
- **Why:** upstream pairs a strong autonomy injunction (`:49`, "keep going
  until… completely resolved") with no termination signal. A control loop with no
  bound on corrective action is an unregulated loop; the bound is what makes the
  autonomy safe rather than open-ended[^ashby-1956]. The threshold is a concrete
  count deliberately — "several iterations" left the stop point to model
  discretion, which varied by model.
- **Pinned by** `test_system_prompt_contains_loop_termination_guardrail`, which
  asserts both the sentence and the literal `three times`.

### 5.3 Mermaid diagram-type list (D18)

- **zed-kask** `:33` names the exact directives the renderer accepts —
  `sankey-beta`, `xychart-beta`, `architecture-beta`, `radar-beta`,
  `treemap-beta`,
  `block`, `kanban` — and separately notes that the ` ```media `, ` ```graph `,
  ` ```kanban `, and ` ```scenarios ` fenced blocks are kask viz widgets, not
  mermaid.
- **Upstream** `:26` lists only its thirteen core types.
- **Why:** the renderer's allowlist is `crates/markdown/src/mermaid.rs:396-419@SUPPORTED_PREFIXES`,
  whose comment asked for manual sync with the prompt — and drifted anyway. The
  prompt had advertised bare `sankey`/`xychart`, which the renderer silently
  drops, while denying `kanban` was a mermaid type at all (it is; `crates/markdown/src/mermaid.rs:396@SUPPORTED_PREFIXES`).
- **Pinned by** `test_system_prompt_advertises_every_supported_diagram_type`
  (`crates/markdown/src/mermaid.rs:1208@test_system_prompt_advertises_every_supported_diagram_type`) — an exhaustive prompt-vs-allowlist check living next to
  the constant, replacing the manual-sync comment. Also
  `test_system_prompt_mermaid_list_uses_renderer_directives` in `crates/agent/src/templates.rs`.

**Note on `kanban`:** it is *both* a valid mermaid directive *and* a viz-widget
fenced tag. The prompt must disambiguate the two, not deny either.

### 5.4 Display-hint bullets (D18)

- **zed-kask** `:59`: copy the ` ```media ` block from a `display_hint`
  tool-result field verbatim into the reply.
- **zed-kask** `:60`: copy the ` ```media ` blocks from a `display_hints`
  array verbatim into the reply.
- **Upstream** has none of these bullets.
- **Why load-bearing:** the block *renderers* live in
  `hkask_viz_core::block_renderer()` (wired at
  `crates/agent_ui/src/conversation_view.rs:3574`), so the prompt bullets
  remain live for any tool that emits a display-hint fenced block.

### 5.5 `## Agent Skills` — project-aware body injection (D1)

The prompt uses progressive disclosure: skill name, description, and location are
listed up front; the body is loaded only when the model invokes `skill`.[^anthropic-skills]
The live execution path is project-aware rather than filesystem-only:

- `NativeAgent::register_session` constructs `SkillTool::with_body_resolver`
  with `skill_body_resolver_for_project` (`crates/agent/src/agent.rs:1211@NativeAgent::register_session`).
- Project-local skill bodies are opened through the project buffer, so remote
  workspaces and unsaved buffer edits are visible (`crates/agent/src/agent.rs:5997@skill_body_resolver_for_project`).
- Global skills still resolve through `agent_skills::read_skill_body` on the
  filesystem (`crates/agent/src/agent.rs:5997@skill_body_resolver_for_project`).
- Slash activation uses the same resolver, preventing tool and slash invocation
  from reading different bodies (`crates/agent/src/agent.rs:2727@NativeAgent::send_skill_invocation`).

`test_project_skill_body_resolves_through_buffer` proves the distinction by
changing a buffer without saving it and asserting that the resolver returns the
buffer content rather than the disk content (`crates/agent/src/agent.rs`).
The Kask authorization, dependency, and outcome-recording behavior remains around
this upstream resolver seam; unreadable bodies and missing dependencies surface as
errors rather than no-body fallbacks.

### 5.6 `skill_bundle` composition — removed section (D1)

**Removed 2026-08-20 (commit `e7503c0cf4`, "revert skill cascade").** The
`## Multi-skill composition with skill_bundle` prompt section and the
`skill_bundle` tool no longer exist: the template carries no `skill_bundle`
text, and no `skill_bundle` tool is registered in `crates/agent/src`. Merging
peer-level skill outputs is driven by the **skill-bundler** skill (see Part
II, "Merging Skill Outputs").

### 5.7 The D40 interaction contract — retired 2026-10-31 (operator ruling)

The PM/TPM four-moves interaction contract (D40) left the system prompt:
it never produced functional-term communication — the agent kept
reporting in technical register while holding technical responsibility,
which was the exact outcome the role framing existed to prevent.

- **Removed (reverted to upstream or deleted):** the opening role paragraph
  (co-research identity + PM/TPM division + "Discuss work in functional
  terms" + the `program-manager`/`product-manager` skill pointers), the
  `## Division of Responsibilities (kask)` section (the four moves + the
  skill-rubric paragraph), the `## Making Code Changes`
  feature-justification bullet, the `## Ambition vs. Precision` vagueness
  amendment, and the `## Final Message` functional-outcome-first bullet.
  The presence-pins that asserted this content
  (`test_system_prompt_contains_division_of_responsibilities`,
  `test_system_prompt_opening_carries_co_re_search_identity`,
  `test_division_skill_references_resolve_on_disk`,
  `test_system_prompt_vagueness_resolved_with_user`,
  `test_system_prompt_final_message_leads_with_functional_outcome`) are
  deleted, and the retired vocabulary's absence is pinned inside
  `test_system_prompt_template`.
- **Surviving D40 remnant:** the `## Task Execution` autonomy amendment —
  the ask-trigger ("a choice changes what the user will experience") and
  the "prematurely" reframe ("for information you can find yourself").
  Pinned by `test_system_prompt_autonomy_bullet_includes_experience_trigger`
  and `test_system_prompt_autonomy_bullet_reframes_prematurely`.
- **Re-homed:** the goal-tool conditional is now its own section —
  `## Goal lifecycle (MCP goal tools + native human gates)` — under D58,
  with the move labels reworded (Intake (MCP) → `kanban_goal_create`,
  Judgment (MCP) → `kanban_goal_judge`, Closure (native host) →
  `kanban_goal_close`, Correction (native host) →
  `kanban_goal_correct_outcome`). S14-6 labels the MCP vs native surfaces
  and explains server-prefixed MCP duplicates. Pinned by
  `test_system_prompt_wires_goal_tools_when_available`,
  `test_system_prompt_omits_goal_tool_wiring_when_tools_unavailable`, and
  the `test_goal_prompt_*` corpus tests.
- **Design record:**
  [`core/co-research-environment.md`](core/co-research-environment.md) — the
  reasoning chain and the rejected approaches remain load-bearing for any
  future attempt. If functional-term reporting is wanted again, the
  instrument that can deliver it is structural (a deterministic check on
  the delivered message), not more prompt prose.

**Current composition (2026-12-18).** Option A keeps functional reporting in
the on-demand `program-manager` handback, attributed to the user or a cited
domain source; it does not reintroduce D40 as standing base-prompt prose. The
Curator overlay composes shared constants and selects direct-operation or
reply fallbacks; Level 1 issue reports and evidenced lessons are independent,
and correction lessons use the review card only when the full `card_write`
capability exists.
Pins: `level_three_reuses_the_complete_level_two_contract`
(`crates/agent/src/curator_agent_server.rs:1178`),
`level_one_recording_capabilities_are_independent` (`:1408`),
`proposal_without_memory_records_correction_lesson` (`:1422`),
`read_only_review_uses_reply_fallback` (`:1458`),
`static_read_only_review_uses_authority_fallback` (`:1479`), and
`curator_static_context_bytes_are_pinned` (`:1205`).

### 5.8 `## Tool Use` ontology-anchoring bullet — D53 de-ghettoized + D54 canonical ladder (2026-09-10)

Operator rulings 2026-09-10: ontology resolution is a CRITICAL TOOL, not
a standalone section (D53), and the tool follows the pre-existing
anchoring pattern (D54). The former `## Ontology-anchored reasoning
(kask)` section is removed; its content lives in two places: a
required-tool-of-analysis bullet inside `## Tool Use` (beside "gather
enough context before acting" — resolve domain terms with the
**`onto_anchor` tool**, which walks the canonical fallback ladder over the
pinned `hkask-bridge-ontology` sources (including W3C RDF Data Cube;
local SDMX aliases and unlicensed DLP constants are removed) — domain
supplements → derived concepts → full SUMO
upper → full schema.org → published Dublin Core/BIBO/CiTO state-axis senses.
`resolve_term(term) -> Option<TermResolution>` returns `None` for blank and
unmatched terms; the agent returns `resolution: null` and proceeds without an
ontology tag or substitute category. Raw unmatched candidates remain without
ontology tags; published definitions are returned when supplied.
Legitimate SUMO concepts remain valid and traversable), and the identity clause
in the opening ("no professional works in a private language"). Pinned by the
rewritten `test_system_prompt_contains_ontology_anchored_reasoning`, which
asserts the new locations, the explicit no-match contract, AND the ABSENCE of
the standalone section header.

### 5.9 `## Communication` redeemable-claims bullet — new (2026-09-10)

Communicative-action layer (Habermas): every assertion is a claim the
user or a reviewer can challenge, and each claim names its ground —
functional claims answer to the user's stated requirement, technical
claims to the tree, the run, and the commit, domain terms to their
published ontology anchor. "A claim with no ground is not communication —
it is noise that coordinates nothing; mark it as an inference or unverified,
or do not send it." This is the prompt-level expression of the session's core
lesson: an unsupported claim cannot be sustained by reassertion, and resolution
requires inspectable grounds rather than the operator's authority alone.

## 6. Shared upstream structure and seam boundary

`system_prompt.hbs` remains an upstream-shared file, but it is not byte-identical:
the current fork diff is 125 inserted and 5 deleted lines. Kask changes include
the opening Z-K identity and runtime provenance clause, ontology/tool guidance, media display hints,
failure-mode warnings, the expectation-led-inquiry section (D75), native goal-tool wiring (D58), and
session context. Unchanged regions should still
merge from upstream normally; only the named D1/D2/D26/D44/D54/D58/D75/D107 prompt obligations
are mapped reapplications. The complete authoritative boundary is the current
`DIVERGENCE.md`, not a count of apparently identical sections.

*Scope-exempt from the Sourced-Ideas Mandate: this section records the observable
vendor-branch boundary (`git diff upstream/main -- crates/agent/src/templates/system_prompt.hbs`).*

## 7. Rebase procedure for this file

`system_prompt.hbs` is a **shared upstream file with zed-kask edits**, the
highest-conflict category in `DIVERGENCE.md`. The procedure below treats the
pinning tests as the executable record of intent: a merge that silently drops a
divergence fails a named test instead of shipping, which is the regression-test
discipline applied to a vendor-branch merge[^fowler-vendor-branch]. On upstream
sync:

1. Merge normally and inspect every conflict against the seam records in
   `DIVERGENCE.md`; the number and location of hunks are not stable.
2. Re-apply each mapped prompt obligation. Run the targeted agent template and
   markdown Mermaid tests; do not encode test-count totals in the procedure.
3. If upstream restructures `## Agent Skills`, treat §5.5 as a **re-application**,
   not a merge: the two versions state opposite instructions, so a textual merge
   can produce a prompt that both forbids and requires reading `SKILL.md`.
4. Check `crates/markdown/src/mermaid.rs:396-419@SUPPORTED_PREFIXES` against `:33` — upstream adds diagram types, and
   the drift test will fail until the prompt is updated.

## 8. Verification

Every claim above is checkable. Reproducible commands are given rather than
asserted results, so a reader can falsify this document rather than trust
it[^popper-1959].

```sh
# The complete current seam
git diff --numstat upstream/main -- crates/agent/src/templates/system_prompt.hbs
git diff upstream/main -- crates/agent/src/templates/system_prompt.hbs

# Targeted pinning tests
cargo test -p agent --lib templates::
cargo test -p agent --lib test_project_skill_body_resolves_through_buffer
cargo test -p markdown --lib mermaid
```

## References

[^sage-a15]: Sage-A1.5 Team, Shanghai Artificial Intelligence Laboratory. (2026). *Sage-A1.5: From Long-Horizon Execution to Scientific Exploration with Capability Composition*. arXiv:2610.28578. https://arxiv.org/abs/2610.28578.
    Cited for the exploratory/constructive composition patterns and the structured subagent feedback protocol adapted into the delegation prompt and `subagent_report`. The harness keeps verification external and independent; the paper's in-weights verification is not adopted.

[^nygard-adr]: Nygard, M. (2011). *Documenting architecture decisions*. https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions.
    Cited for the practice of recording the *why* of a structural decision alongside the artifact; applied here to prompt divergences, which are otherwise unrecoverable from the template alone.

[^parnas-1972]: Parnas, D. L. (1972). On the criteria to be used in decomposing systems into modules. *Communications of the ACM*, 15(12), 1053–1058. https://doi.org/10.1145/361598.361623.
    Cited for information hiding: a module's interface should expose only what callers can act on. The conditional sections apply this to the prompt — the model is told about a tool or sandbox only when it actually has one.

[^ashby-1956]: Ashby, W. R. (1956). *An introduction to cybernetics*. Chapman & Hall. http://pespmc1.vub.ac.be/books/IntroCyb.pdf.
    Cited for regulation requiring a bounded corrective response; the loop-termination guardrail is the bound on an otherwise open-ended autonomy injunction.

[^anthropic-skills]: Anthropic. (2025). *Equipping agents for the real world with Agent Skills*. https://www.anthropic.com/engineering/equipping-agents-for-the-real-world-with-agent-skills.
    Cited for progressive disclosure (name + description preloaded, body loaded on relevance). zed-kask's body injection is this pattern with the body-loading step replaced rather than removed.

[^hunt-thomas-1999]: Hunt, A., & Thomas, D. (1999). *The pragmatic programmer: From journeyman to master*. Addison-Wesley.
    Cited for the discipline of testing observable behaviour over implementation presence; §5.1's defect was wired code that produced no output, invisible to every existing test.

[^martin-ocp]: Martin, R. C. (1996). The open-closed principle. *C++ Report*, 8(1). https://web.archive.org/web/20150905081105/http://www.objectmentor.com/resources/articles/ocp.pdf.
    Cited for extension without modification. The overlay channel specialises the base prompt without editing it, which is what keeps upstream's base changes mergeable.

[^fowler-vendor-branch]: Fowler, M. (2020). *Patterns for managing source code branches: Vendor branch*. https://martinfowler.com/articles/branching-patterns.html#vendor-branch.
    Cited for the vendor-branch pattern and the practice of making local deviations from an upstream baseline explicit and re-applicable; §7's per-divergence pinning tests are the mechanical form of that record.

[^popper-1959]: Popper, K. (1959). *The logic of scientific discovery*. Hutchinson. https://doi.org/10.4324/9780203994627.
    Cited for falsifiability as the test of a claim's content. §8 gives commands that can refute this document's assertions rather than restating them as conclusions.


# Part II — Skills and Composition

# Skills and Composition

Design, invoke, audit, and compose hKask skills. Skills execute via **upstream Zed body injection**: `SkillTool::run` resolves the current catalog and reads the selected `SKILL.md` through an injected body resolver (`crates/agent/src/tools/skill_tool.rs:194-240`). Session registration supplies the project-aware resolver, so project-local bodies come through project buffers—including remote workspaces and unsaved edits—while global bodies come through the filesystem (`crates/agent/src/agent.rs:5997@skill_body_resolver_for_project`; registration at `crates/agent/src/agent.rs:1211@NativeAgent::register_session`). The model reads the resulting `render_skill_envelope`; the agent is the executor.[^anthropic-skills]

This guide also covers building MCP servers that provide tool surfaces for skills and agents — in zed-kask, MCP servers are launched as child processes over stdio by the in-process governed `McpRuntime` (D3 — single spawn authority since 2026-08-29; kask servers are no longer registered with zed's per-project `ContextServerStore`); the standalone `kask mcp start <id>` CLI is deleted.

---

## Skill Anatomy

A skill is a directory under `.agents/skills/<name>/` (repo root, not under `kask/`) containing a `SKILL.md` file:

```
.agents/skills/my-skill/
└── SKILL.md          ← YAML frontmatter + markdown body (process instructions)
```

- **`SKILL.md`** has YAML frontmatter and a markdown body. The body is the process instructions the model reads and follows when the skill is invoked. This is the source of truth — there is no derived manifest.
  - **Frontmatter contract (`crates/agent_skills/build.rs`, `crates/agent_skills/agent_skills.rs`):**
    - `name` (required, matches directory name) and `description` (required, ≤ 1024 bytes).
    - `audience` (required on all shipped skills): `user` (46), `platform` (19), or `curator` (8). Labels purpose without gating availability; Settings > Skills groups skills into ordered non-empty sections (`User`, `Platform`, `Curator`, `Other`) via `crates/settings_ui/src/pages/skills_setup.rs@group_skills_by_audience`.
    - `core: true` (optional, bare boolean): marks the 9 system-critical Curator/infrastructure skills (`gemba-walk`, `falsifiability`, `metacognition`, `pragmatic-cybernetics`, `pragmatic-semantics`, `skill-discovery`, `skill-maintenance`, `superforecasting`, `therapy`), compiled into `CORE_SKILL_NAMES`. Core skills are re-seeded and content-verified on startup, unshadowable by project-local or user-global skills, pre-authorized in `SkillTool::run`, and locked in Settings > Skills.
    - `dependencies: [...]` (optional YAML list): skill names composed by this skill (currently declared on 27/73 skills). Validated at build time in `build.rs` for target existence, uniqueness, no self-dependencies, and **core delegation closure** (every dependency of a `core: true` skill must also be `core: true`), and checked fail-fast at invocation time by `SkillTool::run`.
    - `disable-model-invocation: true` (optional): prevents autonomous model invocation while keeping explicit user invocation available.
- **Template crates** under `kask/registry/templates/<name>/` are optional companion resources. A skill body may instruct the model to call the `render_template` tool to render a Jinja2 template from a template crate. The template crate is not required for skill execution — it is a resource the skill body may reference.
- **Development skill identity:** when this checkout exists, discovery reads authored skills directly from `.agents/skills/<name>/` as global catalog entries and skips those files in project discovery. Redundant global copies of authored skills are removed, not linked or archived. The model and `skill` tool therefore see one body per authored skill name; global-only user skills remain separate. Installed binaries without a source checkout seed a disk body from the bundled payload.

### The Body-Injection Model

When the agent invokes the `skill` tool with a skill name:

1. `SkillTool::run` (`crates/agent/src/tools/skill_tool.rs:194-240`) receives the skill name from `SkillToolInput` and snapshots the current project catalog.
2. It selects the skill and invokes the injected body resolver (`crates/agent/src/tools/skill_tool.rs:214-235`). In production that is `skill_body_resolver_for_project` (`crates/agent/src/agent.rs:5997@skill_body_resolver_for_project`), shared by tool and slash activation (`crates/agent/src/agent.rs:1211@NativeAgent::register_session`, `crates/agent/src/agent.rs:2727@NativeAgent::send_skill_invocation`).
3. It calls `render_skill_envelope(&skill, &body)` (`crates/agent/src/tools/skill_tool.rs:48-74`), which wraps the resolved body in a structured envelope.
4. The envelope is returned to the agent as `SkillToolOutput::Found { rendered }` (`crates/agent/src/tools/skill_tool.rs:235`).
5. The agent reads the envelope content (the skill body) and follows the instructions — calling `lisp_eval` for deterministic computation, `render_template` for structured prompt scaffolding, and MCP tools for external capabilities.

The model is the executor. Convergence is the model's judgment, optionally checked by `lisp_eval` when the skill body instructs it.

### Two Supporting Tools

| Tool | Location | Purpose |
|------|----------|---------|
| `lisp_eval` | `crates/agent/src/tools/lisp_eval_tool.rs` | Sandboxed Lisp for skill-directed convergence, invariants and scoring; no I/O/`eval`/network. Defaults 100000 steps / depth 1024 (`lisp_eval_tool.rs:319@default_max_steps`, `:330@default_max_depth`). Native typed decode/evaluation run in the background with one cooperative cancellation flag, mandatory teardown, cleanup join and publication/weak pending-owner guards (`lisp_eval_tool.rs:483@LispEvalTool::run`; `crates/agent/src/thread.rs:5515@Thread::process_tool_result`). Raw/pure APIs are unchanged; raw-output copying/display remain foreground. H8 direct/routed corpus queries share one body; only Lisp-option work is offloaded and observes request-context cancellation, not later inference/retrieval/generation (`kask/mcp-servers/hkask-mcp-corpus/src/tools/storage.rs:22-141`). Explicit rmcp cancel reaches the worker; plain EOF does not immediately signal it (tested context cancellation follows service-owner teardown after drain). No immediate disconnect or service-shutdown-worker-join promise. [Bounds, transport evidence and nonpreemptible phases](../reference/lisp-eval-dialect.md#numeric-admission-and-limits); H4C measurements remain deferred, H6 native Stop validation not performed, installed live build `1c247be309` predates H7/H8. No hard time/heap/concurrency quota or new runtime/service/dependency/cache/configuration. |
| `render_template` | `crates/agent/src/tools/render_template_tool.rs` | Renders Jinja2 templates from `kask/registry/templates/` using `minijinja`. Strips the `[inference]`-keyed header. Path traversal protection via `canonicalize` + `starts_with` check. Template base path wired via `agent::set_template_base_path()` in `crates/zed/src/main.rs:711-729`. Accepts `context_path` (a JSON file holding the context object) so large contexts cross the model boundary as a file reference rather than one tool-call argument; inline `context` merges over the file's object. |
| `unfold_plan` | `crates/agent/src/tools/unfold_plan_tool.rs` | Decomposes an unfolded plan into fan-out waves (independent tasks that may run in parallel) and budgeted reconsolidate batches (MapReduce map/reduce, reusing the compaction pipeline's reduce-round batching). Validates the DAG — acyclic, unique IDs, known dependencies, ≤ 7 items — and reports the critical path. Deterministic; no model call. |

### PDCA Loops Are Model-Coordinated

A skill body may describe a PDCA (Plan-Do-Check-Act) loop with convergence criteria. The model self-iterates: it reads the instructions, performs the plan step, calls `lisp_eval` to check convergence, and loops until the convergence criterion is met or the model judges the task complete. There is no runtime that drives the loop — the SKILL.md body describes the convergence criteria; the model coordinates the iteration using `lisp_eval` for deterministic checks and `render_template` for structured prompt scaffolding.

This is the "model-coordinated PDCA" pattern: the skill body is the process specification, the model is the executor, `lisp_eval` is the deterministic oracle, and `render_template` is the scaffolding tool.

This split is the **D/P labelling convention** (P8.4, [`core/PRINCIPLES.md`](core/PRINCIPLES.md)): every computation-prescribing SKILL.md carries a labelling section naming each step's regime — **D** with its oracle, or **P** with its collapse path (propose-verify gate, probabilistic server, or calibrated forecast) and critique. The presence floor is enforced mechanically by the skill-corpus prescreen (`kask/scripts/audit/skill-corpus-prescreen.sh`, check 5), and the conservative label-vs-tool floor by its check 6 (a SKILL.md that names a D oracle must assert a D regime somewhere in the file); the routing correctness of any label is judgment, critiqued in review. S13's condition-statement floor is check 7: every SKILL.md body states both an initial and a target condition. Its selftest rejects initial-only, target-only and frontmatter-only fixtures; semantic loop anatomy — Check signal, threshold, bound and Act re-entry — remains a read-triage judgment.

---

## Listing and Checking Skills

Skill listing, status, and auditing are performed in-process through the zed-kask agent panel or the skill maintenance tooling. The former `kask skill list`, `kask skill status`, and `kask skill audit` standalone CLI commands have been removed.[^fagan-skill-audit]

### List Available Skills

Invoke the skill-listing surface from the agent panel. The output shows the skill directory layout with name, description, and namespace:

```
  .agents/skills/:
    coding-guidelines     description="Behavioral guardrails for LLM coding based on Karpathy's four principles: Think Before Coding, Simplicity First, Surgical Changes, Goal-Driven Execution."
    diagnose              description="Disciplined diagnosis loop"
    ...
```

### Skill Auditing

Run the on-disk skill verification suite to check all **73 skills** (including `zotero`, `tech-debt-audit`, `ardia-mastery`, enhanced `listening` with Brainstorm/Nostr WoT, and D148 debugger-backed `diagnose`/`bug-hunt`) and **255 `.j2` templates** across **65 namespaces**:
- `kask/scripts/check-skill-lisp-forms.sh` — parses every Lisp candidate and evaluates every `lisp-receipts` block against `hkask-lisp`
- `kask/scripts/check-skill-crossrefs.sh` — verifies skill↔template and retired-skill cross-references
- `kask/scripts/check-skill-crate-refs.sh` — verifies crate references against the workspace
- `kask/scripts/audit/skill-corpus-contract-audit.sh` — validates `[inference]` headers on standalone `.j2` templates
- `kask/scripts/audit/skill-corpus-prescreen.sh` — enforces D/P labelling, D regime markers, and initial/target condition statements
- `kask/scripts/audit/skill-corpus-s9-s10-sweep.sh` — sweeps S9/S10 structural constraints across all 73 `SKILL.md` files

---

## Designing a Skill

### Writing a `SKILL.md`

Create `.agents/skills/my-skill/SKILL.md`:

```markdown
---
name: my-skill
description: A custom skill for automated code review
audience: user
---

# My Skill

This skill performs an automated code review using a PDCA cycle:
- **Plan:** Analyze the code structure and identify review targets
- **Do:** Execute the review using available tools
- **Check:** Validate findings against quality criteria (use `lisp_eval` to check invariants)
- **Act:** Produce a review report with recommendations

## When to Use

Use this skill when reviewing Rust code for idiomatic patterns and correctness.

## Process

1. Read the target file(s) using `read_file`.
2. Identify review targets (functions, types, modules).
3. For each target, check against the criteria below.
4. Use `lisp_eval` to verify structural invariants (e.g., function count, complexity thresholds).
5. Produce a structured report with findings and recommendations.

## Convergence

The skill is complete when all identified targets have been reviewed and the `lisp_eval` invariant check passes.
```

The `description` field in the frontmatter is what the agent sees in the skill catalog (preloaded into the system prompt). The body is injected only when the skill is invoked — this is progressive disclosure.[^anthropic-skills]

### Writing Templates (`.j2` Files)

Templates are optional Jinja2 files rendered with context variables at invocation time via the `render_template` tool. A skill body may instruct the model to call `render_template` with a template path and context variables:

```jinja2
{# registry/templates/my-skill/plan.j2 #}
You are executing the "my-skill" skill. This is the PLAN phase.

Context: {{ context }}

Based on the context above, develop a structured plan for achieving the goal.
Consider:
1. What information is needed
2. What tools should be used
3. What intermediate outputs are required

Return your plan as a numbered list.
```

The model calls `render_template(template_path="my-skill/plan.j2", context={...})` and receives the rendered text. The template crate at `kask/registry/templates/my-skill/` is the companion resource; the `SKILL.md` body is the source of truth for the skill's process.

### Context Variables

The `render_template` tool accepts a `context` map. The skill body instructs the model on what variables to pass. There are no automatically-injected context variables — the model constructs the context from its current state and prior tool results.

---

## Testing a Skill Locally

### Step 1: Verify Discovery

List skills through the agent panel. Your skill should appear in the list.

### Step 2: Invoke from the Agent Panel

Open the zed-kask agent panel and invoke the skill:

```
/skill my-skill "Review the authentication module in src/auth.rs"
```

The agent panel routes this through `SkillTool::run` (D1), which:
1. Resolves the skill from the current project catalog
2. Reads the body through the project-aware resolver shared with slash activation
3. Calls `render_skill_envelope(&skill, &body)` (`skill_tool.rs:48-74`)
4. Returns the envelope to the agent
5. The agent reads the body and follows the instructions

---

## Invoking Skills

Skills are invoked in-process through `SkillTool::run` (`crates/agent/src/tools/skill_tool.rs:194-240`), which resolves the current catalog, obtains the body through its injected resolver, and injects it via `render_skill_envelope`.[^mcp-spec-skill-invoke]

### Via the Agent Panel

Open the zed-kask agent panel and invoke a skill:

```
/skill diagnose "My application crashes on startup"
```

Model tool invocation uses `SkillTool::run`; `/skill` slash activation uses `send_skill_invocation`. Both execute in-process and share `skill_body_resolver_for_project`, so they resolve the same project-local body (`crates/agent/src/agent.rs:1211@NativeAgent::register_session`, `crates/agent/src/agent.rs:2727@NativeAgent::send_skill_invocation`, `crates/agent/src/agent.rs:5997@skill_body_resolver_for_project`).

### What Happens During Execution

When a skill is invoked in-process:

1. **Lookup** — The skill name is resolved against the current loaded catalog (`crates/agent/src/tools/skill_tool.rs:205-235`).
2. **Body resolution** — The injected resolver obtains the body; production tool and slash activation share `skill_body_resolver_for_project`, so project-local unsaved/remote content is authoritative (`crates/agent/src/agent.rs:5997@skill_body_resolver_for_project`).
3. **Envelope rendering** — `render_skill_envelope(&skill, &body)` (`crates/agent/src/tools/skill_tool.rs:48-74`) wraps the body in a structured envelope and returns `SkillToolOutput::Found { rendered }` (`crates/agent/src/tools/skill_tool.rs:235`).
4. **Agent follows instructions** — The agent reads the envelope content and calls `lisp_eval`, `render_template`, and MCP tools as the skill directs.
5. **Regulation feedback** — activation success or resolver/dependency failure is persisted as `reg.skill.<skill-id>.outcome`; direct ratings persist `reg.skill.<skill-id>.operator_feedback` (`kask/crates/hkask-regulation/src/runtime.rs:45-93`; wiring at `crates/zed/src/main.rs:978-1015@run`, `crates/zed/src/main.rs:3550-3759@upgrade_regulation_archive`).

### Convergence (Model-Coordinated)

A skill body may describe convergence criteria. The model self-iterates:
1. Performs the plan step (may call `render_template` for scaffolding)
2. Performs the do step (may call MCP tools)
3. Performs the check step (may call `lisp_eval` for deterministic invariant checks)
4. If convergence is not reached, loops back to plan with refined context
5. If convergence is reached, produces the final output

The convergence signal is typically produced by a `lisp_eval` call that deterministically computes a gap score from the model's output. The model reads the score and decides whether to iterate.

### Skill Inventory and Composition Topology (73 Skills)

Orchestrator and meta-skills compose peer skills by invoking them through the `skill` tool or delegating isolated sub-tasks via `spawn_agent` (27 composing skills declare explicit `dependencies:` lists enforced by `crates/agent_skills/build.rs`), while sharing `render_template` (255 `.j2` resources across 65 namespaces) and `lisp_eval` (67/73 skills with 232 executable `lisp-receipts` fences in `SKILL.md`, plus 5 in the `listening` offline profile) as deterministic scaffolding:

```mermaid
flowchart TD
    subgraph Discovery["Discovery & Bundling"]
        tb["task-breakdown"] --> sd["skill-discovery"]
        mc["metacognition"] --> sd
        mc --> fal["falsifiability"]
        sb["skill-bundler"]
    end

    subgraph Science["Research & Hypothesis Orchestration"]
        ec["eureka-cycle"] --> ht["hypothesis-testing"]
        ec --> si["self-improvement"]
        ec --> sf["superforecasting"]
        ec --> sp["scenario-planning"]
        sf --> fal
        ht --> hf["hypothesis-framer"]
        ht --> fal
        ht --> ed["experimental-design"]
        ht --> gv["grounding-verify"]
        hf --> fal
    end

    subgraph Engineering["Engineering & Audit Composition"]
        ra["refactor-architecture"] --> tdd["tdd"]
        ra --> cg["coding-guidelines"]
        ra --> dm["deep-module"]
        ra --> ps["pragmatic-semantics"]
        ess["essentialist"] --> dm
        ksa["kask-seam-audit"] --> ra
        ksa --> ess
        ksa --> cr["code-review"]
        vc["verification-compression"] --> ki["kata-improvement"]
        vc --> fal
        vc --> ra
        vc --> ess
        vc --> lp["lean-prover"]
        cs2["code-simplifier"] --> ess
        cs2 --> ra
        cs2 --> cr
        cs2 --> pr["production-readiness"]
        cs2 --> vc
        cs2 --> fal
        cs2 --> ir["idiomatic-rust"]
        cs2 --> logic["logic"]
        td["tech-debt-audit"] --> ra
        td --> cs2
        td --> cr
        diag["diagnose"] --> fal
        pm["product-manager"] --> pgm["program-manager"]
    end

    subgraph Prose["Prose & Co-Composition"]
        cc["co-composition"] --> ws["writing-style"]
        cc --> cp["composition-partner"]
        sc["story-craft"] --> ws
        sc --> gv
        sc --> cp
        ws --> cp
    end

    subgraph Governance["Governance & Learning Loop"]
        gw["gemba-walk"]
        cs["create-skill"] --> sd
        cs --> sm
        sm["skill-maintenance"] --> gw
        si --> gw
        si --> ki
        th["therapy"] --> sm
    end
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-SKILL-COMPOSITION-001
verified_date: 2026-12-29
verified_against: crates/agent_skills/build.rs; .agents/skills/create-skill/SKILL.md; .agents/skills/eureka-cycle/SKILL.md; .agents/skills/hypothesis-testing/SKILL.md; .agents/skills/hypothesis-framer/SKILL.md; .agents/skills/refactor-architecture/SKILL.md; .agents/skills/essentialist/SKILL.md; .agents/skills/kask-seam-audit/SKILL.md; .agents/skills/verification-compression/SKILL.md; .agents/skills/diagnose/SKILL.md; .agents/skills/product-manager/SKILL.md; .agents/skills/co-composition/SKILL.md; .agents/skills/story-craft/SKILL.md; .agents/skills/writing-style/SKILL.md; .agents/skills/composition-partner/SKILL.md; .agents/skills/metacognition/SKILL.md; .agents/skills/superforecasting/SKILL.md; .agents/skills/task-breakdown/SKILL.md; .agents/skills/skill-maintenance/SKILL.md; .agents/skills/therapy/SKILL.md; .agents/skills/self-improvement/SKILL.md; .agents/skills/gemba-walk/SKILL.md; .agents/skills/code-simplifier/SKILL.md; .agents/skills/production-readiness/SKILL.md; .agents/skills/idiomatic-rust/SKILL.md; .agents/skills/logic/SKILL.md; .agents/skills/tech-debt-audit/SKILL.md; .agents/skills/zotero/SKILL.md; .agents/skills/listening/SKILL.md; kask/scripts/check-skill-lisp-forms.sh
status: VERIFIED
-->

### Composition Principles for Skill Design

Five principles discovered through the co-evolution of skills and MCP tools. Apply these when designing the process instructions in a SKILL.md body.

#### 1. The Determinism Frontier

Every skill has a boundary between deterministic steps (output fully determined by inputs) and probabilistic steps (LLM exercises judgment). Push as much work as possible to the deterministic side.

- Use `lisp_eval` for math, invariant checks, convergence signals.
- Use MCP tool calls (via the agent's tool-use loop) for data retrieval with deterministic inputs.
- Use LLM judgment only for steps that require synthesis, reasoning, classification, or prediction.

The test: "Could a deterministic function produce this output from these inputs?" If yes, it should be `lisp_eval` or a direct tool call, not LLM judgment.

#### 2. Persistence-Grounded Learning

Every skill that produces forecasts, analyses, or recommendations should read its own prior outputs from MCP persistence before starting. This closes the feedback loop: the skill's current invocation is informed by its past performance.

The pattern: the skill body instructs the model to call the relevant MCP tool (e.g., `scenario_calibration`) at intake to read descriptive eligible history and limitations, then thread that context into reasoning; raw loss or signed bias is not a calibration certificate or an automatic correction.

#### 3. Failure Surfacing

Every MCP tool call the skill instructs should have a failure path. The skill body should instruct the model to report failures to the Curator (via `curator_report_skill_use_issue`) before escalating. Without this, a failed tool call silently propagates and the operator sees no context.

#### 4. The Lisp Scaffold Pattern

When an LLM step produces structured output with invariant properties (count, completeness, diversity, mutual exclusivity), follow it with a `lisp_eval` call that checks those invariants deterministically. The Lisp step's output (defect list or gap score) feeds the convergence signal.

Pattern: LLM generates → `lisp_eval` checks → LLM repairs (on next iteration).

#### 5. The Co-Evolution Loop

Skills and MCP tools evolve together. Skills reveal MCP tool design issues (missing inputs, confusing schemas) via failure reports (`curator_report_skill_use_issue`). The Curator reads skill-use reports and routes schema-evolution requests through a delegated kanban task rather than an unwired directive variant (the unwired `EvolveMcpToolSchema`, `UpdateCapabilities`, and `SeekMoreEvidence` `CuratorDirective` variants were removed). MCP tools gain new capabilities that skills should adopt.

The three co-evolution feedback loops are described in the Co-Evolution Loop principle above.

### Grounding verification (`grounding-verify`)

Report-producing skills check their synthesized text against retained source outputs via `.agents/skills/grounding-verify/SKILL.md`, modeled on published audit practice (ISA 500 assertion-orientation, vouching claim → source and tracing source → text, ISA 320 materiality scoping, and ISA 230 working-paper documentation). Mechanical `lisp_eval` arithmetic and provenance classification (`tool_verified > platform_derived > model_inference > unavailable`) emit severity-ranked findings rather than a blanket verified label.

### Gas Consumption

Skill execution is bounded by the **per-agent call cap** (System A): every governed MCP tool call via `McpRuntime::invoke` charges one call against the agent's `CallCap` (`CallCapManager::charge_metered` → `CallMeterOutcome`). The cap refills to its ceiling on its own monotonic 10-second window, independent of regulation ticks. An agent with no registered cap is **auto-registered** at `DEFAULT_RUNAWAY_CALL_CEILING` (10 000) and the wiring gap is logged — a missing seed is a wiring omission, not an authorization decision.

Tool-call bounding is the per-agent `CallCap`.

Tool use is observable after dispatch through the authoritative host paths: governed client dispatch persists `SpanKind::ToolCompleted` after the invocation returns (`kask/crates/hkask-mcp/src/runtime.rs`), and agent context-server dispatch forwards outcomes through `record_mcp_tool_outcome`. Successful server responses carry `duration_ms` and aggregate inference `usage` in-band (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:78-149`). The child wrapper emits no duplicate `reg.tool` stderr event.

### Error Handling

| Error | Cause | Resolution |
|-------|-------|------------|
| `Skill 'X' not found` | Skill name not in the loaded catalog | List skills through the agent panel to see available names; ensure zed-kask was launched from the project root containing `.agents/skills/` |
| `Inference failed` | Inference port error | Check inference backend configuration via zed-kask's `CredentialsProvider` (D9); ensure the provider API key is set |
| `lisp_eval` error | Lisp evaluation exceeded budget or depth | Check the Lisp form for infinite recursion or excessive steps; increase `max_steps` if needed |
| `render_template` error | Template not found or Jinja2 syntax error | Verify the template path exists under `kask/registry/templates/`; validate Jinja2 syntax |

---

## Merging Skill Outputs

Merging peer-level skill outputs is driven by the **skill-bundler** skill. The former `BundleService` in the deleted `hkask-services-skill` crate and the `kask bundle compose/list/show/apply/evolve/skills/off` CLI commands have been removed.[^ousterhout-bundle]

### Merging outputs

Run the peer skills on the same task, obtain their outputs, then invoke the skill-bundler skill with the task, the ordered skill names, and the corresponding outputs (its template contract: `skill_names`, `task`, `skill_outputs`):

```
skill: skill-bundler
task: review this change against the coding guidelines and the Rust idiom guidance
skill_names: coding-guidelines, idiomatic-rust
skill_outputs: <the peer skills' outputs on that task>
```

The skill-bundler merges the supplied outputs into one report — per-skill summaries, cross-skill insights, explicit conflicts, prioritized recommendations — with one bounded correction. It does not compose, order, or dispatch skills, and it never re-runs them.

### Bundle Management (removed)

The former bundle-management surface (list, show, apply, evolve, session-scoped bundle activation) has been removed with the CLI commands; there is no bundle management. The skill-bundler skill merges outputs per invocation and persists nothing.

---

## Skill Routing and Discovery

One meta-skill, **skill-discovery**, governs how tasks find the right skills: its **route** phase matches tasks to installed skills, and its **detect-gap** and **evaluate** phases handle what route cannot cover. The phases compose in a feedback loop.[^beer-feedback-loop]

### How It Works

```
task-breakdown (decompose) / metacognition (inquiry)
  → emits skill_match_query per slice
    → skill-discovery route
      → full coverage → ranked recommendations with invocation hints
      → partial/none → uncovered_capabilities
        → skill-discovery detect-gap → evaluate → operator installs
          → catalog grows → route has better coverage
```

### Route scoring

Given a task description and the installed skill catalog, route scores each skill 0.0–1.0 on three dimensions:

| Dimension | Weight | What it measures |
|-----------|--------|------------------|
| Capability overlap | 0.50 | Does the skill description cover the task core need? |
| Description alignment | 0.25 | Do task verbs/nouns overlap with the skill's description? |
| Trigger alignment | 0.25 | Does the task match the skill When-to-Use conditions? |

Coverage assessment: **full** (fit >= 0.80), **partial** (0.40-0.79), **none** (< 0.40). Partial/none emits `uncovered_capabilities` for detect-gap.

### Gap handling

**detect-gap** classifies gaps (coverage, feature, automation, knowledge, governance, quality, epistemic) and recommends an action; **evaluate** scores a candidate's format, quality and safety. Installation is the operator's decision.

### Regulation feedback records

Routing and discovery are model-coordinated skill behavior; they do not emit dedicated runtime events. The durable `RegulationArchive` holds three skill phases, read by the `gemba-walk` skill's gemba walk on the `Gemba walk` board through `reg_query` (the whole loop is `DIAG-ARCH-LEARNING-LOOP-001` in [`../diagrams/architecture.md`](../diagrams/architecture.md#skill-learning-loop)); `outcome` and `operator_feedback` also feed the in-memory ledger (`kask/crates/hkask-regulation/src/runtime.rs:780`):

| Record key | Producer |
|---|---|
| `reg.skill.<skill-id>.outcome` | `SkillTool::run` records successful envelope delivery and dependency/body-resolution failures, stamped with `invoker` (`Curator`, `Zed Agent`); not-found and authorization denial remain request errors (`crates/agent/src/tools/skill_tool.rs:194-310`; `crates/zed/src/main.rs:1029-1060`). |
| `reg.skill.<skill-id>.tool_failure` | `Thread::run_tool` records a non-`skill` tool failure while that skill is the thread's active skill (authorization failures excluded) — unclassified evidence (`crates/agent/src/thread.rs:6283@Thread::run_tool`, `:6283-6645@Thread::run_tool`, `crates/agent/src/agent.rs:6335@record_skill_tool_failure`; `crates/zed/src/main.rs:3304-3326`). |
| `reg.skill.<skill-id>.operator_feedback` | `record_skill_feedback` (Curator sessions only — the operator's evaluation during `gemba-walk` on the `Gemba walk` board, separated from execution) is the only producer; it feeds the process-global recorder (applying curator advice records no verdict) (`crates/zed/src/main.rs:3401-3428`). The payload is labeled `provenance: "model_reported"` with an optional `verdict_ref`: the Curator reports the verdict, but the tool does not natively authenticate a human. |

---

## Building MCP Servers

zed-kask owns one managed `McpRuntime` in the editor process. It spawns the 13
registered workspace `hkask-mcp-*` binaries (plus the external `ardia` built-in)
as child processes over stdio, performs the MCP
handshake and tool discovery, and owns child shutdown/reconnect
(`kask/crates/hkask-mcp/src/runtime.rs`). The canonical
server-id/binary/env mapping is `BUILT_IN_MCP_SERVERS`
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS`).[^mcp-spec-build][^ousterhout-mcp-build]

### Current crate shape

Create the package under `kask/mcp-servers/hkask-mcp-<name>/`. Follow the
repository's no-`mod.rs` and explicit-library-root conventions:

```toml
[lib]
name = "hkask_mcp_example"
path = "src/hkask_mcp_example.rs"

[[bin]]
name = "hkask-mcp-example"
path = "src/main.rs"
```

The production servers use the workspace dependencies rather than relative path
dependencies. For example, the corpus package declares its explicit lib and bin
at `kask/mcp-servers/hkask-mcp-corpus/Cargo.toml:63-70`.

### Server and tool routers

Define the server with `hkask_mcp_server::mcp_server!`; the macro supplies the
constructor and `ToolContext` implementation. Put tool methods in one or more
`#[tool_router(router = ..., vis = "pub")]` impl blocks, and combine every
sub-router into the server router. Missing a router compiles but silently removes
its tools, so each server should pin `combined_router().list_all()` against its
intended surface (corpus example: `kask/mcp-servers/hkask-mcp-corpus/src/hkask_mcp_corpus.rs:312-317@tool_surface_tests`).

Every tool boundary returns a typed MCP result and wraps its future with
`execute_tool(self, "tool_name", ...)`. The shared boundary isolates per-call
inference usage, applies optional ontology annotation, and returns successful
`content` with `duration_ms` and `usage` while preserving typed errors
(`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:71-89`). The
editor-side managed runtime records completed governed calls through the
injected Regulation sink (`kask/crates/hkask-mcp/src/runtime.rs`); the
child wrapper does not duplicate that outcome on stderr.

### Bootstrap and child binary

Expose `pub async fn run() -> Result<(), hkask_mcp_server::McpError>` in the
library. Resolve async dependencies before the synchronous factory when needed,
then call:

```rust
hkask_mcp_server::run_server(
    "hkask-mcp-example",
    env!("CARGO_PKG_VERSION"),
    |ctx: hkask_mcp_server::ServerContext| {
        Ok(ExampleServer::new(ctx.webid /* domain fields */))
    },
    vec![],
).await
```

The framework signature is at
`kask/crates/hkask-mcp-server/src/hkask_mcp_server.rs:44-57`; the corpus server
shows async inference-port resolution followed by factory construction at
`kask/mcp-servers/hkask-mcp-corpus/src/hkask_mcp_corpus.rs:479-488@run`. The binary
entry point is intentionally thin:

```rust
#[tokio::main]
async fn main() -> Result<(), hkask_mcp_server::McpError> {
    hkask_mcp_example::run().await
}
```

### Register the managed child

Add a `BuiltinMcpServer` entry in
`kask/crates/kask_bridge/src/mcp_servers/catalog.rs`. All five fields are required:

```rust
BuiltinMcpServer {
    id: "example",
    binary: "hkask-mcp-example",
    description: "Example — what it does",
    credentials: &[],
    config_env: &[],
}
```

The runtime resolves `HKASK_MCP_<ID>_BIN` (upper case, dashes as underscores)
or the registered binary on `PATH`, then starts it as a child. Add the package to
the workspace and to `kask/scripts/build/mcp-servers.txt` so release installation
builds and copies the child binary.

### Validation and common failures

- Build and test the package by its real package name; run live-mutation tests
  with `--test-threads=1`.
- Assert the registered tool surface and any generated `TOOL_NAMES` coverage.
- Treat missing credentials as `permission_denied` naming the env var; never
  silently substitute an empty result or in-memory store.
- Keep `credentials` and `config_env` allowlists aligned with actual reads.
- An unset/invalid `HKASK_WEBID` produces a warning and anonymous child identity
  (`kask/crates/hkask-mcp-server/src/server/transport.rs:93-105`). This is
  distinct from editor startup, which proceeds immediately with fallback agent
  identity `kask` when the Zed account has not resolved.

## Common Skill Pitfalls

### Skill Not Found in Agent Panel

**Symptom:** `/skill my-skill` says "Skill 'my-skill' not found."

**Fix:** Ensure zed-kask was launched from the project root containing `.agents/skills/`. Skills are loaded from the `.agents/skills/` directory at the project root.

### Template Rendering Fails

**Symptom:** `render_template` returns an error.

**Fix:** Validate Jinja2 syntax in all `.j2` files. Ensure the template path exists under `kask/registry/templates/`. Verify the template base path is wired (check `agent::set_template_base_path` in `crates/zed/src/main.rs`).

### Lisp Eval Errors

**Symptom:** `lisp_eval` returns an error.

**Fix:** Check the Lisp form for infinite recursion or excessive steps. The interpreter is bounded by `max_steps` (default 100000) and `max_depth` (default 1024). Simplify the form or increase the budget if needed.

---

## Related

- [zed-kask Host Architecture Plan](../architecture/zed-host-architecture-plan.md) — D1 (skill execution), D2 (Curator agent), D3 (MCP tool transport — child processes over stdio)
- [Regulation Explanation](../diataxis/hkask-regulation/explanation.md) — Regulation spans emitted by skill execution

---

## Footnotes

[^anthropic-skills]: Anthropic. (2025). *Equipping agents for the real world with Agent Skills*. https://www.anthropic.com/engineering/equipping-agents-for-the-real-world-with-agent-skills
    Cited for progressive disclosure (name + description preloaded, body loaded on relevance). zed-kask's body-injection model is this pattern: the catalog is preloaded, the body is injected on invocation.

[^fagan-skill-audit]: Fagan, M. E. (1976). Design and code inspections to reduce errors in program development. *IBM Systems Journal*, 15(3), 182–211. https://doi.org/10.1147/sj.153.0182
    Cited for the inspection-based audit methodology the skill audit applies to SKILL.md and template consistency.

[^mcp-spec-skill-invoke]: Anthropic. (2024). *Model Context Protocol Specification*. Anthropic PBC. https://modelcontextprotocol.io/specification
    Cited for the MCP protocol that skill execution uses for tool invocation.

[^ousterhout-bundle]: Ousterhout, J. (2018). *A Philosophy of Software Design*. Yakny Press.
    Cited for the deletion-test discipline behind the removal — the `BundleService` and its CLI had no remaining consumers, and a module nothing calls is dead surface to delete, not preserve.

[^beer-feedback-loop]: Beer, S. (1979). *The Heart of Enterprise*. John Wiley & Sons.
    Cited for the cybernetic feedback-loop design skill-discovery's route → detect-gap loop implements.

[^mcp-spec-build]: Anthropic. (2024). *Model Context Protocol Specification*. Anthropic PBC. https://modelcontextprotocol.io/specification
    Cited for the MCP protocol every builtin MCP server follows.

[^ousterhout-mcp-build]: Ousterhout, J. (2018). *A Philosophy of Software Design*. Yakny Press.
    Cited for the deep-module principle that the composition root wires individual components directly instead of a `KaskCore` singleton.


# Part III — Skill Registry

> **Execution model (verified 2026-08-28):** Skills execute via **upstream Zed body injection**.
> `SkillTool::run` (`crates/agent/src/tools/skill_tool.rs:194`) reads the `SKILL.md` body from disk
> and injects it into the agent's context via `render_skill_envelope`. The model reads the body
> and follows the instructions. The agent is the executor.
>
> **Two tools support skill execution:**
> - `lisp_eval` — sandboxed Lisp for skill-directed deterministic checks; no I/O/`eval`/network.
>   Native background decode/evaluation uses `eval_sandboxed_with_cancellation`, one monotonic
>   flag, mandatory teardown, cleanup join and publication/weak pending-owner guards; raw/pure
>   APIs are unchanged (`kask/crates/hkask-lisp/src/hkask_lisp.rs:2682@eval_sandboxed_with_cancellation`;
>   `crates/agent/src/tools/lisp_eval_tool.rs:483@LispEvalTool::run`). Defaults remain 100000 steps /
>   depth 1024 (`crates/agent/src/tools/lisp_eval_tool.rs:319@default_max_steps`, `crates/agent/src/tools/lisp_eval_tool.rs:330@default_max_depth`). Titles read
>   form only; copying/display stay foreground. [Bounds and nonpreemptible phases](../reference/lisp-eval-dialect.md#numeric-admission-and-limits)
>   are not hard time/heap/concurrency guarantees. No host/IPC lisp surface exists —
>   decode/evaluation runs in-process (the public shared `evaluate_lisp_controlled`,
>   `crates/agent/src/tools/lisp_eval_tool.rs:596@evaluate_lisp_controlled`).
>   H8 direct/routed corpus queries share one body; only Lisp options are offloaded and
>   observe request-context cancellation, leaving downstream inference/retrieval/generation alone
>   (`kask/mcp-servers/hkask-mcp-corpus/src/tools/storage.rs:72-141@corpus_query_inner`). Explicit rmcp cancel
>   reaches the worker; plain EOF does not immediately signal it (tested context cancellation
>   follows service-owner teardown after drain). No immediate disconnect or shutdown-worker-join promise.
>   H4C measurements remain deferred; H6 native Stop validation was not performed;
>   installed live build `1c247be309` predates H7/H8. No new runtime/service/dependency/cache/configuration.
> - `render_template` — renders Jinja2 templates from `kask/registry/templates/` using `minijinja`.
>   Strips the `[inference]`-keyed header. Path traversal protection via `canonicalize` + `starts_with` check.
>   Template base path wired via `agent::set_template_base_path()` (OnceLock) in `crates/zed/src/main.rs` at startup.
>
> **PDCA loops are model-coordinated, not machine-enforced.** The SKILL.md body describes
> convergence criteria; the model self-iterates using `lisp_eval` for deterministic checks and
> `render_template` for structured prompt scaffolding. There is no runtime that drives the loop.
>
> **Layout:** A skill is a directory under `.agents/skills/<name>/` (repo root, not under `kask/`)
> containing a `SKILL.md` file with YAML frontmatter (`name`, `description`, required `audience` in
> `{user, platform, curator}`, optional `core: true`, optional `dependencies: [...]`, and optional
> `disable-model-invocation: true`) plus a markdown body of process instructions. **73 skills** are
> authored here and available in every zed-kask install. **255 Jinja2 templates across 65
> template namespaces** remain under `kask/registry/templates/` for use by `render_template`; these
> are companion resources, not the source of truth for skill execution.

**Skill lifecycle:** A skill is activated when the agent invokes the `skill` tool with a skill
name. `SkillTool::run` resolves the skill directory, reads `SKILL.md`, and injects the body via
`render_skill_envelope`. The model reads the instructions and follows them — calling `lisp_eval`
for deterministic computation, `render_template` for structured prompt scaffolding, and MCP tools
for external capabilities.

**Composition law:** every skill's SKILL.md body carries its core process — including at least
one PDCA (Plan→Do→Check→Act) self-improvement loop with a clear improvement dimension (the
Check step's measurable signal, a threshold or convergence criterion, and a bound). Templates
are leaves: steps of that loop, rendered at the points the SKILL.md directs — never the
carrier of the loop itself.

---

## Registry counts (re-verified 2026-12-25)

| Surface | Count | Notes |
|---------|-------|-------|
| `SKILL.md` directories (`.agents/skills/*/`, repo root) | **73** | filesystem count: `find .agents/skills -mindepth 2 -maxdepth 2 -name SKILL.md`. |
| Core skills (`core: true` → `CORE_SKILL_NAMES`) | **9** | Derived at build time in `crates/agent_skills/build.rs`: `gemba-walk`, `falsifiability`, `metacognition`, `pragmatic-cybernetics`, `pragmatic-semantics`, `skill-discovery`, `skill-maintenance`, `superforecasting`, `therapy`. Runtime-locked (re-seeded on startup, unshadowable, pre-authorized, non-editable in UI) and closed under `dependencies:` (Rule 3). |
| Audience breakdown (`audience:`) | **46 `user` · 19 `platform` · 8 `curator`** | Enforced on all 73 shipped skills by `crates/agent_skills/build.rs`; rendered as ordered sections in Settings > Skills (`crates/settings_ui/src/pages/skills_setup.rs@group_skills_by_audience`). |
| Declared composition edges (`dependencies:`) | **27 / 73 skills** | Validated for target existence, uniqueness, no self-dependencies, and core delegation closure in `crates/agent_skills/build.rs`; checked fail-fast at invocation time by `SkillTool::run`. |
| Template namespaces (`kask/registry/templates/*/`) | **65** (**255** `.j2` templates) | Companion Jinja2 resources for `render_template` (63 skill namespaces + `docproc` + `experimentation`); counts come directly from the current tree. |
| Executable Lisp gate receipts (`lisp-receipts`) | **67 / 73 skills** (**232** fenced blocks in `SKILL.md` + 5 in the `listening` offline profile = **237**; checker parses **355** candidates) | Re-verified 2026-12-29 by `kask/scripts/check-skill-lisp-forms.sh` (`0` defects; 334 files scanned). The 6 skills without a fenced gate in `SKILL.md` are `ardia-mastery`, `grill-me`, `listening` (offline profile fences counted separately), `program-manager`, `speaking`, and `zotero`. |

### Current skill surface

The registry is not a static list of prompts; these are the current process
contracts behind the counts above.

| Skill | Current contract |
|-------|------------------|
| `code-simplifier` | New in this registry: read-only, behavior-preserving simplification triage. It records candidate and proposal ledgers, uses `CSD-1`/`CSD-2`/`CSD-3` gates, and routes an authorized next step to exactly one existing workflow; it never edits code (`.agents/skills/code-simplifier/SKILL.md`, `kask/registry/templates/code-simplifier/`). |
| `ardia-mastery` | Browser work through the embedded Ardia host or its default-loaded `ardia mcp` built-in. Tool permission is access control, not a per-recipe ceremony: browser tools follow the ordinary decision — allowed under global `allow`, prompted under `confirm`, blocked under `deny`, with an explicit per-tool rule winning. Consequential page actions still require the user's instruction (`.agents/skills/ardia-mastery/SKILL.md`, `crates/agent/src/tool_permissions.rs:1015-1070`, `kask/crates/kask_bridge/src/settings.rs:205-213`). |
| `production-readiness` / `program-manager` | Removal evidence is a first-class contract: census consumers, migrate, record the pre-deletion oracle, delete in the same change, and prove the post-deletion sweep. The PR-4 gate refuses incomplete removal rows; `zero_references` requires `find_references`, and unknown external consumers block automatic deletion (`.agents/skills/production-readiness/SKILL.md`, `.agents/skills/program-manager/SKILL.md`). |
| `kanban-task-management` | Durable delegation resumes under the original envelope/assignment approval for a non-terminal execution; a failed execution retries only within `max_retries`, with fresh native approval when `recovery_policy.require_explicit_resume_approval` is true (`.agents/skills/kanban-task-management/SKILL.md`, `crates/agent/src/delegation_ledger.rs:1078-1160`). |
| `prompt-enhance`, `region-routing`, `self-improvement`, `create-skill`, `elicit-rubric` | `render_template` calls pass complete JSON object documents through `context_path`, or serialize the same object as JSON text for inline `context`; the nested `context` key is template input, not the tool argument (`9a81d70914`, `crates/agent/src/tools/render_template_tool.rs`). |
| `code-review` / `verification-compression` | Review carries deterministic scope/severity/report/coverage/sharding gates (`CR-0`–`CR-7`, including `CR-6` per-file coverage ledger and `kask/scripts/diff-affinity.sh` + `CR-7` large-diff sharding), asymmetric IS/OUGHT `refute`, optional `behavior_impact`/`maintainer_decisions`, and optional provider-neutral external-review intake; verification compression must preserve expectation coverage, falsifiers, provenance, and fault-detection signal (`.agents/skills/code-review/SKILL.md`, `.agents/skills/verification-compression/SKILL.md`). |
| `tech-debt-audit` | New in this registry: read-only whole-repo or scoped debt audit and longitudinal ledger over `hkask-td-probe` telemetry, `TD-1`/`TD-2` gates, and Lean-checked governance invariants. It never edits source; approved repayment routes to `refactor-architecture`, `code-simplifier`, `tdd`, or `kanban-task-management` (`.agents/skills/tech-debt-audit/SKILL.md`, `kask/crates/hkask-td-probe/`). |

**Provenance — the numeric-predictions rule (2026-12-24).** The `code-review` contract requires a numeric, pre-registered prediction before detection work begins, so a review whose findings cannot be refuted is not dispatched. The requirement landed in `4eaf75e40b`, a commit whose message (`fix(regulation): bound reliability sample history`) names only the reliability-sample bound alongside a documentation sweep and never mentions the contract; `ea58cf6bee` later re-touched the same `SKILL.md` without naming it either. This paragraph exists because that history does not explain the rule: a reader asking why review demands predictions finds the answer here, and the landing commit is `4eaf75e40b`. The rule's two-layer enforcement — a missing `prediction` key is refused by contract validation, and an empty `{}` trips the template stop — is recorded on gemba card `bc23c9b2`.

**The SKILL.md is the source of truth.** A skill is its `SKILL.md`. Template crates are
read-only resources the skill body may reference via `render_template`.

**Two template populations under `kask/registry/templates/`:** Almost all `.j2` files carry the `[inference]` contract header (`contract.input` / `contract.output` terminated by `---`) validated by the agent-side `render_template` tool (`crates/agent/src/tools/render_template_tool.rs`), including the standalone `experimentation/experiment-protocol.j2` resource. Two exception classes bypass standalone agent contract parsing by design: shared Jinja partials (`coding-guidelines/anti-patterns.j2` via `{% include %}` and `eqm/predictive-markers.j2` via `{% from ... import %}`), and `docproc/` — a server-rendered population loaded by `hkask-mcp-corpus` via its `HKASK_TEMPLATE_ROOT` cached `minijinja` environment (`docproc/adjudicate-passages.j2` is dual-consumed by both the corpus server and `build-corpus-pipeline`, so it carries the `[inference]` header).

**Skills are evolving drafts (operator ruling 2026-09-26).** Every skill in `.agents/skills/`
is available to every install and every user. Skills and templates have no release state,
draft flag or developer-only tier: they change weekly or monthly through measured proposals,
not releases. Release vocabulary belongs to the Rust code, whose cadence is quarterly or
annual. The embedded seed payload equals the authored tree (pinned in
`crates/agent_skills/agent_skills.rs`). Marking a skill `core: true` locks it at runtime
against local edits and project-local shadowing (not in git); `audience` labels purpose for
discovery and Settings > Skills grouping without gating availability.

---

## Skills (73)

### Capabilities you invoke (47)

The bench instruments — what a zed-kask user (the principal investigator) invokes for their research, coding, and creative work.

#### Research, markets and forecasting

| Skill | Purpose |
|-------|---------|
| `experimental-design` | Design discriminating hypothesis tests before scientific spend: normalize provenance-carrying hypotheses, compare materially different candidate designs, gate validity and information, bind an executor, and produce versioned DesignSpec and FindingsSpec artifacts |
| `hypothesis-testing` | Orchestrate one human-gated hypothesis-testing lifecycle: framing, falsifiability, experimental design, preregistration, executor-backed measurement, sealed findings, independent grounding audit, and human review |
| `eureka-cycle` | Run one human-chaired discovery cycle over the Open Questions board: intake and routing, recall-cited candidate generation, the PI funding gate, delegated lifecycles, sealed pre-registered experiments, resolution in `gemba-walk`, and a study report — a loop orchestrator and router that owns no lifecycle |
| `superforecasting` | Calibrated probability forecasting (Tetlock's Good Judgment Project) |
| `scenario-planning` | Complete scenario project: Schwartz framing, forces and divergent 2x2 narratives with a quality gate and early-warning indicators, Tetlock quantification and propagation, Brier-scored resolution, Chermack assessment |
| `eqm` | Explanation Quality Markers: score forecast rationales against the predictive 12 of the 60 EQMs via `market_score_rationale`, validate against realized outcomes (Brier), and improve a rationale in-session without changing its probability |

#### Media, writing and diagrams

| Skill | Purpose |
|-------|---------|
| `transcript-reel` | Source-linked research recordings: transcribe, correct, annotate, search lexically with citations, select highlights, render excerpts/reels, and export |
| `ardia-mastery` | Embedded Ardia browser work through the CLI or the default-loaded `ardia mcp` built-in: target-bound tabs, untrusted page-data handling, task/action authorization, owned-tab cleanup, and explicit NOT RUN evidence labels |
| `listening` | Rotate through operator-authorized listening posts (Nostr follow sets, authors, observer-selected Nostr web-of-trust, Substack RSS, gated Brainstorm/newsletter/RSS/web sources, and authorized offline chats) and produce an evidence-linked session archive. The Nostr-panel `reader-handoff.jsonl` is merged by event id without becoming protocol truth. Read-only: no publishing, reactions, zaps, follow changes, payments, or configuration changes. The `offline_chat` profile preserves the former standalone listen skill's approval gate, immutable copy, evidence map, and manual reply drafts |
| `speaking` | Compose destination-specific publications from selected listening-archive items or outputs, preserve evidence links, show the exact payload, and honor each destination tool's approval policy, including autopublish where supported. Nostr uses the existing editor-signed article/note/highlight/list tools; Substack starts as a manual draft handoff. Listening never publishes |
| `writing-style` | Compose or rewrite prose from curated style corpora and validate the result against measured style centroids |
| `co-composition` | Author-directed co-composition for narrative fiction and expository prose: GOLEM v1.1 post-draft state extraction preserving human-authored codex lines, advisory epistemic-leak and continuity instruments (`CC-1`), blocking privacy/preservation/accepted-edit gates (`CC-2`/`CC-4`/`CC-5`), decoupled craft review, and optional delegation to `writing-style` |
| `composition-partner` | Author-directed composition partner for planning, drafting, revision, review, and graph maintenance; the author sets scope and accepts or rejects edits while the agent may write prose, propose options, run revision passes, and maintain the graph at whatever scope the author delegates |
| `story-craft` | Author-directed fiction co-composition and editorial critique anchored in GOLEM v1.1, Flower & Hayes, Genette, Phelan, Reza et al., and VeriForge mixed-initiative domain discovery, with advisory prose-budget instruments, citation-grounding gates, and author-declared convergence |
| `diataxis-diagram` | Generate Mermaid diagrams from code using Diataxis methodology |

#### Decisions, research and evidence

| Skill | Purpose |
|-------|---------|
| `mcda` | Multi-Criteria Decision Analysis with compensation masking |
| `wardley-mapper` | Generic Wardley mapping: inventory components, classify evolution, map value chain, derive strategy |
| `hypothesis-framer` | Research question framing via FINER + PICO |
| `structured-extraction` | Extract structured data from unstructured text |
| `grounding-verify` | Verify factual claims in text against source data: extract claims, assign provenance, scan narrative, compute fact_score |
| `elicit-rubric` | Bounded discovery interview that builds a DomainProfile, then elicits an expert's standard into a reviewable draft rubric pack with typed criteria, evidence/authority bindings, a standard-setting record, a non-compensatory decision rule, an evidence-linked decision-rationale and improvement-guidance contract, independent validation, and optional expert-vetoed Fermi/EQM probes. Draft-first: never activates a rubric or writes a board without explicit approval |
| `build-corpus-pipeline` | 10-stage corpus pipeline: convert → chunk → tag → embed → query → build_prompts → ingest_qa → assemble_dataset |
| `zotero` | Zotero personal/group library and PDF-annotation access, citation export, partitioned `?since=` corpus sync, and D10-validated `zk-ref-open` manifest mirroring through `hkask-mcp-zotero` (dry-run by default) |
| `direct-model-edit` | Direct weight-space model editing: check a run against a named vendor-card row, route blocker vs capability gap, localize a candidate direction by contrast, test it by intervention (random-direction control, strength series), edit under a surface budget, and attribute the measured change from paired answers (anchored on MIT CSAIL's "Sparks of Weight-Space Programming", 2026-11-02; added 2026-11-06) |

#### Working with the agent

| Skill | Purpose |
|-------|---------|
| `adhd-mode` | Session-scoped output mode shaping responses for a reader with ADHD: next-action-first, numbered steps, state restated across turns, capped lists, deterministic pre-send gate (render_template + lisp_eval), optional caveman compression variant (absorbed 2026-09-09) |
| `grill-me` | Socratic questioning to stress-test understanding |
| `improv` | Agent interaction grammar (Plussing, Yes And, Yes But, Riffing with optional ideation lenses) |
| `task-breakdown` | Convergent planning: vertical task slicing with acceptance criteria, checkpoints, and skill_match_query routing |
| `kanban-task-management` | Unified kanban task management across the full task lifecycle |
| `prompt-enhance` | General-purpose prompt enhancement: 7-type taxonomy routing with 3-tier effort knob |

#### Coding in your project

| Skill | Purpose |
|-------|---------|
| `code-review` | Convergent code review of a change against its stated spec: scope → multi-axis perspectives → adjudicate → report → optional implement |
| `code-simplifier` | Read-only, behavior-preserving simplification triage: evidence-bounded scope, candidate/proposal ledgers, deterministic `CSD-1`/`CSD-2` gates, and explicit routing to user-authorized cleanup workflows; never edits code |
| `tech-debt-audit` | Read-only whole-repo or scoped technical-debt audit and longitudinal ledger over `hkask-td-probe` telemetry, `TD-1`/`TD-2` Lisp gates, and Lean-checked governance invariants; routes approved repayment to refactor/simplify/test/kanban workflows |
| `diagnose` | Disciplined diagnosis loop: anchor → reproduce → hypothesise → instrument → fix → regression-test; uses `debug_inspect`, `debug_breakpoints`, and `debug_session` against Zed's native DAP stack when a debugger is the discriminating instrument (D148) |
| `tdd` | Test-driven development: red → green, one vertical slice at a time, tests only at agreed seams; refactoring is not in the loop (code-review owns it) |
| `bug-hunt` | Bug hunting expeditions against target crates using Weinberg, Beizer, Bach, Hendrickson methodologies, with native DAP debug tools for runtime state inspection and controlled reproduction (D148) |
| `refactor-architecture` | End-to-end architecture refactoring: discover friction, rank candidates, walk design tree, audit duplication, plan strangler-fig migration, verify integrity |
| `idiomatic-rust` | Type-driven Rust design through eight design principles, grounded by rust-analyzer and clippy: library/application routing, a source-cited GPUI annex, compile-clean bug-class checks, a drift-checked example harness, and a behavioral eval |
| `data-systems-correctness` | Design and verify data-layer correctness — model access patterns and invariants, choose isolation/replication/partitioning deliberately, reproduce write skew/lost-update/phantom anomalies, and prove conflict-safe behavior with tests |
| `production-readiness` | Audit and harden a service for real production — integration-point timeouts, bounded retries/backoff, circuit breakers, bulkheads, health checks, observability, honest capacity estimates, deploy/rollback verification |

#### Disciplines and methods for your work

| Skill | Purpose |
|-------|---------|
| `deep-module` | Module design via Ousterhout's depth criteria (kask-operationalized deletion test, depth score, ≤7 surface cap) |
| `falsifiability` | Eliminative inference: Popper falsifiability gate, Chamberlin multiple hypotheses, Platt strong inference, Pearl counterfactuals |
| `gradient-hunter` | Find steep gradients between populated and unpopulated regions of a codebase/telemetry/test field |
| `lean-prover` | Machine-checked proof construction through Curry-Howard/de Bruijn/Carneiro lens. Sibling to falsifiability |
| `logic` | Multi-modal formal reasoning: route the problem to deductive, inferential, description-logic or categorical mode; gate outputs with lisp_eval; delegate proofs to lean-prover and falsification to falsifiability |
| `patterns` | Structural diagnosis of organized behavior via reference dynamical patterns: critical transitions, first-order transitions, scale invariance, self-organized criticality, period doubling, flocking, Turing patterns, Kuramoto synchronization |
| `onto-anchor` | Resolve domain terms through the published-ontology fallback ladder before naming, classifying, or computing with them |

### Platform machinery (agent/operator-facing) (26)

These maintain the platform itself — the skill system, the Curator role, this fork's codebase, and this machine. They ship to every install like everything else (P5.1); this section labels their purpose, not their availability.

#### Fork-codebase development

| Skill | Purpose |
|-------|---------|
| `kask-seam-audit` | Convergent multi-skill audit of the zed-kask Kask-Zed seam (`DIVERGENCE.md` is the current numbered-seam authority); its measured-layout loop also runs standalone for GPUI cards and panels |
| `security-audit` | Target-scoped deep security audit of zed-kask code — a change, crate, MCP server, or named surface — against the OWASP LLM Top-10 (2025), MITRE ATLAS v5.1 and NIST SSDF SP 800-218A: deterministic evidence sweeps first, falsifier-backed findings citing file:line with verbatim evidence, defense-layer coverage verdicts, coverage honesty, and a hardening loop proposing ratchet entries for operator ratification, each pairing its positive-violation check with a mutation-validated legitimate-work check (or a recorded scope limit) (added 2026-10-24 with its four templates) |
| `mcp-tool-review` | Anchor a built-in MCP server's tools to published reference models and audit their functionality and quality — inventory reconciliation, fidelity-labeled checks, measured probes, bounded passes, and a findings artifact whose file:line citations are script-verified and routed to actuators |
| `provider-audit` | Two-directional provider contract audit over kask-adopted vendors: inbound (provider alignment with principles P1–P4 and values V1–V8) and outbound (our code's alignment with provider capabilities), over the profile layer at `kask/registry/providers/`; carries the provider lifecycle — adoption gate, drift trigger, scheduled cadence, announcement trigger, retirement pass |
| `upstream-rebase` | Manage upstream Zed rebases for zed-kask: per-D-seam-file strategy, mapped re-application, test-pin, DIVERGENCE.md update |
| `doc-update` | Realign the kask/docs tree with the code: condensation triage (<80 cap, working target 70), ground-compare-recompose per docs-set, file:line citation gates, corpus-tool decision point |
| `gpui-bench` | Design, write, review, run, and interpret production-shaped GPUI Criterion benchmarks (renderer/task benches, responsiveness, hang regressions, before/after evidence) |
| `verification-compression` | Compress a verification workflow without losing expectation coverage, falsifiers, failure visibility, provenance, or fault-detection signal; Lean-checked graph preservation |
| `zk-ref-open-sync` | Synchronize the `zk-ref-open` reference-model corpus with codebase citation changes: delta census, operator D10 licensing and commentary gate, incremental purge/re-embed/reseal, and Stage 11 bundle export verification |

#### Machine maintenance

| Skill | Purpose |
|-------|---------|
| `system-maintenance` | Weekly system maintenance for this machine over the `~/system-maintenance/` scripts: run the health check, interpret warnings, preview and classify cleanups with probe-before-delete, execute the disposable class only, surface manual-review items, verify with reconciled measurements, and report a ledger |

#### Governance and roles

| Skill | Purpose |
|-------|---------|
| `program-manager` | The agent's side of the Division of Responsibilities: recover the spec before building, design before coding, execute surgically, verify against a real definition of done |
| `product-manager` | The operator's side of the Division of Responsibilities: requirements as falsifiable outcome claims, spec provenance, acceptance criteria that can fail, ground-truth confirmation |
| `gemba-walk` | Human-in-the-loop review with the operator and Curator on the `Gemba walk` board: alert triage, then the gemba walk — the only place skills are evaluated |

#### Curator methods and memory

| Skill | Purpose |
|-------|---------|
| `metacognition` | Improvement-Kata self-reflection: grasp, target, predict, experiment (including branching inquiry with delegation), measure the gap; predictions recorded for operator scoring |
| `pragmatic-cybernetics` | Feedback loops, variety engineering, system homeostasis |
| `pragmatic-semantics` | Classify statements by certainty, constraint force, provenance; route computation steps to deterministic or probabilistic machines (D/P labelling, P8.4) |
| `therapy` | Memory therapy session — scan curator memory for contradictions, fragmentation, and miscalibrated confidence; resolve, then reify lessons as skills/templates/rules |

#### Skill-system meta

| Skill | Purpose |
|-------|---------|
| `create-skill` | Author or translate a skill: ontology research, PDCA derivation, scaffold under the artifact contract, prescreen, validate |
| `skill-maintenance` | Validate and audit existing skills, including the template-goal audit of `.j2` goals and callsites and the prescreen's body-side D/P labelling presence and label-vs-tool checks (P8.4); compare designs and file proposals for `gemba-walk` |
| `skill-discovery` | Route tasks to installed skills (fit-scored recommendations), detect capability gaps, evaluate candidates before installation |
| `skill-bundler` | Merge peer-level skill outputs into one grounded unified report (per-skill summaries, cross-skill insights, explicit conflicts, one bounded correction) |
| `self-improvement` | Unified self-induced update operator: nested PDCA + outer Improvement Kata across two pathways — Foundation Model (θ) and Scaffolding (Σ), including the GEPA prompt-evolution sub-loop |

#### Agent behavioral disciplines

| Skill | Purpose |
|-------|---------|
| `coding-guidelines` | Enforce Karpathy's four coding principles: Think Before Coding, Simplicity First, Surgical Changes, Goal-Driven Execution |
| `essentialist` | Recursive eliminative interrogation (Exist → Surface → Contract) |
| `region-routing` | Route task steps across the syntax-semantic x deterministic-probabilistic 2x2 regions: named tools per step, a deterministic gate per generating step, role checkpoints at semantic and dependency boundaries |
| `kata-improvement` | 4-step Improvement Kata PDCA pattern, the five-question Coaching Kata (coach role), and beginner_mode drills |
