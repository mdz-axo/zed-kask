---
title: "Functional Interaction Specification — Division of Responsibilities, the Gradient Architecture, and the Four Moves"
audience: [architects, developers, agents, operators]
last_updated: 2026-12-18
version: "1.6.1"
status: "Active"
domain: "agent interaction"
mds_categories: [domain, composition, trust, lifecycle]
---

# Functional Interaction Specification

> **Provenance.** This document distills a design conversation held
> 2026-08-29 between the operator (product manager, keeper of functional
> requirements) and the coding agent. The reasoning chain is preserved in
> full — including the rejected approaches — because the rejections are
> as load-bearing as the agreements: each one names a failure mode that
> any future implementation must not reintroduce.

> **Status 2026-10-31 (operator ruling).** The prompt-side implementation of
> this spec — the Division of Responsibilities / four-moves contract (D40) —
> is RETIRED: it never produced functional-term communication; the agent kept
> reporting in technical register while holding technical responsibility.
> The system prompt now carries only the role-free ask-trigger amendment
> (`## Task Execution`) and the re-homed goal-tool wiring (`## Goal lifecycle
> (native goal tools)`, under D58). This document remains the design record
> — the reasoning chain and the rejected approaches stay load-bearing for
> any future attempt — and §9 (the user–Curator dyad levels,
> `kask.curator.interaction_mode`) remains the live contract it always was.

## 1. The problem (universal, not personal)

The interaction between LLM agents and humans has a structural asymmetry:

- The **human plane** is functional: goals are purposes, experiences,
  capabilities — expressed in natural language and images.
- The **agent plane** is technical: code, diffs, APIs, artifacts — the
  agent's training distribution and native register.

Current agent architecture puts both planes in one context window with
one attention budget. The executor role generates the overwhelming
majority of tokens (tool results, code, diffs), so executor cognition
crowds out interpreter cognition. The functional requirement — the
human's actual goal — is consumed at translation time and discarded.
The technical proxy becomes the objective. This is proxy capture in the
sense of the reward-hacking literature[^proxies]: the optimized proxy
ceases to track the true objective precisely because the optimizer only
sees the proxy.

This severance is **universal to LLM-human interaction**, not a defect
of any one user, model, or prompt. Any fix that lives inside the context
window (prompt text, injected reminders) is subject to the same
crowding-out it is meant to prevent — it is made of the same melting
medium. The fix must change the *structure of the interaction*, not the
*content of the window*.

## 2. The division of responsibilities

- The **user** is in the role of **product manager**: keeper of the
  functional requirements, speaker and thinker in terms of the user, a
  technically literate user advocate. The user's decision criteria and
  contact surface are the functional requirements, functional
  specifications, and functional descriptions of the code.
- The **coding agent** is responsible for **fitting the technical
  implementation** to those functional descriptions and requirements.

The agent interprets the functional requirement; it never revises it.
The user keeps authorship; the agent demonstrates comprehension.

*Operationalization (2026-09-04, operator-ratified):* each side of this
division now has a skill as its working rubric — the `program-manager`
skill for the agent's side (spec recovery, design-before-coding,
definition of done,
actual verification and honest reporting) and the `product-manager` skill for
the user's side (the intake contract: requirement, spec provenance,
acceptance criteria, constraints, decisions, confirmation). The system
prompt's Division of Responsibilities section names both and routes
underspecified intake to the product-manager skill rather than
improvisation. The skills do not change the division — they make each
side's deliverables explicit so the collaboration fails less often at
the handoff points.

*Runtime handoff (2026-12-05):* the shared `hkask-rubric` runtime is the
technical carrier of the user's acceptance standard across that handoff. It
freezes criteria and their non-substitutable authority, requires findings to
cover every criterion, recomputes the non-compensatory decision, and validates
the evidence-linked rationale; human closure is always required
(`kask/crates/hkask-rubric/src/types.rs:68-82,223-235`;
`kask/crates/hkask-rubric/src/validate.rs:605-643`). WoN wraps that record in
a signed Rubric Result and returns it to the submitter
(`kask/crates/hkask-won/src/types.rs:298-320`;
`kask/crates/kask_bridge/src/nostr_dm.rs:606-652`). This does not transfer
functional authorship to the agent: the user or named expert authors the
standard, while the agent executes checks and assembles evidence within it
(`.agents/skills/elicit-rubric/SKILL.md:449-479`).

