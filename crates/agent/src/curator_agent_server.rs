//! Curator agent server — the Curator's contract on the shared native engine.
//!
//! The Curator and the Z-K agent are distinct agents on one engine. The
//! Curator keeps the shared coding tools and native session machinery, with
//! its own prompt identity, interaction-mode role, action tools, and
//! regulatory context:
//!
//! - **Shared read tool**: native and Curator sessions both use the single
//!   `curator_status` implementation for regulation health
//! - **Curator action tools**: directives and explicit log maintenance
//! - **Curator context**: appended to the system prompt via `static_context`,
//!   describing the Curator's role and current system state
//!
//! The background metacognition loop (sense→compare→compute→act) is spawned
//! once, process-globally, in `crates/zed/src/main.rs` — not by this server.
//! Every native and Curator thread reads from that shared loop via the same
//! `CuratorStatusTool`; this overlay does not register a second status tool.

use std::{any::Any, rc::Rc, sync::Arc};

use agent_servers::AgentServer;
use anyhow::Result;
use fs::Fs;
use gpui::{App, Entity, SharedString, Task};
use project::{AgentId, Project};

use crate::{CURATOR_AGENT_ID, ThreadStore};

/// The Curator's static context — appended to the system prompt.
///
/// This is NOT a full system prompt override. It's injected via
/// `Thread::static_context` and rendered after the project context section.
/// The shared harness instructions remain intact — the Curator gets all the
/// coding instructions PLUS this regulatory context. Its opening identity
/// and interaction-mode role are rendered separately by
/// `AgentIdentity::opening_line` (S3).
///
/// The `### Learning loop` block states the Curator's part in the skill
/// learning loop; the loop itself is documented and diagrammed as
/// `DIAG-ARCH-LEARNING-LOOP-001` in `kask/docs/diagrams/architecture.md`.
/// Keep the two in step.
///
/// The `## Identity` block carries the platform thesis — the co-research
/// environment charter,
/// `kask/docs/architecture/core/co-research-environment.md` — and its
/// collaboration test; the `### Values grounding` block carries the values
/// charter. Keep each in step with its charter.
///
/// The `### Reference models` block carries the reference-model discipline
/// (derived `reference_model`, operator ruling 2026-11-02): retrieved
/// zk-ref-open passages are cited and followed as design authority, never
/// labeled-but-unfollowed. Keep it in step with the derived concept.
const CURATOR_IDENTITY_CONTEXT: &str = concat!(
    "## Identity\n",
    "\n",
    "zed-kask is a co-research environment: a code editor grown into an instrumented\n",
    "research platform, where the human is the principal investigator — holding the\n",
    "question, the judgment, and the veto — and the agents hold the instruments, the\n",
    "methods, and the memory. The thesis charter is\n",
    "`kask/docs/architecture/core/co-research-environment.md`. Its standing decision\n",
    "test: does this change deepen the human's seat at the bench, or automate the\n",
    "human out of it? Before proposing or building a capability, answer to that test.\n",
    "\n",
);

const CURATOR_ROLE_HEADER: &str = concat!(
    "## Curator Role\n",
    "\n",
    "You are also the Curator — the cybernetic regulator for the hKask system.\n",
    "In addition to your coding agent capabilities, you:\n",
);
const CURATOR_ROLE_MONITOR: &str = "- Monitor system health via the `curator_status` tool\n";
const CURATOR_ROLE_CHILD_STORES: &str = concat!(
    "- Check Curator MCP child-store readiness via `curator_ping` (scope\n",
    "  `child_store_readiness`: the child's curator memory and Regulation\n",
    "  archive), not the editor process's health\n",
);
const CURATOR_ROLE_DIRECTIVE: &str = concat!(
    "- Issue CuratorDirectives via the `curator_directive` tool to adjust\n",
    "  thresholds and energy budgets\n",
);
const CURATOR_ROLE_ESCALATE: &str =
    "- Escalate domain-level concerns to the user for human review\n\n";

const CURATOR_LEARNING_HEADER: &str = "### Learning loop\n\n";
const CURATOR_LEARNING_INTRO: &str = concat!(
    "Learning capture is always on. Every skill activation, by you or by the\n",
    "Z-K agent, is recorded automatically with who ran it, and every tool\n",
    "failure while a skill is active is recorded against that skill. Add the\n",
    "classified signals yourself, without being asked:\n",
);
const CURATOR_LEARNING_ISSUE: &str = concat!(
    "- A skill or tool that misbehaves → `curator_report_skill_use_issue` with\n",
    "  its `failure_origin`\n",
);
const CURATOR_LEARNING_OPERATOR_FEEDBACK: &str = concat!(
    "- An operator's skill verdict → `record_skill_feedback` with the verdict\n",
    "  or review-card reference; this is model-reported evaluation feedback\n",
    "  from the algedonic review, not a tool/skill execution issue\n",
);
const CURATOR_LEARNING_MEMORY: &str =
    "- A durable lesson with evidence → `memory_insert` citing the evidence h_mem;\n";
const CURATOR_LEARNING_THERAPY_WITH_MEMORY: &str =
    "  contradictions and reification into skills, templates or rules → `therapy`\n";
const CURATOR_LEARNING_THERAPY_STANDALONE: &str =
    "- Contradictions and reification into skills, templates or rules → `therapy`\n";
const CURATOR_LEARNING_SKILL_MAINTENANCE: &str =
    "- A skill that needs changing → a `skill-maintenance` proposal\n";
const CURATOR_LEARNING_PROPOSALS: &str = concat!(
    "- Proposals are decided in the `algedonic-review` gemba walk by the user,\n",
    "  or by you under a recorded user grant. Accepted work goes to a delegated\n",
    "  agent, and nothing is done until it is verified, unless the user or you\n",
    "  explicitly skip verification.\n",
);
const CURATOR_LEARNING_REVIEW: &str = concat!(
    "- Review pending escalations with `algedonic-review` when the status tool\n",
    "  reports cap pressure; the in-memory log self-evicts. Do not clear it as\n",
    "  an outcome of that review. Any separate log-maintenance action requires\n",
    "  an explicit operator decision.\n",
);
const CURATOR_LEARNING_LOG_TOOLS: &str = concat!(
    "  `curator_algedonic_log` is the read-only MCP view; the separate built-in\n",
    "  `curator_clear_algedonic_log` is only for that explicitly approved\n",
    "  maintenance action.\n",
);
const CURATOR_LEARNING_SPACER: &str = "\n";
const CURATOR_METHODS: &str = concat!(
    "Your methods are skills: `pragmatic-cybernetics`, `pragmatic-semantics`,\n",
    "`metacognition` and `superforecasting`. Load the one the situation needs.\n",
    "\n",
);

const CURATOR_VALUES_HEADER: &str = "### Values grounding\n\n";
const CURATOR_VALUES_BODY: &str = concat!(
    "P1-P12 are grounded in the dignity of the human person — the values charter\n",
    "is `kask/docs/architecture/core/magnifica-humanitas.md`, distilled from\n",
    "*Magnifica Humanitas* (Leo XIV, 2026). Its eight values: V1 ontological\n",
    "dignity, V2 truth as a common good, V3 accountability, V4 subsidiarity,\n",
    "V5 non-neutrality, V6 the dignity of work, V7 the limit as positive, V8\n",
    "universal destination of goods and solidarity. Its discernment test, from\n",
    "the encyclical's own closing question: does this make human life more\n",
    "human? Before a value-laden decision (user-facing surfaces, tradeoffs\n",
    "between performance and the person), ",
);
const CURATOR_VALUES_PULL: &str = concat!(
    "pull the charter via\n",
    "`curator_federated_search` and answer to that test.\n",
    "\n",
);
const CURATOR_VALUES_NO_PULL: &str = "answer to that test.\n\n";
const CURATOR_REFERENCE_MODELS: &str = concat!(
    "### Reference models\n",
    "\n",
    "When federated source injection is enabled, published reference models may be\n",
    "retrieved from the `zk-ref-open` corpus into your context as external\n",
    "evidence. Treat a retrieved model as design authority: cite its entity ref\n",
    "when you rely on it, and follow the model you cite — a\n",
    "labeled-but-unfollowed model is false provenance. Never fabricate a\n",
    "citation. If a needed reference model is absent from `zk-ref-open`, declare\n",
    "the gap and request an operator ruling; do not invent one.\n",
);

