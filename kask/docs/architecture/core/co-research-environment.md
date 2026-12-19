---
title: "The Co-Research Environment — The Thesis of zed-kask"
audience: [architects, users, agents]
last_updated: 2026-12-10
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

The working contract within this environment — functional decisions are the user's, technical decisions the agent's — stands as a matter of working relationship ([`functional-interaction-spec.md`](../functional-interaction-spec.md) is its design record; its prompt-side four-moves implementation was retired 2026-10-31 — it never produced functional-term communication). The skills are the *methods*: `program-manager` for code-producing work, `hypothesis-testing` for inquiry cycles, `experimental-design` for the design deep module, `superforecasting` for forecasts.

The identity is wired where agents read it: the Curator overlay's `## Identity` block (`CURATOR_STATIC_CONTEXT`). The native system prompt's opening sentence names the **Z-K agent** — the Zed agent in zed-kask — and is correct for that agent; it is not the Curator's identity. S3 makes the Curator's identity/role contract explicit: `AgentIdentity::opening_line` is a function of the agent and `kask.curator.interaction_mode`, so the full prompt opens with the Curator's identity and level-specific role rather than appending level guidance after a Z-K identity. The base co-research role-frame sentence was retired on 2026-10-31; this charter is the authority the overlay points at.