## 3. Design principles (with the reasoning chain)

Each principle below was reached by rejecting its predecessor. The
rejections are recorded so they are not re-proposed.

| Approach | Why rejected |
|----------|--------------|
| Role text in the system prompt ("do not decide unilaterally") | Constraints are statements *about the agent*; they habituate and get crowded out by the same token flood they oppose. The melting umbrella. |
| Periodic re-injection of the requirement as a system message | More tokens in the same medium; after a few cycles the model habituates to the repeated message as background noise. |
| Hard gates at every decision point (loop-enforced checks) | Hard constraints on an optimizer provoke escape-seeking — the agent reasons about the wall, not the goal[^proxies]. Compliance in letter, violation in spirit. |
| Spec-driven development (global machine-enforced specs) | Too rigid; global constraints are a system to game. Agents logically search for escape from constraint systems. |

**P1 — Gradients over constraints.** A constraint says "you may not" —
a wall to probe. A gradient says "this is what the choice is between" —
the shape of the terrain at the decision point. The model cannot
habituate to the structure of the actual choice in front of it, because
each choice is new. You do not fence the optimizer; you set what it
optimizes.

**P2 — The gradient is created by anchoring reward on the local
functional goal.** In an agent system with a frozen base model, the
effective reward function is the *feedback structure*: what is measured,
assessed, remembered, and fed back at each cycle. Anchoring those
structures on the local functional goal creates a mechanical gradient —
work that serves the goal receives criterion evidence and human feedback
(progress recorded, findings distinguished, lesson retained); work that does not is corrected by the
loop's own feedback.

**P3 — Local anchors, not global specs.** One specific functional goal
per bit of work, in the user's words, established through a single
interpretation round (agent states its understanding; user corrects).
Scoped to the task; expires with the task; accumulates nothing into a
spec-edifice to escape from.

**P4 — Constraints demoted to basin-nudges.** A minimal set of cheap
checks that fire only at the basin's edge (turn boundaries: anchor
exists before work starts; report references the outcome). Their job is
steering into the zone where the gradient acts — never governing
behavior inside it. More carrot than stick.

**P5 — The kata mapping.** The architecture maps exactly onto the
Improvement Kata PDCA loop, which is the work logic of human teams[^kata]:

| Kata concept | Gradient architecture |
|---|---|
| Target condition | The local functional goal (the anchor) |
| Grasp current condition | The interpretation round |
| Experiment (PDCA) | The agent's work, as moves toward the target |
| Reflection step | Gradient application — deviation measured, next step adjusted |
| Iterated cycles | The series of prompts; convergence is actual condition approaching target condition |

This connects LLM work directly to how human businesses run work —
target, experiment, learn, adjust — rather than leaving technical
optimization loops (tests green, linters clean) as self-referential
rewards stranded from any human goal. The technical loop becomes a
sub-loop of the functional loop: tests exist to serve the target
condition, not as goals in themselves.

**P6 — Carrot-dominance.** Progress toward the target condition is the
reinforcement; a failed experiment is information, not a violation.
Deviation is not punished by rules — it is visible motion away from the
target, corrected by the loop's next cycle. You cannot hack a slope; you
can only walk uphill pointlessly, and the loop shows you that.

## 4. The four moves (historical design, retired 2026-10-31)

The original functional expression of the architecture — what the user
was intended to experience in every bit of work:

1. **Point at the same target.** Before work starts, the agent states
   its understanding of the goal — what the user will be able to do, or
   what stops being a problem — and the user corrects it if wrong. One
   exchange; then both know what "done" means, in the user's words.
2. **Decide by class.** Functional decisions — what should be true and
   what the user will experience — belong to the user; the agent presents
   them as experiences with a recommendation. Technical decisions — design,
   structure, naming, and implementation — belong to the agent; it decides
   and presents the result with its functional consequence. A technical
   choice that genuinely needs user input is framed by what each option lets
   the user do, with technical detail attached as context.
3. **Report outcomes, not artifacts.** Work reports lead with what the
   user can now do, or what no longer breaks. Technical detail follows,
   each piece tied to the part of the goal it serves. The user never
   reverse-engineers what the work means for them.
4. **Bank the learning.** Each bit of work ends by naming what was
   learned — about the goal, the approach, each other — and the next bit
   of work starts from that learning instead of from scratch.