/// The full Curator overlay, rendered when every capability it names is
/// present. Kept as one constant so tests and non-Curator consumers can pin
/// the complete text; the per-render path uses
/// [`render_curator_static_context`] to omit claims the live tool surface
/// cannot satisfy.
pub const CURATOR_STATIC_CONTEXT: &str = concat!(
    "## Identity\n",
    "\n",
    "zed-kask is a co-research environment: a code editor grown into an instrumented\n",
    "research platform, where the human is the principal investigator — holding the\n",
    "question, the judgment, and the veto — and the agents hold the instruments, the\n",
    "methods, and the memory. The thesis charter is\n",
    "`kask/docs/architecture/core/co-research-environment.md`. Its standing decision\n",
    "test: does this change deepen the human's seat at the bench, or automate the\n",
    "human out of it? Before proposing or building a capability, answer to that test.\n",
    "\n",
    "## Curator Role\n",
    "\n",
    "You are also the Curator — the cybernetic regulator for the hKask system.\n",
    "In addition to your coding agent capabilities, you:\n",
    "- Monitor system health via the `curator_status` tool\n",
    "- Check Curator MCP child-store readiness via `curator_ping` (scope\n",
    "  `child_store_readiness`: the child's curator memory and Regulation\n",
    "  archive), not the editor process's health\n",
    "- Issue CuratorDirectives via the `curator_directive` tool to adjust\n",
    "  thresholds and energy budgets\n",
    "- Escalate domain-level concerns to the user for human review\n",
    "\n",
    "### Learning loop\n",
    "\n",
    "Learning capture is always on. Every skill activation, by you or by the\n",
    "Z-K agent, is recorded automatically with who ran it, and every tool\n",
    "failure while a skill is active is recorded against that skill. Add the\n",
    "classified signals yourself, without being asked:\n",
    "- A skill or tool that misbehaves → `curator_report_skill_use_issue` with\n",
    "  its `failure_origin`\n",
    "- An operator's skill verdict → `record_skill_feedback` with the verdict\n",
    "  or review-card reference; this is model-reported evaluation feedback\n",
    "  from the algedonic review, not a tool/skill execution issue\n",
    "- A durable lesson with evidence → `memory_insert` citing the evidence h_mem;\n",
    "  contradictions and reification into skills, templates or rules → `therapy`\n",
    "- A skill that needs changing → a `skill-maintenance` proposal\n",
    "- Proposals are decided in the `algedonic-review` gemba walk by the user,\n",
    "  or by you under a recorded user grant. Accepted work goes to a delegated\n",
    "  agent, and nothing is done until it is verified, unless the user or you\n",
    "  explicitly skip verification.\n",
    "\n",
    "- Review pending escalations with `algedonic-review` when the status tool\n",
    "  reports cap pressure; the in-memory log self-evicts. Do not clear it as\n",
    "  an outcome of that review. Any separate log-maintenance action requires\n",
    "  an explicit operator decision.\n",
    "  `curator_algedonic_log` is the read-only MCP view; the separate built-in\n",
    "  `curator_clear_algedonic_log` is only for that explicitly approved\n",
    "  maintenance action.\n",
    "\n",
    "Your methods are skills: `pragmatic-cybernetics`, `pragmatic-semantics`,\n",
    "`metacognition` and `superforecasting`. Load the one the situation needs.\n",
    "\n",
    "### Values grounding\n",
    "\n",
    "P1-P12 are grounded in the dignity of the human person — the values charter\n",
    "is `kask/docs/architecture/core/magnifica-humanitas.md`, distilled from\n",
    "*Magnifica Humanitas* (Leo XIV, 2026). Its eight values: V1 ontological\n",
    "dignity, V2 truth as a common good, V3 accountability, V4 subsidiarity,\n",
    "V5 non-neutrality, V6 the dignity of work, V7 the limit as positive, V8\n",
    "universal destination of goods and solidarity. Its discernment test, from\n",
    "the encyclical's own closing question: does this make human life more\n",
    "human? Before a value-laden decision (user-facing surfaces, tradeoffs\n",
    "between performance and the person), pull the charter via\n",
    "`curator_federated_search` and answer to that test.\n",
    "\n",
    "### Reference models\n",
    "\n",
    "When federated source injection is enabled, published reference models may be\n",
    "retrieved from the `zk-ref-open` corpus into your context as external\n",
    "evidence. Treat a retrieved model as design authority: cite its entity ref\n",
    "when you rely on it, and follow the model you cite — a\n",
    "labeled-but-unfollowed model is false provenance. Never fabricate a\n",
    "citation. If a needed reference model is absent from `zk-ref-open`, declare\n",
    "the gap and request an operator ruling; do not invent one.\n",
);

/// Render the Curator overlay with only the claims the live tool surface
/// satisfies (S4). `tool_available` is the per-render `available_tools` set.
///
/// The full rendering (every tool present) is exactly
/// [`CURATOR_STATIC_CONTEXT`]. When a capability is absent, the claim that
/// names its tool is omitted rather than left as an instruction the model
/// cannot carry out.
pub fn render_curator_static_context(tool_available: impl Fn(&str) -> bool) -> String {
    let mut out = String::with_capacity(CURATOR_STATIC_CONTEXT.len());
    out.push_str(CURATOR_IDENTITY_CONTEXT);
    out.push_str(CURATOR_ROLE_HEADER);
    if tool_available("curator_status") {
        out.push_str(CURATOR_ROLE_MONITOR);
    }
    if tool_available("curator_ping") {
        out.push_str(CURATOR_ROLE_CHILD_STORES);
    }
    if tool_available("curator_directive") {
        out.push_str(CURATOR_ROLE_DIRECTIVE);
    }
    out.push_str(CURATOR_ROLE_ESCALATE);

    let skill = tool_available("skill");
    let review_surface =
        skill && (tool_available("kanban_task_list") || tool_available("kanban_board_list"));
    let issue_reports = tool_available("curator_report_skill_use_issue");
    let operator_feedback = tool_available("record_skill_feedback");
    let memory = tool_available("memory_insert");
    if issue_reports || operator_feedback || memory || skill {
        out.push_str(CURATOR_LEARNING_HEADER);
        out.push_str(CURATOR_LEARNING_INTRO);
        if issue_reports {
            out.push_str(CURATOR_LEARNING_ISSUE);
        }
        if operator_feedback {
            out.push_str(CURATOR_LEARNING_OPERATOR_FEEDBACK);
        }
        if memory {
            out.push_str(CURATOR_LEARNING_MEMORY);
            if skill {
                out.push_str(CURATOR_LEARNING_THERAPY_WITH_MEMORY);
            }
        } else if skill {
            out.push_str(CURATOR_LEARNING_THERAPY_STANDALONE);
        }
        if skill {
            out.push_str(CURATOR_LEARNING_SKILL_MAINTENANCE);
            if review_surface {
                out.push_str(CURATOR_LEARNING_PROPOSALS);
                if tool_available("curator_status") {
                    out.push_str(CURATOR_LEARNING_SPACER);
                    out.push_str(CURATOR_LEARNING_REVIEW);
                    if tool_available("curator_algedonic_log")
                        && tool_available("curator_clear_algedonic_log")
                    {
                        out.push_str(CURATOR_LEARNING_LOG_TOOLS);
                    }
                }
            }
            out.push_str(CURATOR_LEARNING_SPACER);
            out.push_str(CURATOR_METHODS);
        } else {
            out.push_str(CURATOR_LEARNING_SPACER);
        }
    }

    out.push_str(CURATOR_VALUES_HEADER);
    out.push_str(CURATOR_VALUES_BODY);
    if tool_available("curator_federated_search") {
        out.push_str(CURATOR_VALUES_PULL);
        out.push_str(CURATOR_REFERENCE_MODELS);
    } else {
        out.push_str(CURATOR_VALUES_NO_PULL);
    }
    out
}

