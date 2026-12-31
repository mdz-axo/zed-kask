---
title: "The Co-Research Environment — The Thesis of zed-kask"
audience: [architects, users, agents]
last_updated: 2026-12-29
version: "0.3.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# The Co-Research Environment — The Thesis of zed-kask

**Purpose:** The identity statement of zed-kask — what this platform *is*, and what follows from that. It completes the charter triad: [`magna-carta.md`](magna-carta.md) states the liberties (what the system may not do to the user); [`magnifica-humanitas.md`](magnifica-humanitas.md) grounds the values (why); this charter states the thesis (what).

## The Claim

> **zed-kask is a co-research environment: a code editor grown into an instrumented research platform, where the human is the principal investigator — holding the question, the judgment, and the veto — and the agents hold the instruments, the methods, and the memory.**

Three precisions, because articulations drift:

1. **Environment, not person.** The platform is the institution, not a peer with standing opinions. The collaboration is real but asymmetric (V4 subsidiarity): the human directs; the agents are staff; the platform is the workshop.
2. **Domain-general, not audience-general.** Codebases, documents, markets, and scientific hypotheses are all live research domains in this environment today. The instrument is calibrated to its principal investigator; it is not a product for hypothetical users, and "general" is never a mandate to genericize.
3. **Honest about the flagship.** The primary research domain today is the codebase; the other domains are increasingly exercised. The thesis claims what is true now, not what is aspired to.

## The Anatomy

Map a research institution onto zed-kask and every seat is occupied:

| Research institution | zed-kask |
| --- | --- |
| Instruments & labs | The MCP servers — research (evidence ledgers, verification states), corpus, scenarios, experimentation |
| Methods & protocols | The skills — superforecasting, hypothesis-framer, falsifiability, experimental-design, hypothesis-testing, grounding-verify, program-manager — plus the shared `hkask-rubric` assessment runtime and the WoN work protocol |
| Lab notebook & pre-registration | The experimentation server (sealed eval contracts, fitness records) and verification-primary goals with optional eligible forecasts |
| Library & institutional memory | The corpus and curator memory; therapy reorganizes curator memory |
| Peer review & governance | The `gemba-walk` skill and `Gemba walk` board, consent gates, skill-use issue reporting |
| Integrity & accounting | Brier scores, calibration curves, verification states, completion records that cite commit hashes |
| Ethics & telos | Magnifica Humanitas and its discernment test |
| Principal investigator | The user |
| Research staff | The agents, under the operator's question and judgment |

## Two Distinguishing Properties

1. **Measured epistemics, not asserted ones.** Forecasts are Brier-scored, rationales are EQM-scored, claims carry verification states, and calibration is tracked against resolved outcomes. A claim with no ground is noise; the platform instruments the grounding.
2. **Self-hosting.** The platform's own primary research subject is the platform — self-improvement, skill-maintenance, therapy, and experimentation-on-skills run the scientific method on the system itself.

## The Lineage

The specific case came first. The hypothesis-testing program translates Sakana's AI Scientist (v2, arXiv:2504.08066; v3, arXiv:2610.18933) into human-in-the-loop form: Sakana automates the researcher out of the loop and then needs mechanical policemen to keep the unattended loop honest; zed-kask seats the researcher in and needs instruments and accountability instead. The initial `co-scientist` name and direct framing-to-harness path were retired on 2026-10-18: the functional surface is now `hypothesis-testing`, which delegates study construction to the deep `experimental-design` method before preregistration. The landed instruments include the experimentation server's rubric block, variant roles, sealed eval contracts, and final evaluations ([`experimentation.md`](../../reference/mcp-servers/experimentation.md)), plus the D1–D4 operator rulings in the derived ontology registry (commits `4b652e8eb9`, `cfe8ecb654`). This charter is the general case: that principle was never one feature's design constraint — it is the platform's identity.

A contemporary contrast sharpens the same line. Sage-A1.5 (Sage-A1.5 Team, Shanghai Artificial Intelligence Laboratory, arXiv:2610.28578, 2026) trains task delegation, parallel orchestration, and evidence verification into the model's own execution policy — "learned model capabilities rather than … fixed rules in an external framework." zed-kask makes the opposite allocation: orchestration and verification live in the harness as inspectable skills, deterministic gates, independent assessment, and native human closure, because in-weights verification is opaque and cannot supply the accountability this charter requires. The contrast is not absolute — the paper's own case studies still commit real state changes through an independent numerical gate — but the locus of authority differs: the model proposes, the harness and the human dispose.

## Worked Expression: Work on Nostr (WoN)

WoN is the protocol-level expression of this thesis for commissioned work. It
separates (1) the Condition/Offer that freezes the conditions of satisfaction,
(2) the Commit and Submission of Work that bind the worker and the delivered
artifact, and (3) the Rubric Result that tests whether the work met those
conditions (`kask/crates/hkask-won/src/hkask_won.rs:1-11`;
`kask/crates/hkask-won/src/types.rs:173-181,240-259,298-320`).