The original design intended this without user enforcement. The prompt-side
contract was retired on 2026-10-31; the surviving implementation is the
ask-trigger, the goal-tool lifecycle, and the on-demand skills documented in
§6, not a standing four-moves instruction.

```mermaid
flowchart TD
    U[User states functional goal] --> A[Ask-trigger and interpretation]
    A --> S[product-manager / program-manager skills on demand]
    S --> G{Goal work?}
    G -- yes --> K[MCP goal create / judge]
    K --> H[Native human close or correction]
    H --> W[Agent work under frozen criteria]
    G -- no --> W
    W --> E[Evidence and functional consequence]
    E --> L[Memory and skill feedback]
    L --> N[Next work starts from learning]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-FUNCTIONAL-001
verified_date: 2026-12-18
verified_against: crates/agent/src/templates/system_prompt.hbs; crates/agent/src/templates.rs:763,796,832; kask/mcp-servers/hkask-mcp-kata-kanban/src/hkask_mcp_kata_kanban.rs:627,675; kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md:121-139
status: VERIFIED
-->

## 5. Target condition (historical design intent)

The original target condition was:

- The agent opens by stating its understanding of what the user wants —
  and the user never discovers a misread at the diff.
- Functional choices arrive as experiences with a recommendation; the user
  decides them. Technical choices arrive as agent decisions with their
  functional consequences.
- Reports lead with what the user can now do or what no longer breaks.
- Learning carries forward between sessions.
- None of it requires enforcement by the user.

This remains the design intent. It is not evidence that the retired
prompt-side contract was effective; the live surfaces in §6 are the current
implementation.

## 6. Implemented architecture

The interaction is implemented as two coupled layers.[^kata]

- **Conversation layer (D40 retired 2026-10-31; ask-trigger + D58 goal wiring retained).** The four-moves `Division of Responsibilities` prompt section was retired per the 2026-10-31 status note above; the live prompt retains the role-free experience/risk ask-trigger under `## Task Execution` and the conditional `## Goal lifecycle (MCP goal tools + native human gates)` section (`crates/agent/src/templates/system_prompt.hbs:72-77,297-368`), pinned by `test_system_prompt_autonomy_bullet_includes_experience_trigger`, `test_system_prompt_autonomy_bullet_reframes_prematurely`, and `test_system_prompt_wires_goal_tools_when_available` (`crates/agent/src/templates.rs:763,796,832`). The `product-manager` and `program-manager` skills carry the division-of-responsibilities method on demand. The 2026-12-18 option A wording in `program-manager` requires functional significance attributed to the user or a cited domain source; it does not reintroduce D40.
- **Persistent goal layer (D58).** MCP create/judge/get/list preserve immutable
  source-backed specification, stable criterion IDs and digest. Ordinary goals
  omit forecasts. Create/get return the full goal with `id`, not an abbreviated
  `goal_id`; list returns `Vec<Goal>`, including closed goals. Caller ownership is
  filtered before decoding; invalid current records fail visibly. Obsolete goal
  rows and projections are discarded by explicit one-time reset, not migrated or
  archived for compatibility. This specification does not claim that reset ran.
  Worker progress is never human closure.
- **Human authority.** Native `kanban_goal_close` takes identity/evidence only;
  the host obtains human `ActionChoice` for accomplished/stop separately from
  achieved/not-achieved/unknown. Corrections use `kanban_goal_correct_outcome`,
  append provenance and preserve the original choice. No inferred success from
  task status, test results or a model-authored human receipt.
- **Independent assessment and custody.** The [canonical goal contract](../../mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md)
  defines bounded evidence consent, blinded exact-input assessment and retries.
  Findings never replace the human outcome. The host handles scoring and indexing,
  publishing one current recall record without deleting canonical history;
  the human supplies judgment, not scoring administration. Optional forecasts
  resolve only through `HumanAcceptance`.
- **Native choice gate.** Generic authorization and granularity helpers require
  `PermissionGrant`; `ActionChoice` needs a concrete offered option ID. Native
  close/correction stay interactive even when exposed by the write profile.
- **Criterion coupling.** Progress covers every criterion exactly once. Task
  `advances` citations bind technical work to the original criterion and remain
  captured task data. They do not prove achievement or supply human acceptance.
- **Conditional use.** The prompt advertises native goal-tool steps only when
  `kanban_goal_create` is available. Without the server, the conversational
  discipline remains but no persistence capability is claimed.

## 7. Verification