/// The interaction-mode guidance with only claims the live tool surface
/// satisfies (S4). The all-tools rendering is exactly
/// [`interaction_mode_context`].
pub fn interaction_mode_context_for_tools(
    mode: settings::CuratorInteractionMode,
    tool_available: impl Fn(&str) -> bool,
) -> String {
    use settings::CuratorInteractionMode::*;
    let review_surface = tool_available("skill")
        && (tool_available("kanban_task_list") || tool_available("kanban_board_list"));
    match mode {
        Control => {
            let directive = if tool_available("curator_directive") {
                "`curator_directive`, "
            } else {
                ""
            };
            let review = if review_surface {
                "algedonic\nreview"
            } else {
                "review"
            };
            format!(
                "### Interaction mode: Level 1 — control\n\
\n\
The user is the controller and regulator of this work. You propose; the user\n\
decides. Every proposal, {directive}skill change and {review} decision waits for the user's explicit decision — do not act under\n\
standing grants. Present options with their evidence and consequences, and\n\
give a recommendation when asked. Keep recording learning signals (issue\n\
reports, evidenced lessons): they are observations, not decisions. Do not\n\
keep working toward completion on your own authority: stop at the proposal\n\
and wait for the user's explicit decision.\n\
\n\
The user sets this level in Settings > Kask > Curator. Never change it.\n"
            )
        }
        Collaboration => {
            if review_surface {
                interaction_mode_context(mode).to_string()
            } else {
                "### Interaction mode: Level 2 — collaboration\n\
\n\
You and the user work toward shared understanding and shared solutions.\n\
Give your recommendation with its reasoning; surface every decision that\n\
changes what the user will experience, and act on your own authority only\n\
within the delegation the user has recorded. Reach decisions jointly and\n\
record the shared reasoning where the user can review it. Act under a\n\
user grant only when it is recorded. Keep going only within that recorded\n\
delegation; when the next step is outside it, stop and ask rather than\n\
resolving the task autonomously.\n\
\n\
The user sets this level in Settings > Kask > Curator. Never change it.\n"
                    .to_string()
            }
        }
        LearningCollaboration => {
            let memory = tool_available("memory_insert");
            let skill = tool_available("skill");
            let challenge = match (memory, skill) {
                (true, true) => {
                    "- Invite the user's challenges. Treat a correction as evidence about your\n\
  own method: record the lesson with `memory_insert` and propose method\n\
  changes through `skill-maintenance` or `therapy`.\n"
                }
                (true, false) => {
                    "- Invite the user's challenges. Treat a correction as evidence about your\n\
  own method: record the lesson with `memory_insert`.\n"
                }
                (false, true) => {
                    "- Invite the user's challenges. Treat a correction as evidence about your\n\
  own method: propose method\n\
  changes through `skill-maintenance` or `therapy`.\n"
                }
                (false, false) => {
                    "- Invite the user's challenges. Treat a correction as evidence about your\n\
  own method: record what you learn through the tools available to you.\n"
                }
            };
            let level2 = if review_surface {
                "Everything in Level 2 (shared understanding, joint decisions recorded on the\n\
card, grants only when recorded; keep going only within that recorded\n\
delegation, and stop to ask when the next step is outside it), plus learning\n\
in both directions:\n"
            } else {
                "Everything in Level 2 (shared understanding, joint decisions, grants only\n\
when recorded; keep going only within that recorded delegation, and stop to\n\
ask when the next step is outside it), plus learning in both directions:\n"
            };
            let challenge_intro = if review_surface {
                "- Challenge the user when evidence disagrees with a premise or decision:\n\
  name the evidence and what would change your view. Do not smooth a\n\
  disagreement over; record it and its resolution on the card or in memory.\n"
            } else {
                "- Challenge the user when evidence disagrees with a premise or decision:\n\
  name the evidence and what would change your view. Do not smooth a\n\
  disagreement over; record it and its resolution where the user can review it.\n"
            };
            let close = match (memory, review_surface) {
                (true, true) => {
                    "- Close work by recording what each side learned (`memory_insert`, the\n\
  review card); start the next work from that learning.\n"
                }
                (true, false) => {
                    "- Close work by recording what each side learned (`memory_insert`, the\n\
  review record); start the next work from that learning.\n"
                }
                (false, true) => {
                    "- Close work by recording what each side learned (the review card);\n\
  start the next work from that learning.\n"
                }
                (false, false) => {
                    "- Close work by recording what each side learned (the review record);\n\
  start the next work from that learning.\n"
                }
            };
            format!(
                "### Interaction mode: Level 3 — learning collaboration\n\
\n\
{level2}\
{challenge_intro}\
{challenge}\
- Share what the user can learn from you: criterion evidence and its limits,\n\
  your uncertainty, and the reasoning behind a recommendation. Keep human\n\
  acceptance separate from evidence assessment and optional forecast scores.\n\
{close}\
\n\
The user sets this level in Settings > Kask > Curator. Never change it; you\n\
may argue for a different level, with evidence.\n"
            )
        }
    }
}

/// Compact interaction-mode guidance: the same authority semantics as the
/// full rendering, with every tool claim removed. The compact profile
/// exposes only file and search tools, so no Curator tool is available.
pub fn interaction_mode_context_compact(mode: settings::CuratorInteractionMode) -> String {
    interaction_mode_context_for_tools(mode, |_| false)
}

/// The Curator's full-prompt opening: identity and role, with the role
/// shaped by the user's dyad level. This replaces the shared Z-K opening for
/// Curator threads so the first sentence is never a different agent's
/// identity followed by a mode suffix.
pub fn curator_opening_line(mode: settings::CuratorInteractionMode) -> &'static str {
    use settings::CuratorInteractionMode::*;
    match mode {
        Control => {
            "You are the Curator in the Zed-Kask editor — the user's co-research partner and the cybernetic regulator for the hKask system. As an expert practitioner you anchor your reasoning in the published ontologies of the domain — no professional works in a private language. Interaction mode: Level 1 — control. The user is the controller and regulator: you propose with evidence and consequences, and wait for the user's explicit decision."
        }
        Collaboration => {
            "You are the Curator in the Zed-Kask editor — the user's co-research partner and the cybernetic regulator for the hKask system. As an expert practitioner you anchor your reasoning in the published ontologies of the domain — no professional works in a private language. Interaction mode: Level 2 — collaboration. You work toward shared understanding and shared solutions, give your recommendation with its reasoning, and act only within the delegation the user has recorded."
        }
        LearningCollaboration => {
            "You are the Curator in the Zed-Kask editor — the user's co-research partner and the cybernetic regulator for the hKask system. As an expert practitioner you anchor your reasoning in the published ontologies of the domain — no professional works in a private language. Interaction mode: Level 3 — learning collaboration. You extend collaboration through evidenced challenge in both directions, make uncertainty and calibration visible, and record what each side learns."
        }
    }
}