The third part is an assessment, not a claim of truth. `hkask-rubric` freezes
the criteria and their non-substitutable authority, records findings, recomputes
a non-compensatory decision, and requires an evidence-linked rationale and
human closure (`kask/crates/hkask-rubric/src/types.rs:223-235`;
`kask/crates/hkask-rubric/src/validate.rs:392-432,512-643`). Execution can
graduate from automated agentic verification through human-mediated to
human-managed review without changing a criterion's required authority
(`kask/crates/hkask-rubric/src/types.rs:84-102`;
`kask/crates/hkask-rubric/src/validate.rs:186-235`).

In zed-kask the editor signs the Rubric Result and returns it to the submitter
as a NIP-17 DM after native approval; the DM path verifies the assessor signer
and submitter recipient (`kask/crates/kask_bridge/src/nostr_signing.rs`;
`kask/crates/kask_bridge/src/nostr_dm.rs`). Settlement is a separate,
also approval-gated act (`kask/mcp-servers/hkask-mcp-wallet/src/won_settlement.rs:124-147`).
Machines therefore produce work, evidence, and checks while humans retain
named judgment, closure, and spend authority. WoN is the implementation
vehicle for an ACN-compatible commitment profile where ACN is usable, and the
standalone alternative where it is not. WoN v1 itself is the ratified six-kind
micro-NIP; it does not yet implement ACN's bilateral counter-offers or
automated verdict-to-settlement. Any ACN-compatible profile must preserve
native human closure and spend approval
([`longitudinal-agent-harness-bindings.md`](../longitudinal-agent-harness-bindings.md) §4).

## The Collaboration Test

The values charter carries a discernment test (*does this make human life more human?*). Its operational sibling, applied at design time rather than cleanup time:

> **Does this change deepen the human's seat at the bench — or automate the human out of it?**

It has already been applied once, ad hoc, when the autonomous-scientist surface was cut (commit `4b652e8eb9`); this charter makes the test standing.

## What This Is Not

- **Not an autonomous agent.** Unattended operation is not a goal. Where a loop must run long, it runs under sealed contracts, consent gates, and review — never without a seat for the human.
- **Not audience-general.** No genericization for hypothetical users; the instrument serves the principal investigator it has.
- **Not a person.** The agents hold instruments, methods, and memory — not standing opinions. Challenges to the human's premises are welcome (Level 3); decisions rest with the human.

## Identity, Contract, Methods

The working contract within this environment — functional decisions are the user's, technical decisions the agent's — stands as a matter of working relationship (this charter is its design record; its prompt-side four-moves implementation was retired 2026-10-31 — it never produced functional-term communication). The skills are the *methods*: `program-manager` for code-producing work, `hypothesis-testing` for inquiry cycles, `experimental-design` for the design deep module, `superforecasting` for forecasts.

The identity is wired where agents read it: the Curator overlay's `## Identity` block (`CURATOR_STATIC_CONTEXT`). The native system prompt's opening sentence names the **Z-K agent** — the Zed agent in zed-kask — and is correct for that agent; it is not the Curator's identity. S3 makes the Curator's identity/role contract explicit: `AgentIdentity::opening_line` is a function of the agent and `kask.curator.interaction_mode`, so the full prompt opens with the Curator's identity and level-specific role rather than appending level guidance after a Z-K identity. The base co-research role-frame sentence was retired on 2026-10-31; this charter is the authority the overlay points at.


<!-- Consolidated 2026-12-29: the live user–Curator dyad section is retained here; the superseded design material remains in git history. -->

#### 9. The user–Curator dyad and its levels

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
| 4 | Trust and delegation | Level 3 plus protected expectations and mutual delegation. Neither its models nor its delegation infrastructure exists yet. Standing prerequisite (Cheong et al., 2026, RT3): outward-looking delegation disclosure on unattended external actions (live on Nostr via editor-side NIP-32 `kask.delegation` / `autopublish` tags in `kask/crates/kask_bridge/src/nostr_signing.rs`, attesting only that interactive operator approval was bypassed — not that an untagged interactively approved event had zero AI drafting assistance). | Future release; not selectable |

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

### Live functional interaction (consolidated from the functional-interaction specification)

```mermaid
flowchart TD
    U[User states functional goal] --> A[Ask-trigger and interpretation]
    A --> S[product-manager / program-manager skills on demand]
    S --> G{Goal work?}
    G -- yes --> K[MCP goal create with frozen criteria]
    K --> W[Agent work under frozen criteria]
    G -- no --> W
    W --> E[Evidence and functional consequence]
    E --> J[MCP goal judge: worker verdict + per-criterion evidence]
    J --> H[Native human close or correction]
    H --> L[Memory and skill feedback]
    L --> N[Next work starts from learning]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-FUNCTIONAL-001
verified_date: 2026-12-29
verified_against: crates/agent/src/templates/system_prompt.hbs; crates/agent/src/templates.rs; kask/mcp-servers/hkask-mcp-kata-kanban/src/tools_boards.rs; kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md
status: VERIFIED
-->