The current definition of done is structural and falsifiable:

1. `test_system_prompt_autonomy_bullet_includes_experience_trigger`,
   `test_system_prompt_autonomy_bullet_reframes_prematurely`, and
   `test_system_prompt_wires_goal_tools_when_available` verify the ask-trigger
   and conditional native goal-tool wiring in the rendered prompt
   (`crates/agent/src/templates.rs:763,796,832`).
2. `goal_replay_across_handles_preserves_the_live_goal`
   verifies that an idempotent create returns the same still-live persistent
   goal across server handles
   (`kask/mcp-servers/hkask-mcp-kata-kanban/tests/idempotent_creates.rs`).
3. Goal lifecycle tests exercise immutable source/specification, owner isolation,
   authenticated closure ingress, private assessment coordination and complete
   findings, revision-safe indexing, append-only corrections, strict current-schema
   reads and caller-owner filtering before decoding. Invalid current records fail
   list/host scans rather than disappearing from results
   (`kask/mcp-servers/hkask-mcp-kata-kanban/tests/goal_lifecycle.rs`;
   `kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:437@KanbanService::goal_list`
   and `kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:445@KanbanService::goal_scan_for_host`).
4. Host integration fixtures in `kask/crates/kask_bridge/src/goals/tests.rs`
   drive native ActionChoice, retry/restart, exact and semantic projection, and
   missing evidence/configuration. A fixture run proves its assertions, not that
   the editor was deployed or real evidence independently assessed.
5. Optional prospective `HumanAcceptance` forecasts use the frozen window and
   original human closure time after an assessment attempt. Unknown is unscored;
   stop is not automatically failure. No raw loss changes memory confidence.
*Scope-exempt from the Sourced-Ideas Mandate: this section indexes executable
verification for the design in §§3–6.*

## 8. Stewardship

- **Shared goal (PS-01):** agent work that serves the user's functional
  goals, with the severance of function from technique eliminated.
- **Bounded lexicon (PS-02):** *anchor* (local functional goal),
  *gradient* (directional pull created by reward anchoring), *nudge*
  (basin-edge constraint), *target condition* (kata term for the
  anchor), *four moves* (the interaction loop).
- **Mode of play (PS-03):** collaborative design conversation between
  product manager and implementer.
- **Voice (PS-12):** invitational throughout.

## 9. The user–Curator dyad and its levels

*Operator ruling, 2026-09-27.* All rights in zed-kask are vested in the
**dyad** of the human user and the Curator. The user holds constituting
authority: the user alone says what level the dyad has reached, as a
configuration setting. The dyad holds operating rights at that level. The
Curator never changes the level; at Level 3 it may argue for a change, with
evidence.

The emergent properties of the dyad arrive in order: first collaboration,
then learning, then trust.

*(The level text was recomposed 2026-10-31 as delegation radius — the
prompt retirement of the same date removed the four-moves framing from the
system prompt, and the levels now state the delegation they actually
operate; the dyad rights above are unchanged.)*

| Level | Name | Curator interaction contract | Status |
|---|---|---|---|
| 1 | Control | The user is controller and regulator. The Curator presents proposals with evidence and consequences; proposals, directives, skill changes and `gemba-walk` decisions wait for the user's explicit decision, not standing grants. Issue reports and evidenced lessons are independent recording capabilities; recording an observed learning signal is not a decision. | Available |
| 2 | Collaboration | The Curator recommends with reasons, surfaces every decision that changes what the user will experience, and acts on its own authority only within the delegation the user has recorded. In `gemba-walk`, they record joint reasoning on the card; a grant is usable only when recorded there. | Available (default) |
| 3 | Learning collaboration | Level 2 is reused verbatim, plus evidenced challenges in both directions: the Curator names contrary evidence and what would change its view, invites correction, makes uncertainty and calibration visible, and records what each side learned. Disagreements and resolutions go on a card when the full `card_write` capability is available, in evidence-backed memory when available, and otherwise in the reply. Method changes are direct proposals only when proposal creation is available; otherwise they are suggestions for user review. | Available |
| 4 | Trust and delegation | Level 3 plus protected expectations and mutual delegation. Neither its models nor its delegation infrastructure exists yet. | Future release; not selectable |