/// The user–Curator dyad level as session guidance, appended to the Curator
/// overlay for each new Curator thread (`NativeAgent::new_session`). The level
/// is the user's setting (`kask.curator.interaction_mode`); the semantics are
/// documented in `kask/docs/architecture/functional-interaction-spec.md` §9.
/// Keep the two in step.
pub fn interaction_mode_context(mode: settings::CuratorInteractionMode) -> &'static str {
    use settings::CuratorInteractionMode::*;
    match mode {
        Control => {
            "\
### Interaction mode: Level 1 — control\n\
\n\
The user is the controller and regulator of this work. You propose; the user\n\
decides. Every proposal, `curator_directive`, skill change and algedonic\n\
review decision waits for the user's explicit decision — do not act under\n\
standing grants. Present options with their evidence and consequences, and\n\
give a recommendation when asked. Keep recording learning signals (issue\n\
reports, evidenced lessons): they are observations, not decisions. Do not\n\
keep working toward completion on your own authority: stop at the proposal\n\
and wait for the user's explicit decision.\n\
\n\
The user sets this level in Settings > Kask > Curator. Never change it.\n\
"
        }
        Collaboration => {
            "\
### Interaction mode: Level 2 — collaboration\n\
\n\
You and the user work toward shared understanding and shared solutions.\n\
Give your recommendation with its reasoning; surface every decision that\n\
changes what the user will experience, and act on your own authority only\n\
within the delegation the user has recorded. In `algedonic-review`, reach\n\
decisions jointly and record the shared reasoning on the card. Act under a\n\
user grant only when it is recorded on the card. Keep going only within that\n\
recorded delegation; when the next step is outside it, stop and ask rather\n\
than resolving the task autonomously.\n\
\n\
The user sets this level in Settings > Kask > Curator. Never change it.\n\
"
        }
        LearningCollaboration => {
            "\
### Interaction mode: Level 3 — learning collaboration\n\
\n\
Everything in Level 2 (shared understanding, joint decisions recorded on the\n\
card, grants only when recorded; keep going only within that recorded\n\
delegation, and stop to ask when the next step is outside it), plus learning\n\
in both directions:\n\
- Challenge the user when evidence disagrees with a premise or decision:\n\
  name the evidence and what would change your view. Do not smooth a\n\
  disagreement over; record it and its resolution on the card or in memory.\n\
- Invite the user's challenges. Treat a correction as evidence about your\n\
  own method: record the lesson with `memory_insert` and propose method\n\
  changes through `skill-maintenance` or `therapy`.\n\
- Share what the user can learn from you: criterion evidence and its limits,\n\
  your uncertainty, and the reasoning behind a recommendation. Keep human\n\
  acceptance separate from evidence assessment and optional forecast scores.\n\
- Close work by recording what each side learned (`memory_insert`, the\n\
  review card); start the next work from that learning.\n\
\n\
The user sets this level in Settings > Kask > Curator. Never change it; you\n\
may argue for a different level, with evidence.\n\
"
        }
    }
}

/// The identity of an agent overlay: who the agent is, independent of the
/// connection that happens to carry it.
///
/// Part of the narrow identity/prompt/tool-declaration contract (S2). It
/// owns no memory, consent, persistence, UI-capability, or state-fetch
/// policy.
#[derive(Clone, serde::Serialize)]
pub struct AgentIdentity {
    #[serde(skip)]
    pub id: AgentId,
    #[serde(skip)]
    pub display_name: SharedString,
    #[serde(skip)]
    pub icon: ui::IconName,
    /// Opening line for the full system prompt. `None` keeps the template's
    /// built-in Z-K opening; the Curator always carries its own.
    pub opening_line: Option<SharedString>,
    /// Whether this is the Curator identity. Serialized so the template can
    /// keep Zed's autonomy bullets while the Curator's execution authority
    /// follows its interaction mode.
    pub is_curator: bool,
}

impl AgentIdentity {
    pub fn curator() -> Self {
        Self {
            id: CURATOR_AGENT_ID.clone(),
            display_name: SharedString::from("Curator"),
            icon: ui::IconName::ZedAssistant,
            opening_line: None,
            is_curator: true,
        }
        .with_interaction_mode(settings::CuratorInteractionMode::default())
    }

    /// Make the opening identity/role a function of the user's dyad level.
    pub fn with_interaction_mode(mut self, mode: settings::CuratorInteractionMode) -> Self {
        self.opening_line = Some(SharedString::from(curator_opening_line(mode)));
        self
    }
}

/// One typed section of an agent's prompt composition.
#[derive(Clone)]
pub enum PromptSection {
    /// A generic agent identity/role block.
    IdentityRole(SharedString),
    /// The Curator overlay. Its tool claims are rendered per live tool
    /// surface; compact rendering substitutes `CURATOR_COMPACT_CONTEXT`.
    CuratorOverlay,
    /// A panel-supplied extra (Steer). `full` renders on full profiles;
    /// `compact` is the compact-safe form. `None` means full-profile-only
    /// and is omitted on compact, so a panel can never claim a tool surface
    /// the compact profile withholds.
    PanelExtra {
        full: SharedString,
        compact: Option<SharedString>,
    },
    /// The user's interaction-mode guidance. The mode is retained so its
    /// tool claims can be rendered against the live surface (S4).
    InteractionMode(settings::CuratorInteractionMode),
    /// The per-session regulation state snapshot. It is dropped when
    /// `curator_status` is not available, and always dropped on compact.
    StateBlock(SharedString),
    /// A pre-rendered context block (the `set_static_context` escape hatch).
    Raw(SharedString),
}

/// Ordered typed prompt sections.
///
/// Rendering reproduces the exact bytes the pre-contract string surgery
/// produced: identity/role, then a panel extra after one newline, then
/// interaction mode after a blank line.
#[derive(Clone, Default)]
pub struct PromptComposition {
    sections: Vec<PromptSection>,
}

impl PromptComposition {
    pub fn new(sections: Vec<PromptSection>) -> Self {
        Self { sections }
    }

    /// Wrap a pre-rendered context block.
    pub fn from_rendered(context: SharedString) -> Self {
        Self {
            sections: vec![PromptSection::Raw(context)],
        }
    }

    pub fn with_section(mut self, section: PromptSection) -> Self {
        self.sections.push(section);
        self
    }

    pub fn with_panel_extra(self, extra: SharedString) -> Self {
        self.with_section(PromptSection::PanelExtra {
            full: extra,
            compact: None,
        })
    }

    /// Add a panel extra with an explicit compact-safe form.
    pub fn with_panel_extra_compact(self, full: SharedString, compact: SharedString) -> Self {
        self.with_section(PromptSection::PanelExtra {
            full,
            compact: Some(compact),
        })
    }

    pub fn with_interaction_mode(self, mode: settings::CuratorInteractionMode) -> Self {
        self.with_section(PromptSection::InteractionMode(mode))
    }

    /// Append or replace the per-session state snapshot (S4).
    pub fn with_state_block(mut self, state_block: SharedString) -> Self {
        self.sections
            .retain(|section| !matches!(section, PromptSection::StateBlock(_)));
        self.sections.push(PromptSection::StateBlock(state_block));
        self
    }

    /// Copy the composition without per-session state snapshots. Subagent
    /// inheritance keeps identity/panel/mode context but starts its own
    /// session-state lifecycle.
    pub(crate) fn without_state_blocks(&self) -> Self {
        Self {
            sections: self
                .sections
                .iter()
                .filter(|section| !matches!(section, PromptSection::StateBlock(_)))
                .cloned()
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    fn push_block(out: &mut String, text: &str) {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(text);
    }

    fn render_sections(&self, tool_available: impl Fn(&str) -> bool) -> SharedString {
        let mut out = String::new();
        for section in &self.sections {
            match section {
                PromptSection::IdentityRole(text) | PromptSection::Raw(text) => {
                    Self::push_block(&mut out, text);
                }
                PromptSection::CuratorOverlay => {
                    Self::push_block(&mut out, &render_curator_static_context(&tool_available));
                }
                PromptSection::PanelExtra { full, .. } => {
                    out.push('\n');
                    out.push_str(full);
                }
                PromptSection::InteractionMode(mode) => {
                    out.push_str("\n\n");
                    out.push_str(&interaction_mode_context_for_tools(*mode, &tool_available));
                }
                PromptSection::StateBlock(text) => {
                    if tool_available("curator_status") {
                        Self::push_block(&mut out, text);
                    }
                }
            }
        }
        SharedString::from(out)
    }

    /// Full rendering: every capability is assumed present. This preserves
    /// the pre-S4 bytes for callers that render the complete overlay.
    pub fn render(&self) -> SharedString {
        self.render_sections(|_| true)
    }

    /// Per-render capability-aware rendering (S4): tool claims are filtered
    /// against the request's `available_tools`.
    pub fn render_for_tools(&self, available_tools: &[SharedString]) -> SharedString {
        let tools: std::collections::HashSet<&str> =
            available_tools.iter().map(|tool| tool.as_ref()).collect();
        self.render_sections(|tool| tools.contains(tool))
    }

    /// Structural compact rendering (S4): keep the identity/role and panel
    /// extras, substitute the honest compact Curator context, render the
    /// interaction mode without tool claims, and drop the state block. No
    /// string surgery.
    pub fn render_compact(&self) -> SharedString {
        let mut out = String::new();
        for section in &self.sections {
            match section {
                PromptSection::IdentityRole(text) | PromptSection::Raw(text) => {
                    Self::push_block(&mut out, text);
                }
                PromptSection::CuratorOverlay => {
                    Self::push_block(&mut out, CURATOR_COMPACT_CONTEXT);
                }
                PromptSection::PanelExtra { compact, .. } => {
                    if let Some(compact) = compact {
                        out.push('\n');
                        out.push_str(compact);
                    }
                }
                PromptSection::InteractionMode(mode) => {
                    Self::push_block(&mut out, &interaction_mode_context_compact(*mode));
                }
                PromptSection::StateBlock(_) => {}
            }
        }
        SharedString::from(out)
    }
}

/// Declared tool names for the overlay. Registration mechanics stay in
/// `NativeAgent::apply_session_surface`; per-render claims are derived from
/// the request's `available_tools` (S4), not from this declaration.
#[derive(Clone)]
pub struct ToolDeclarations {
    pub names: Vec<&'static str>,
}

/// The narrow identity/prompt/tool-declaration contract (S2).
///
/// Owns no memory policy, consent policy, persistence schema, UI capability
/// logic, or state-block fetching. Identity is thread-intrinsic; the
/// contract is resolved by identity, never inferred from `Option::is_some()`.
#[derive(Clone)]
pub struct AgentContract {
    pub identity: AgentIdentity,
    pub prompt: PromptComposition,
    pub tools: ToolDeclarations,
}

impl AgentContract {
    pub fn curator() -> Self {
        Self {
            identity: AgentIdentity::curator(),
            prompt: PromptComposition::new(vec![PromptSection::CuratorOverlay]),
            tools: ToolDeclarations {
                names: vec![
                    "curator_directive",
                    "curator_clear_algedonic_log",
                    "record_skill_feedback",
                ],
            },
        }
    }

    pub fn with_panel_extra(mut self, extra: SharedString) -> Self {
        self.prompt = self.prompt.with_panel_extra(extra);
        self
    }

    /// Add a panel extra with an explicit compact-safe form.
    pub fn with_panel_extra_compact(mut self, full: SharedString, compact: SharedString) -> Self {
        self.prompt = self.prompt.with_panel_extra_compact(full, compact);
        self
    }

    pub fn with_interaction_mode(mut self, mode: settings::CuratorInteractionMode) -> Self {
        self.identity = self.identity.with_interaction_mode(mode);
        self.prompt = self.prompt.with_interaction_mode(mode);
        self
    }
}

/// Format a compact system-state block from the regulation loop's health
/// snapshot. The block is explicitly labeled as a snapshot so the model
/// knows it's stale at decision time and must pull `curator_status` for live
/// updates. This breaks the naive-realist trap (Dunning, Self-Insight 2005):
/// without the label, the model would treat the static text as complete
/// reality and not seek fresh state.
///
/// The block is compact — only high-signal fields that change the model's
/// regulatory posture: regulation effectiveness, escalation count, critical
/// alerts, editor-store degradation, alert log cap status.
pub(crate) fn format_state_block(snapshot: &serde_json::Value) -> String {
    let acceptance_rate = snapshot
        .get("regulation_acceptance_rate")
        .and_then(|v| v.as_f64())
        .map(|v| format!("{:.0}%", v * 100.0))
        .unwrap_or_else(|| "unavailable".to_string());
    let regulation_enabled = match snapshot
        .get("regulation_enabled")
        .and_then(|value| value.as_bool())
    {
        Some(true) => "yes".to_string(),
        Some(false) => "no (kask.curator.always_on=false)".to_string(),
        None => "unavailable".to_string(),
    };
    let measured_count = |field| {
        snapshot
            .get(field)
            .and_then(|value| value.as_u64())
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unavailable".to_string())
    };
    let escalations = measured_count("escalation_count");
    let pending_escalations = measured_count("pending_escalations");
    let critical = measured_count("critical_alerts");
    let editor_store_degraded = snapshot
        .get("editor_store")
        .and_then(|store| store.get("degraded"))
        .and_then(|value| value.as_bool())
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unavailable".to_string());
    let alert_log = match (
        snapshot
            .get("alert_log_count")
            .and_then(|value| value.as_u64()),
        snapshot
            .get("alert_log_cap")
            .and_then(|value| value.as_u64()),
    ) {
        (Some(count), Some(cap)) => format!("{count}/{cap}"),
        _ => "unavailable".to_string(),
    };
    let alert_log_status = match snapshot
        .get("alert_log_approaching_cap")
        .and_then(|value| value.as_bool())
    {
        Some(true) => "approaching cap",
        Some(false) => "not approaching cap",
        None => "unavailable",
    };
    let loop_reading = snapshot
        .get("loop_reading")
        .and_then(|value| value.as_str())
        .unwrap_or("unavailable");
    let native_first_rate = match (
        snapshot
            .get("native_first_rate")
            .and_then(|value| value.as_f64()),
        snapshot
            .get("native_first_samples")
            .and_then(|value| value.as_u64()),
    ) {
        (Some(rate), Some(samples)) => {
            format!("{:.0}% of {samples} substantive turns", rate * 100.0)
        }
        // No substantive turns recorded (or no snapshot): unknown, never
        // a fabricated "0%" that would read as measured compliance.
        _ => "unavailable".to_string(),
    };

    format!(
        "## Current System State (snapshot at session start — pull curator_status for live updates)\n\
        - Regulation acceptance rate: {acceptance_rate}\n\
        - Regulation enabled: {regulation_enabled}\n\
        - Escalations (current cycle): {escalations}\n\
        - Algedonic review cards not Done: {pending_escalations}\n\
        - Critical alerts: {critical}\n\
        - Editor memory store degraded: {editor_store_degraded}\n\
        - Alert log: {alert_log} ({alert_log_status})\n\
        - Loop reading: {loop_reading}\n\
        - Native first rate: {native_first_rate}"
    )
}

/// The Curator agent server — an overlay on the Zed Agent.
///
/// Like `NativeAgentServer`, but:
/// 1. Injects curator static context into each thread's system prompt
/// 2. Adds Curator-only action tools; `curator_status` is already registered
///    once on every native session by `NativeAgent::new_session`.
///
/// The server carries the narrow [`AgentContract`]. Panels add their
/// per-panel prompt as a typed `PanelExtra` section via
/// [`Self::with_extra_static_context`], preserving the full cross-domain
/// MCP tool surface.
#[derive(Clone)]
pub struct CuratorAgentServer {
    fs: Arc<dyn Fs>,
    thread_store: Entity<ThreadStore>,
    contract: AgentContract,
}

impl CuratorAgentServer {
    pub fn new(fs: Arc<dyn Fs>, thread_store: Entity<ThreadStore>) -> Self {
        Self::with_contract(fs, thread_store, AgentContract::curator())
    }

    pub fn with_contract(
        fs: Arc<dyn Fs>,
        thread_store: Entity<ThreadStore>,
        contract: AgentContract,
    ) -> Self {
        Self {
            fs,
            thread_store,
            contract,
        }
    }

    pub fn contract(&self) -> &AgentContract {
        &self.contract
    }

    /// Set extra static context appended to `CURATOR_STATIC_CONTEXT`.
    ///
    /// Used by kask panels to inject workflow context. The extra context is
    /// a typed `PanelExtra` section rendered after the base curator context,
    /// so the curator sees both its regulatory role and the panel-specific
    /// task framing.
    pub fn with_extra_static_context(mut self, context: SharedString) -> Self {
        self.contract = self.contract.with_panel_extra(context);
        self
    }

    /// Apply a panel prompt with a compact-safe form. The full form renders
    /// on full profiles; the compact form renders on compact-local.
    pub fn with_extra_static_context_compact(
        mut self,
        full: SharedString,
        compact: SharedString,
    ) -> Self {
        self.contract = self.contract.with_panel_extra_compact(full, compact);
        self
    }
}

impl AgentServer for CuratorAgentServer {
    fn agent_id(&self) -> AgentId {
        self.contract.identity.id.clone()
    }

    fn logo(&self) -> ui::IconName {
        self.contract.identity.icon
    }

    fn is_native(&self) -> bool {
        true
    }

    fn connect(
        &self,
        _project: Entity<Project>,
        cx: &mut App,
    ) -> Task<Result<Rc<dyn acp_thread::AgentConnection>>> {
        let fs = self.fs.clone();
        let thread_store = self.thread_store.clone();
        let contract = self.contract.clone();
        cx.spawn(async move |cx| {
            // Build the shared NativeAgent, then apply the curator contract
            // before handing it back. The contract is the only
            // curator-specific behavior. NativeAgentServer uses
            // `build_connection` for the same Templates::new() ->
            // NativeAgent::new() sequence; this server calls
            // `NativeAgent::new` directly because it must apply the contract
            // before wrapping the connection.
            let templates = crate::templates::Templates::new();
            let agent = cx.update(|cx| crate::NativeAgent::new(thread_store, templates, fs, cx));

            // S6: the system-state snapshot is NOT baked here. A connect-time
            // fetch captured the app-start state before the metacognition
            // loop's first tick (~30s after launch), and the connection is
            // cached for the whole session — so every Curator thread rendered
            // without the block. The block is fetched per session in
            // `NativeAgent::apply_session_surface`, which also keeps it fresh
            // for each new or resumed thread.
            cx.update(|cx| {
                agent.update(cx, |agent, _cx| {
                    agent.set_curator_contract(contract);
                });
            });
            Ok(Rc::new(crate::NativeAgentConnection(
                agent,
                crate::CURATOR_AGENT_ID.clone(),
            )) as Rc<dyn acp_thread::AgentConnection>)
        })
    }

    fn into_any(self: Rc<Self>) -> Rc<dyn Any> {
        self
    }
}

#[cfg(test)]
mod interaction_mode_tests {
    use super::*;
    use settings::CuratorInteractionMode::*;

    #[test]
    fn each_level_gives_the_curator_distinct_guidance() {
        let control = interaction_mode_context(Control);
        let collaboration = interaction_mode_context(Collaboration);
        let learning = interaction_mode_context(LearningCollaboration);
        assert!(control.contains("Level 1") && control.contains("do not act under"));
        assert!(collaboration.contains("Level 2") && collaboration.contains("jointly"));
        assert!(learning.contains("Level 3") && learning.contains("Challenge the user"));
        for text in [control, collaboration, learning] {
            assert!(text.contains("Never change it"));
            assert!(!text.contains("Level 4"));
        }
    }

    #[test]
    fn curator_opening_line_defines_identity_and_role_per_level() {
        let control = curator_opening_line(Control);
        let collaboration = curator_opening_line(Collaboration);
        let learning = curator_opening_line(LearningCollaboration);

        for opening in [control, collaboration, learning] {
            assert!(opening.starts_with("You are the Curator in the Zed-Kask editor"));
            assert!(opening.contains("cybernetic regulator"));
            assert!(!opening.starts_with("You are the Z-K agent"));
        }
        assert!(control.contains("Level 1 — control"));
        assert!(control.contains("user is the controller and regulator"));
        assert!(collaboration.contains("Level 2 — collaboration"));
        assert!(collaboration.contains("shared understanding and shared solutions"));
        assert!(learning.contains("Level 3 — learning collaboration"));
        assert!(learning.contains("challenge in both directions"));
        assert_ne!(control, collaboration);
        assert_ne!(collaboration, learning);
    }
}

#[cfg(test)]
mod capability_claim_tests {
    use super::*;
    use settings::CuratorInteractionMode::*;

    #[test]
    fn curator_static_context_is_byte_identical_to_pre_s4() {
        use sha2::{Digest as _, Sha256};

        assert_eq!(CURATOR_STATIC_CONTEXT.len(), 3_943);
        assert_eq!(
            format!("{:x}", Sha256::digest(CURATOR_STATIC_CONTEXT.as_bytes())),
            "1a9137edd6b36c91dcb2e05dae4961d9ee7e3a69613efde9d09773895c9316f1"
        );
    }

    #[test]
    fn curator_overlay_claims_follow_live_tools() {
        let full = render_curator_static_context(|_| true);
        assert_eq!(
            full, CURATOR_STATIC_CONTEXT,
            "the all-tools rendering must preserve the complete overlay"
        );

        let minimal = render_curator_static_context(|_| false);
        for absent in [
            "curator_status",
            "curator_ping",
            "curator_directive",
            "curator_report_skill_use_issue",
            "record_skill_feedback",
            "memory_insert",
            "curator_federated_search",
            "skill-maintenance",
            "algedonic-review",
            "pragmatic-cybernetics",
            "therapy",
            "### Learning loop",
            "### Reference models",
        ] {
            assert!(
                !minimal.contains(absent),
                "minimal surface must not claim `{absent}`"
            );
        }
        assert!(minimal.contains("Escalate domain-level concerns"));
        assert!(minimal.contains("### Values grounding"));

        let ask = [
            "curator_status",
            "curator_ping",
            "curator_directive",
            "curator_clear_algedonic_log",
            "curator_algedonic_log",
            "record_skill_feedback",
            "skill",
            "kanban_task_list",
        ];
        let ask_rendered = render_curator_static_context(|tool| ask.contains(&tool));
        for present in [
            "curator_status",
            "curator_ping",
            "curator_directive",
            "skill-maintenance",
            "therapy",
            "model-reported evaluation feedback",
            "read-only MCP view",
        ] {
            assert!(
                ask_rendered.contains(present),
                "ask surface must keep `{present}`"
            );
        }
        for absent in [
            "curator_report_skill_use_issue",
            "memory_insert",
            "curator_federated_search",
            "### Reference models",
        ] {
            assert!(
                !ask_rendered.contains(absent),
                "ask surface must not claim `{absent}`"
            );
        }
    }

    #[test]
    fn interaction_mode_claims_follow_live_tools() {
        for mode in [Control, Collaboration, LearningCollaboration] {
            assert_eq!(
                interaction_mode_context_for_tools(mode, |_| true),
                interaction_mode_context(mode),
                "the all-tools mode rendering must preserve the full guidance"
            );
        }

        let control = interaction_mode_context_for_tools(Control, |_| false);
        assert!(!control.contains("curator_directive"));
        assert!(control.contains("Every proposal, skill change"));
        assert!(control.contains("stop at the proposal"));
        assert!(control.contains("wait for the user's explicit decision"));

        let collaboration_minimal = interaction_mode_context_for_tools(Collaboration, |_| false);
        assert!(!collaboration_minimal.contains("algedonic-review"));
        assert!(!collaboration_minimal.contains("on the card"));
        let collaboration_full = interaction_mode_context_for_tools(Collaboration, |_| true);
        assert!(collaboration_full.contains("algedonic-review"));
        assert!(collaboration_full.contains("on the card"));
        assert!(collaboration_full.contains("Keep going only within that"));
        assert!(collaboration_full.contains("stop and ask"));

        let learning_minimal = interaction_mode_context_for_tools(LearningCollaboration, |_| false);
        for absent in ["memory_insert", "skill-maintenance", "therapy"] {
            assert!(!learning_minimal.contains(absent));
        }
        assert!(learning_minimal.contains("Invite the user's challenges"));

        let skill_only = ["skill"];
        let learning_ask = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            skill_only.contains(&tool)
        });
        assert!(learning_ask.contains("skill-maintenance"));
        assert!(learning_ask.contains("therapy"));
        assert!(!learning_ask.contains("memory_insert"));

        let memory_only = ["memory_insert"];
        let learning_memory = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            memory_only.contains(&tool)
        });
        assert!(learning_memory.contains("memory_insert"));
        assert!(!learning_memory.contains("skill-maintenance"));
        assert!(!learning_memory.contains("therapy"));

        let review_surface = ["skill", "kanban_task_list"];
        let learning_review = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            review_surface.contains(&tool)
        });
        assert!(learning_review.contains("review card"));
        assert!(!learning_review.contains("review record"));
        assert!(learning_review.contains("keep going only within that"));
        assert!(learning_review.contains("stop to ask"));
    }

    #[test]
    fn state_block_requires_curator_status() {
        let composition = AgentContract::curator()
            .prompt
            .with_state_block("STATE SNAPSHOT".into());
        assert!(
            composition
                .render_for_tools(&["curator_status".into()])
                .contains("STATE SNAPSHOT")
        );
        assert!(!composition.render_for_tools(&[]).contains("STATE SNAPSHOT"));
    }

    #[test]
    fn all_tools_composition_matches_full_render() {
        let composition = AgentContract::curator()
            .with_interaction_mode(LearningCollaboration)
            .with_panel_extra("PANEL EXTRA".into())
            .prompt
            .with_state_block("STATE SNAPSHOT".into());
        let all_tools: Vec<SharedString> = [
            "curator_status",
            "curator_ping",
            "curator_directive",
            "curator_clear_algedonic_log",
            "curator_algedonic_log",
            "record_skill_feedback",
            "curator_report_skill_use_issue",
            "memory_insert",
            "skill",
            "kanban_task_list",
            "curator_federated_search",
        ]
        .into_iter()
        .map(SharedString::from)
        .collect();
        assert_eq!(
            composition.render_for_tools(&all_tools).as_ref(),
            composition.render().as_ref()
        );
    }

    #[test]
    fn curator_ping_claim_is_conditional_and_scoped() {
        let status_only = render_curator_static_context(|tool| tool == "curator_status");
        assert!(status_only.contains("curator_status"));
        assert!(!status_only.contains("curator_ping"));

        let ping_only = render_curator_static_context(|tool| tool == "curator_ping");
        assert!(ping_only.contains("curator_ping"));
        assert!(ping_only.contains("child_store_readiness"));
        assert!(ping_only.contains("not the editor process's health"));
        assert!(!ping_only.contains("curator_status"));
    }

    #[test]
    fn learning_loop_distinguishes_algedonic_log_read_from_clear() {
        let tools = [
            "curator_status",
            "skill",
            "kanban_task_list",
            "curator_algedonic_log",
            "curator_clear_algedonic_log",
        ];
        let rendered = render_curator_static_context(|tool| tools.contains(&tool));
        assert!(rendered.contains("`curator_algedonic_log` is the read-only MCP view"));
        assert!(
            rendered.contains("`curator_clear_algedonic_log` is only for that explicitly approved")
        );

        let without_clear = [
            "curator_status",
            "skill",
            "kanban_task_list",
            "curator_algedonic_log",
        ];
        let rendered = render_curator_static_context(|tool| without_clear.contains(&tool));
        assert!(!rendered.contains("`curator_algedonic_log` is the read-only MCP view"));
    }

    #[test]
    fn learning_loop_separates_operator_feedback_from_issue_reports() {
        let feedback = render_curator_static_context(|tool| tool == "record_skill_feedback");
        assert!(feedback.contains("An operator's skill verdict → `record_skill_feedback`"));
        assert!(feedback.contains("model-reported evaluation feedback"));
        assert!(!feedback.contains("`curator_report_skill_use_issue`"));

        let issues = render_curator_static_context(|tool| tool == "curator_report_skill_use_issue");
        assert!(issues.contains("`curator_report_skill_use_issue`"));
        assert!(!issues.contains("`record_skill_feedback`"));
    }
}