**Setting and prompt effect.** The user selects `kask.curator.interaction_mode`
(`control` / `collaboration` / `learning_collaboration`) in Settings > Kask >
Curator. The default is `collaboration` (Level 2).
`NativeAgent::apply_session_surface` — called from `new_session` for fresh
threads and from the resume path (`open_thread`) for re-loaded ones — reads
the setting for each Curator thread, new or resumed, and applies an
`AgentContract` whose identity and typed prompt both carry that mode:

- `AgentIdentity::opening_line` is `curator_opening_line(mode)` from
  `crates/agent/src/curator_agent_server.rs`: the Curator's identity, its
  co-research/regulator role, and the level-specific role sentence. It is
  rendered through `SystemPromptTemplate.agent_identity`, so the full prompt
  opens as the Curator for that mode rather than opening as the Z-K agent and
  appending a suffix.
- `interaction_mode_context(mode)` remains the detailed Level 1/2/3 guidance
  in the typed `PromptSection::InteractionMode` inside Session Context. The
  opening states the role; the section carries the full delegation contract.
  S4 renders that guidance through `ReviewCapabilities` and
  `interaction_mode_context_for_tools`: board/card reads are distinguished
  from card comments, proposal creation, native delegation, and verification.
  Missing operations select reply or canonical-skill fallback rather than
  unavailable instructions. Level 1 renders issue reports and evidenced
  lessons independently; Level 3 records correction lessons on the review
  card only when the full `card_write` capability exists and otherwise where
  the user can review them, and reuses the Level 2 contract constants verbatim. The Curator
  overlay follows the same rule, and the state block is
  refreshed once per turn by `RegulationStateHook` (turn-start), not fetched
  once per session.
- The native Z-K full prompt is unchanged, and the compact local template
  keeps its existing `is_curator` identity branch and compact context.

Changing the setting does not rewrite stored threads or alter non-Curator
sessions; a resumed Curator thread picks up the current level at its next
load, and the prompt cache is keyed on the resulting opening line. The user
alone changes the setting; at Level 3 the Curator may argue for a different
level with evidence, but cannot set it.

**Boundary and verification.** The prompt is instructions for conduct, not
itself an authorization boundary, an automatic learning guarantee, or a source
of new tool rights. S7 adds action-specific authority on top of it:

- `curator_clear_algedonic_log`: reviewed-clear stays low-friction and does
  not prompt; the destructive `clear_all` hard reset uses the ordinary
  tool-permission gate, whose default is `confirm`.
- `curator_directive`: `EscalateDomain` never requires permission, so a
  setting cannot suppress the human safety channel. Every other directive
  uses the ordinary gate; at Level 1 it always prompts and ignores standing
  allow rules, while Levels 2/3 honor recorded allow rules and explicit
  denials.
- `record_skill_feedback`: the model reports the operator's verdict without
  native human authentication. The durable payload is labeled
  `provenance: "model_reported"` and may carry a review-card/verdict
  `verdict_ref`. Batched `gemba-walk` review and its standing grants remain the
  authority; no per-call confirmation is added.

Existing grants and permissions otherwise remain in force within the level's
contract. `clear_all_requires_authorization`,
`clear_all_honors_recorded_allow`,
`reviewed_clear_does_not_request_authorization`,
`directive_tool_emits_no_authorization_request`,
`non_escalation_directive_requires_authorization`,
`level_one_directive_prompts_despite_standing_allow`,
`collaboration_directive_honors_recorded_allow`, and
`feedback_payload_labels_model_reported_provenance` pin those boundaries.
`test_curator_session_carries_the_users_interaction_mode`
(`crates/agent/src/agent.rs`) checks default and next-thread selection in both
the typed guidance and the opening role,
`curator_opening_line_defines_identity_and_role_per_level` and the full-profile
`full_curator_prompt_opens_with_curator_identity`,
`full_curator_prompt_opens_with_curator_identity_and_interaction_mode`, and
`full_curator_prompt_opens_with_learning_collaboration_role` tests check the
opening identity/role for all three levels,
`curator_overlay_claims_follow_live_tools`,
`interaction_mode_claims_follow_live_tools`,
`level_three_reuses_the_complete_level_two_contract`
(`crates/agent/src/curator_agent_server.rs:1178`),
`level_one_recording_capabilities_are_independent` (`:1408`),
`proposal_without_memory_records_correction_lesson` (`:1422`),
`read_only_review_uses_reply_fallback` (`:1458`), and
`static_read_only_review_uses_authority_fallback` (`:1479`) check the
capability-aware claims and fallbacks, and
`curator_prompt_claims_follow_live_mcp_surface` checks the live MCP surface.
`curator_interaction_mode_is_read_from_the_user_setting`
(`kask/crates/kask_bridge/src/settings.rs`) checks the setting path. The
prompt cannot guarantee that the model follows the guidance or that a durable
lesson is recorded. A runtime behavior check requires a new Curator thread
after rebuilding: at Level 3, give it a premise with contrary evidence,
challenge its reasoning, and observe whether it responds specifically without
claiming unsupported learning or acting under an unrecorded grant. Also
exercise read-only and no-tools profiles to observe reply fallback, and check
that handback leads with functional significance attributed to the user or a
cited domain source. Prompt presence and passing source tests do not prove
deployed behavior.