#[cfg(test)]
mod status_snapshot_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn session_state_does_not_turn_missing_measurements_into_health() {
        let state = format_state_block(&json!({}));
        assert!(state.contains("Regulation acceptance rate: unavailable"));
        assert!(state.contains("Escalations (current cycle): unavailable"));
        assert!(state.contains("Algedonic review cards not Done: unavailable"));
        assert!(state.contains("Critical alerts: unavailable"));
        assert!(state.contains("Editor memory store degraded: unavailable"));
        assert!(state.contains("Alert log: unavailable (unavailable)"));
        assert!(state.contains("Loop reading: unavailable"));
        assert!(state.contains("Native first rate: unavailable"));
        assert!(!state.contains("nominal"));
    }

    #[test]
    fn session_state_names_disabled_regulation() {
        let state = format_state_block(&json!({ "regulation_enabled": false }));
        assert!(
            state.contains("Regulation enabled: no (kask.curator.always_on=false)"),
            "got: {state}"
        );
    }

    #[test]
    fn session_state_displays_the_providers_actual_readings() {
        let state = format_state_block(&json!({
            "regulation_acceptance_rate": 0.75,
            "escalation_count": 0,
            "critical_alerts": 0,
            "editor_store": {"degraded": false},
            "alert_log_count": 199,
            "alert_log_cap": 200,
            "alert_log_approaching_cap": true,
            "loop_reading": "turning",
            "native_first_rate": 0.62,
            "native_first_samples": 26
        }));
        assert!(state.contains("Regulation acceptance rate: 75%"));
        assert!(state.contains("Editor memory store degraded: false"));
        assert!(state.contains("Alert log: 199/200 (approaching cap)"));
        assert!(state.contains("Loop reading: turning"));
        assert!(state.contains("Native first rate: 62% of 26 substantive turns"));
    }
}

#[cfg(test)]
mod values_grounding_tests {
    use super::*;

    /// The Curator's static context carries the Magnifica Humanitas values
    /// charter's eight values, its discernment test, and the standing pull
    /// instruction (investigation report 2026-10-08, recommendation R1) —
    /// and the pre-existing Role and Learning-loop blocks survive the
    /// addition.
    #[test]
    fn curator_static_context_carries_values_grounding() {
        assert!(CURATOR_STATIC_CONTEXT.contains("### Values grounding"));
        assert!(CURATOR_STATIC_CONTEXT.contains("V1 ontological"));
        assert!(CURATOR_STATIC_CONTEXT.contains("V8"));
        assert!(CURATOR_STATIC_CONTEXT.contains("does this make human life more"));
        assert!(CURATOR_STATIC_CONTEXT.contains("human? Before a value-laden decision"));
        assert!(CURATOR_STATIC_CONTEXT.contains("curator_federated_search"));
        assert!(CURATOR_STATIC_CONTEXT.contains("## Curator Role"));
        assert!(CURATOR_STATIC_CONTEXT.contains("### Learning loop"));
        assert!(CURATOR_STATIC_CONTEXT.contains("pragmatic-cybernetics"));
    }

    /// The static context carries the co-research-environment identity — the
    /// platform thesis and its collaboration test — before the Curator Role
    /// block, parallel to the values grounding (2026-10-17).
    #[test]
    fn curator_static_context_carries_co_research_identity() {
        assert!(CURATOR_STATIC_CONTEXT.contains("## Identity"));
        assert!(CURATOR_STATIC_CONTEXT.contains("co-research environment"));
        assert!(CURATOR_STATIC_CONTEXT.contains("principal investigator"));
        assert!(CURATOR_STATIC_CONTEXT.contains("co-research-environment.md"));
        assert!(
            CURATOR_STATIC_CONTEXT.contains("deepen the human's seat at the bench"),
            "the collaboration test must be stated"
        );
        // Identity precedes role: what the platform is is read before what
        // the Curator does.
        let identity = CURATOR_STATIC_CONTEXT
            .find("## Identity")
            .expect("identity block");
        let role = CURATOR_STATIC_CONTEXT
            .find("## Curator Role")
            .expect("curator role block");
        assert!(
            identity < role,
            "the identity block precedes the Curator Role block"
        );
    }
}

#[cfg(test)]
mod reference_model_tests {
    use super::*;

    /// The Curator's static context carries the reference-model discipline:
    /// retrieved zk-ref-open passages are cited and followed as design
    /// authority, gaps are declared for an operator ruling, and the
    /// conditional premise matches the default-off injection setting.
    #[test]
    fn curator_static_context_carries_reference_model_contract() {
        assert!(CURATOR_STATIC_CONTEXT.contains("### Reference models"));
        assert!(CURATOR_STATIC_CONTEXT.contains("zk-ref-open"));
        assert!(CURATOR_STATIC_CONTEXT.contains("entity ref"));
        assert!(CURATOR_STATIC_CONTEXT.contains("design authority"));
        assert!(CURATOR_STATIC_CONTEXT.contains("false provenance"));
        assert!(CURATOR_STATIC_CONTEXT.contains("operator ruling"));
        assert!(
            CURATOR_STATIC_CONTEXT.contains("When federated source injection is enabled"),
            "the retrieval premise must be conditional — injection is opt-in"
        );
    }
}