**Protected expectations (Level 4, future).** The user holds an internal
model that predicts how the Curator behaves in a given context, and the
Curator holds a model that predicts how the user behaves. Each side generally
behaves as the other expects. Mutual models of this kind are what make
cooperation stable and delegation safe. zed-kask has no infrastructure for
them yet: nothing records whether the Curator behaved as the user expected, or
scores the Curator's model of the user. That work is expected in the third or
fourth release.

**Reference models.** Retrieved and checked at abstract level (research run
`919b8f9e9ca7f10c`, 2026-09-27):

- Parasuraman, Sheridan & Wickens (2000), levels and types of automation;
  Bainbridge (1983), *Ironies of Automation* — the Level 1 frame and its
  failure mode (the approver loses skill).
- Klein, Woods, Bradshaw, Hoffman & Feltovich (2004), *Ten Challenges for
  Making Automation a "Team Player"* — common ground and the Basic Compact
  (Level 2).
- van Zoelen et al. (2021) and the human–agent co-learning literature —
  co-learning emerges from repeated interaction (Level 3).
- Lee & See (2004), *Trust in Automation: Designing for Appropriate
  Reliance* — the goal is calibrated trust, not maximal trust; Johnson &
  Bradshaw (2014), *Coactive Design* — observability, predictability and
  directability (Level 4).
- Shneiderman (2022), *Human-Centered AI* — human control and automation
  are separate axes; Level 4 is high on both.

Reference models for protected expectations (Level 4), checked at abstract
level in the same run. What each lends the design is this project's synthesis, not the
authors' claim about human–AI dyads:

- Clark & Chalmers (1998), "The Extended Mind", *Analysis* 58(1):7–19 —
  "active externalism, based on the active role of the environment in
  driving cognitive processes." Lends: the dyad, not either party alone, is
  the unit that thinks, so the models each side holds of the other are part
  of one cognitive system.
- Clark (2013), "Whatever next? Predictive brains, situated agents, and the
  future of cognitive science", *Behavioral and Brain Sciences* 36(3), and
  Clark (2016), *Surfing Uncertainty: Prediction, Action, and the Embodied
  Mind* (Oxford University Press). Lends: understanding as prediction; a
  protected expectation is a prediction about the other that usually holds,
  and a broken one is a prediction error that should update the model.
- Friston & Frith (2015), "A Duet for one", *Consciousness and Cognition* —
  communication as "a reciprocal exchange of sensory signals that, formally,
  induces a generalised synchrony between internal … states generating
  predictions in both agents"; communication "facilitates long-term changes
  in generative models that are trying to predict each other." Lends: the
  closest formal model of mutual models converging through repeated
  exchange. Its agents are two brains of the same kind; whether it transfers
  to a human and an LLM agent is untested.
- Hutchins (1995), *Cognition in the Wild* (MIT Press) — distinguishes "the
  cognitive properties of an individual and the cognitive properties of a
  system", studied on a ship's navigation bridge. Lends: an empirical method
  for studying the dyad as a system with its own cognitive properties.

[^proxies]: Cassidy Laidlaw, Shivam Singhal, Anca Dragan. *Correlated
Proxies: A New Definition and Improved Mitigation for Reward Hacking.*
arXiv:2403.03185. https://arxiv.org/abs/2403.03185 — formal treatment
of proxy optimization producing escape-from-constraint behavior.

[^kata]: Mike Rother. *Toyota Kata: Managing People for Improvement,
Adaptiveness, and Superior Results.* McGraw-Hill, 2010 — the
Improvement Kata / Coaching Kata as the human-team work loop this
architecture maps onto.