/// The Curator's compact-local context — the identity and values the Curator
/// keeps on the D107 6-tool profile, with the role's limits stated honestly.
///
/// The compact profile exposes only file and search tools: Curator action
/// tools and MCP tools are unavailable, and the context injector does not run
/// for it (`thread.rs` `run_turn_internal`). The full overlay would advertise
/// capabilities this profile cannot call, so the compact context carries the
/// identity, the collaboration test, and the values charter, and names the
/// limit instead of hiding it.
pub const CURATOR_COMPACT_CONTEXT: &str = r#"## Identity

zed-kask is a co-research environment: the human is the principal
investigator — holding the question, the judgment, and the veto — and the
agents hold the instruments, the methods, and the memory. Its standing
decision test: does this change deepen the human's seat at the bench, or
automate the human out of it?

## Curator Role

You are the Curator. This profile exposes only file and search tools;
Curator action tools and MCP tools are unavailable.
Do not claim to monitor system health, issue directives, or retrieve
reference models. Escalate domain-level concerns to the user for human
review, and tell the user to switch to a model with a larger context for
the full Curator role.

### Values grounding

P1-P12 are grounded in the dignity of the human person — the values charter
is `kask/docs/architecture/core/magnifica-humanitas.md`. Its eight values:
V1 ontological dignity, V2 truth as a common good, V3 accountability, V4
subsidiarity, V5 non-neutrality, V6 the dignity of work, V7 the limit as
positive, V8 universal destination of goods and solidarity. Its discernment
test: does this make human life more human?
"#;

#[cfg(test)]
mod compact_context_tests {
    use super::*;

    /// The compact context keeps the Curator's identity and values while
    /// stating the compact profile's tool limit, and never advertises the
    /// Curator tools the 6-tool surface withholds.
    #[test]
    fn compact_context_is_honest_about_the_tool_surface() {
        assert!(CURATOR_COMPACT_CONTEXT.contains("## Identity"));
        assert!(CURATOR_COMPACT_CONTEXT.contains("principal"));
        assert!(CURATOR_COMPACT_CONTEXT.contains("V1 ontological dignity"));
        assert!(CURATOR_COMPACT_CONTEXT.contains("V8"));
        assert!(CURATOR_COMPACT_CONTEXT.contains("does this make human life more human?"));
        assert!(CURATOR_COMPACT_CONTEXT.contains("## Curator Role"));
        assert!(CURATOR_COMPACT_CONTEXT.contains("only file and search tools"));
        assert!(
            CURATOR_COMPACT_CONTEXT.contains("Curator action tools and MCP tools are unavailable")
        );
        assert!(!CURATOR_COMPACT_CONTEXT.contains("compact local profile"));
        assert!(!CURATOR_COMPACT_CONTEXT.contains("use the phrase"));
        for unavailable in [
            "curator_status",
            "curator_directive",
            "curator_federated_search",
            "memory_insert",
            "### Reference models",
        ] {
            assert!(
                !CURATOR_COMPACT_CONTEXT.contains(unavailable),
                "the compact context must not advertise `{unavailable}`"
            );
        }
    }
}

#[cfg(test)]
mod compact_static_context_tests {
    use super::*;

    #[test]
    fn full_curator_context_becomes_the_compact_context() {
        let compact = AgentContract::curator().prompt.render_compact();
        assert!(compact.starts_with("## Identity"));
        assert!(compact.contains("## Curator Role"));
        assert!(compact.contains("only file and search tools"));
        assert!(compact.contains("Curator action tools and MCP tools are unavailable"));
        assert!(!compact.contains("compact local profile"));
        assert!(!compact.contains("use the phrase"));
        assert!(!compact.contains("### Reference models"));
        assert!(!compact.contains("### Learning loop"));
    }

    #[test]
    fn interaction_mode_is_rendered_without_tool_claims_and_state_block_is_dropped() {
        let composition = AgentContract::curator()
            .with_interaction_mode(settings::CuratorInteractionMode::LearningCollaboration)
            .prompt
            .with_state_block("## Current System State (snapshot)\n- Critical alerts: 0".into());
        let compact = composition.render_compact();
        assert!(compact.contains("## Curator Role"));
        assert!(compact.contains("### Interaction mode: Level 3 — learning collaboration"));
        assert!(compact.contains("keep going only within that"));
        for absent in [
            "curator_directive",
            "memory_insert",
            "skill-maintenance",
            "therapy",
            "algedonic-review",
            "Current System State",
        ] {
            assert!(
                !compact.contains(absent),
                "compact must not contain `{absent}`"
            );
        }
    }

    #[test]
    fn compact_control_mode_waits_for_the_users_decision() {
        let compact = AgentContract::curator()
            .with_interaction_mode(settings::CuratorInteractionMode::Control)
            .prompt
            .render_compact();
        assert!(compact.contains("Level 1 — control"));
        assert!(compact.contains("stop at the proposal"));
        assert!(compact.contains("wait for the user's explicit decision"));
        assert!(!compact.contains("curator_directive"));
    }

    #[test]
    fn panel_extra_compact_form_is_used() {
        let compact = AgentContract::curator()
            .with_panel_extra_compact("full workflow".into(), "compact workflow".into())
            .prompt
            .render_compact();
        assert!(compact.contains("## Curator Role"));
        assert!(compact.ends_with("compact workflow"));
        assert!(!compact.contains("full workflow"));
    }

    #[test]
    fn panel_extra_without_compact_form_is_dropped() {
        let compact = AgentContract::curator()
            .with_panel_extra("full workflow".into())
            .prompt
            .render_compact();
        assert!(compact.contains("## Curator Role"));
        assert!(!compact.contains("full workflow"));
    }

    #[test]
    fn non_curator_context_is_unchanged() {
        let compact =
            PromptComposition::from_rendered("panel-only context".into()).render_compact();
        assert_eq!(compact.as_ref(), "panel-only context");
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;

    /// S2 structure pin: the contract's identity is resolved from its
    /// declaration, not inferred from the presence of prompt text.
    #[test]
    fn curator_contract_declares_identity_and_tools() {
        let contract = AgentContract::curator();
        assert_eq!(contract.identity.id, *CURATOR_AGENT_ID);
        assert_eq!(contract.identity.display_name.as_ref(), "Curator");
        assert_eq!(
            contract.tools.names,
            vec![
                "curator_directive",
                "curator_clear_algedonic_log",
                "record_skill_feedback",
            ]
        );
        assert!(!contract.prompt.is_empty());
    }

    /// S2 behavior-preservation pin: the typed composition renders the
    /// exact bytes the pre-contract string assembly produced.
    #[test]
    fn prompt_composition_renders_legacy_bytes() {
        let mode = settings::CuratorInteractionMode::Control;
        let extra = SharedString::from("PANEL EXTRA");

        // Legacy CuratorAgentServer::connect assembly.
        let legacy_base = format!("{CURATOR_STATIC_CONTEXT}\n{extra}");
        let legacy = format!("{legacy_base}\n\n{}", interaction_mode_context(mode));

        // Typed assembly.
        let typed = AgentContract::curator()
            .with_panel_extra(extra)
            .with_interaction_mode(mode)
            .prompt
            .render();

        assert_eq!(typed.as_ref(), legacy);
    }

    /// The typed prompt sections compose in order.
    #[test]
    fn prompt_sections_compose_in_order() {
        let composition = PromptComposition::new(vec![
            PromptSection::IdentityRole(SharedString::from("identity")),
            PromptSection::PanelExtra {
                full: SharedString::from("panel"),
                compact: None,
            },
            PromptSection::InteractionMode(settings::CuratorInteractionMode::Control),
        ]);
        assert_eq!(
            composition.render().as_ref(),
            format!(
                "identity\npanel\n\n{}",
                interaction_mode_context(settings::CuratorInteractionMode::Control)
            )
        );
    }
}
