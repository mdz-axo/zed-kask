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
    "Mechanical capture covers found-and-attempted skill outcomes and eligible\n",
    "active-skill tool failures, not every request error. Unwired recorders log at\n",
    "debug; persistence failures log warnings. Add the classified signals yourself,\n",
    "without being asked:\n",
);
const CURATOR_LEARNING_ISSUE: &str = concat!(
    "- A skill or tool that misbehaves → `curator_report_skill_use_issue` with\n",
    "  its `failure_origin`\n",
);
const CURATOR_LEARNING_OPERATOR_FEEDBACK: &str = concat!(
    "- An operator's skill verdict → `record_skill_feedback` with the verdict\n",
    "  or review-card reference; this is model-reported evaluation feedback\n",
    "  from the gemba walk, not a tool/skill execution issue\n",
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
    "- Proposals are decided in the `gemba-walk` gemba walk by the user,\n",
    "  or by you under a recorded user grant. Accepted work goes to a delegated\n",
    "  agent. Done requires the actual observation; a Curator verification requires\n",
    "  a grant recorded on the card with its scope. If verification is explicitly\n",
    "  skipped under an authorized grant, record who skipped and why without\n",
    "  pretending that an unverified change is verified.\n",
);
const CURATOR_LEARNING_SKILL_MAINTENANCE_FALLBACK: &str = concat!(
    "- A skill that needs changing → suggest `skill-maintenance` or `therapy` to the user;\n",
    "  file a proposal only when the required board operations are available\n",
);
const CURATOR_LEARNING_PROPOSALS_FALLBACK: &str = concat!(
    "- Proposals and acceptance remain with the user, or with you under a recorded grant.\n",
    "  Record the proposal, evidence, and verification status where the user can review them.\n",
    "  Never present an unverified change as verified.\n",
);
const CURATOR_LEARNING_REVIEW: &str = concat!(
    "- Review pending escalations with `gemba-walk` when the status tool\n",
    "  reports cap pressure; follow that skill's operation and authority checks.\n",
    "  Do not clear the log as an outcome of review. Any separate log-maintenance\n",
    "  action requires an explicit operator decision.\n",
);
const CURATOR_LEARNING_REVIEW_FALLBACK: &str =
    "- Escalate cap-pressure concerns to the user; do not clear the log as an outcome of review.\n";
const CURATOR_LEARNING_LOG_READ: &str = "  `curator_algedonic_log` is the read-only MCP view.\n";
const CURATOR_LEARNING_LOG_CLEAR: &str = concat!(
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
pub const CURATOR_STATIC_CONTEXT: &str = const_format::concatcp!(
    CURATOR_IDENTITY_CONTEXT,
    CURATOR_ROLE_HEADER,
    CURATOR_ROLE_MONITOR,
    CURATOR_ROLE_CHILD_STORES,
    CURATOR_ROLE_DIRECTIVE,
    CURATOR_ROLE_ESCALATE,
    CURATOR_LEARNING_HEADER,
    CURATOR_LEARNING_INTRO,
    CURATOR_LEARNING_ISSUE,
    CURATOR_LEARNING_OPERATOR_FEEDBACK,
    CURATOR_LEARNING_MEMORY,
    CURATOR_LEARNING_THERAPY_WITH_MEMORY,
    CURATOR_LEARNING_SKILL_MAINTENANCE,
    CURATOR_LEARNING_PROPOSALS,
    CURATOR_LEARNING_SPACER,
    CURATOR_LEARNING_REVIEW,
    CURATOR_LEARNING_LOG_READ,
    CURATOR_LEARNING_LOG_CLEAR,
    CURATOR_LEARNING_SPACER,
    CURATOR_METHODS,
    CURATOR_VALUES_HEADER,
    CURATOR_VALUES_BODY,
    CURATOR_VALUES_PULL,
    CURATOR_REFERENCE_MODELS,
);

#[derive(Clone, Copy)]
struct ReviewCapabilities {
    skill: bool,
    card_read: bool,
    card_comment: bool,
    proposal_create: bool,
    native_delegate: bool,
    card_verify: bool,
}

impl ReviewCapabilities {
    fn new(tool_available: &impl Fn(&str) -> bool) -> Self {
        let skill = tool_available("skill");
        let board_read = tool_available("kanban_board_list");
        let card_read = board_read && tool_available("kanban_task_list");
        Self {
            skill,
            card_read,
            card_comment: card_read && tool_available("kanban_task_comment"),
            proposal_create: skill && board_read && tool_available("kanban_task_create"),
            native_delegate: tool_available("spawn_agent"),
            card_verify: card_read && tool_available("kanban_task_verify"),
        }
    }

    fn review_read(&self) -> bool {
        self.skill && self.card_read
    }

    fn card_write(&self) -> bool {
        self.review_read() && self.card_comment
    }

    fn full_write(&self) -> bool {
        self.review_read() && self.card_comment && self.card_verify && self.native_delegate
    }
}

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

    let review = ReviewCapabilities::new(&tool_available);
    let skill = review.skill;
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
            if review.proposal_create {
                out.push_str(CURATOR_LEARNING_SKILL_MAINTENANCE);
            } else {
                out.push_str(CURATOR_LEARNING_SKILL_MAINTENANCE_FALLBACK);
            }
            if review.full_write() {
                out.push_str(CURATOR_LEARNING_PROPOSALS);
            } else {
                out.push_str(CURATOR_LEARNING_PROPOSALS_FALLBACK);
            }
            if tool_available("curator_status") {
                out.push_str(CURATOR_LEARNING_SPACER);
                if review.review_read() {
                    out.push_str(CURATOR_LEARNING_REVIEW);
                } else {
                    out.push_str(CURATOR_LEARNING_REVIEW_FALLBACK);
                }
                if tool_available("curator_algedonic_log") {
                    out.push_str(CURATOR_LEARNING_LOG_READ);
                }
                if tool_available("curator_clear_algedonic_log") {
                    out.push_str(CURATOR_LEARNING_LOG_CLEAR);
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

fn control_context_for_capabilities(
    directive: bool,
    review_read: bool,
    issue_reports: bool,
    evidenced_lessons: bool,
) -> String {
    let directive_clause = if directive {
        ", `curator_directive`"
    } else {
        ""
    };
    let review_clause = if review_read {
        "algedonic\nreview"
    } else {
        "review"
    };
    let learning = match (issue_reports, evidenced_lessons) {
        (true, true) => {
            "Keep recording learning signals (issue\nreports, evidenced lessons): they are observations, not decisions.\n"
        }
        (true, false) => {
            "Keep recording learning signals (issue reports): they are observations, not decisions.\n"
        }
        (false, true) => {
            "Keep recording learning signals (evidenced lessons): they are observations, not decisions.\n"
        }
        (false, false) => {
            "Record learning signals where the user can review them: they are observations, not decisions.\n"
        }
    };
    format!(
        "### Interaction mode: Level 1 — control\n\n\
The user is the controller and regulator of this work. You propose; the user\n\
decides. Every proposal{directive_clause}, skill change and {review_clause} decision waits for the user's explicit decision — do not act under\n\
standing grants. Present options with their evidence and consequences, and\n\
give a recommendation when asked. {learning}\
Do not\n\
keep working toward completion on your own authority: stop at the proposal\n\
and wait for the user's explicit decision.\n\
\n\
The user sets this level in Settings > Kask > Curator. Never change it.\n"
    )
}

/// The interaction-mode guidance with only claims the live tool surface
/// satisfies (S4). The all-tools rendering is exactly
/// [`interaction_mode_context`].
pub fn interaction_mode_context_for_tools(
    mode: settings::CuratorInteractionMode,
    tool_available: impl Fn(&str) -> bool,
) -> String {
    use settings::CuratorInteractionMode::*;
    let review = ReviewCapabilities::new(&tool_available);
    let review_read = review.review_read();
    let card_write = review.card_write();
    match mode {
        Control => {
            let directive = tool_available("curator_directive");
            let issue_reports = tool_available("curator_report_skill_use_issue");
            let evidenced_lessons = tool_available("memory_insert");
            if directive && review_read && issue_reports && evidenced_lessons {
                interaction_mode_context(Control).to_string()
            } else {
                control_context_for_capabilities(
                    directive,
                    review_read,
                    issue_reports,
                    evidenced_lessons,
                )
            }
        }
        Collaboration => {
            if card_write {
                interaction_mode_context(mode).to_string()
            } else {
                LEVEL2_REPLY_CONTEXT.to_string()
            }
        }
        LearningCollaboration => {
            let memory = tool_available("memory_insert");
            let skill = review.skill;
            let challenge = if memory {
                if review.proposal_create {
                    LEVEL3_INVITE_MEMORY_PROPOSAL
                } else if skill {
                    LEVEL3_INVITE_MEMORY_SKILL_FALLBACK
                } else {
                    LEVEL3_INVITE_MEMORY_REPLY
                }
            } else if review.proposal_create {
                if card_write {
                    LEVEL3_INVITE_PROPOSAL_CARD
                } else {
                    LEVEL3_INVITE_PROPOSAL
                }
            } else if skill {
                LEVEL3_INVITE_SKILL_FALLBACK
            } else {
                LEVEL3_INVITE_REPLY
            };
            let level2 = if card_write {
                LEVEL3_CARD_LEARNING_CONTRACT
            } else {
                LEVEL3_REPLY_LEARNING_CONTRACT
            };
            let challenge_intro = match (memory, card_write) {
                (true, true) => LEVEL3_CHALLENGE_MEMORY_CARD,
                (true, false) => LEVEL3_CHALLENGE_MEMORY,
                (false, true) => LEVEL3_CHALLENGE_CARD,
                (false, false) => LEVEL3_CHALLENGE_REPLY,
            };
            let close = match (memory, card_write) {
                (true, true) => LEVEL3_CLOSE_MEMORY_CARD,
                (true, false) => LEVEL3_CLOSE_MEMORY,
                (false, true) => LEVEL3_CLOSE_CARD,
                (false, false) => LEVEL3_CLOSE_REPLY,
            };
            format!(
                "{header}{level2}{challenge_intro}{challenge}{share}{close}{footer}",
                header = LEVEL3_CONTEXT_HEADER,
                share = LEVEL3_SHARE,
                footer = LEVEL3_CONTEXT_FOOTER,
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
const CURATOR_OPENING_IDENTITY: &str = "You are the Curator in the Zed-Kask editor — the user's co-research partner and the cybernetic regulator for the hKask system. As an expert practitioner you anchor your reasoning in the published ontologies of the domain — no professional works in a private language. ";

pub fn curator_opening_line(mode: settings::CuratorInteractionMode) -> &'static str {
    use settings::CuratorInteractionMode::*;
    match mode {
        Control => const_format::concatcp!(
            CURATOR_OPENING_IDENTITY,
            "Interaction mode: Level 1 — control. The user is the controller and regulator: you propose with evidence and consequences, and wait for the user's explicit decision."
        ),
        Collaboration => const_format::concatcp!(
            CURATOR_OPENING_IDENTITY,
            "Interaction mode: Level 2 — collaboration. You work toward shared understanding and shared solutions, give your recommendation with its reasoning, and act only within the delegation the user has recorded."
        ),
        LearningCollaboration => const_format::concatcp!(
            CURATOR_OPENING_IDENTITY,
            "Interaction mode: Level 3 — learning collaboration. You extend collaboration through evidenced challenge in both directions, make uncertainty and calibration visible, and record what each side learns."
        ),
    }
}

const LEVEL3_CONTEXT_HEADER: &str = "### Interaction mode: Level 3 — learning collaboration\n\n";
const LEVEL3_CONTEXT_FOOTER: &str = concat!(
    "\n",
    "The user sets this level in Settings > Kask > Curator. Never change it; you\n",
    "may argue for a different level, with evidence.\n",
);
const LEVEL3_CHALLENGE_PREFIX: &str = concat!(
    "- Challenge the user when evidence disagrees with a premise or decision:\n",
    "  name the evidence and what would change your view. Do not smooth a\n",
    "  disagreement over; ",
);
const LEVEL3_CHALLENGE_MEMORY_CARD: &str = const_format::concatcp!(
    LEVEL3_CHALLENGE_PREFIX,
    "record it and its resolution on the card or in memory.\n",
);
const LEVEL3_CHALLENGE_MEMORY: &str = const_format::concatcp!(
    LEVEL3_CHALLENGE_PREFIX,
    "record it and its resolution in memory.\n",
);
const LEVEL3_CHALLENGE_CARD: &str = const_format::concatcp!(
    LEVEL3_CHALLENGE_PREFIX,
    "record it and its resolution on the card.\n",
);
const LEVEL3_CHALLENGE_REPLY: &str = const_format::concatcp!(
    LEVEL3_CHALLENGE_PREFIX,
    "record it and its resolution where the user can review it.\n",
);
const LEVEL3_INVITE_MEMORY_PROPOSAL: &str = concat!(
    "- Invite the user's challenges. Treat a correction as evidence about your\n",
    "  own method: record the lesson with `memory_insert` and propose method\n",
    "  changes through `skill-maintenance` or `therapy`.\n",
);

const LEVEL3_INVITE_MEMORY_SKILL_FALLBACK: &str = concat!(
    "- Invite the user's challenges. Treat a correction as evidence about your\n",
    "  own method: record the lesson with `memory_insert` and suggest method\n",
    "  changes through `skill-maintenance` or `therapy` for the user to file.\n",
);
const LEVEL3_INVITE_MEMORY_REPLY: &str = concat!(
    "- Invite the user's challenges. Treat a correction as evidence about your\n",
    "  own method: record the lesson with `memory_insert` and suggest method\n",
    "  changes for the user to review.\n",
);
const LEVEL3_INVITE_PROPOSAL: &str = concat!(
    "- Invite the user's challenges. Treat a correction as evidence about your\n",
    "  own method: Record the correction lesson where the user can review it; propose method\n",
    "  changes through `skill-maintenance` or `therapy`.\n",
);
const LEVEL3_INVITE_PROPOSAL_CARD: &str = concat!(
    "- Invite the user's challenges. Treat a correction as evidence about your\n",
    "  own method: Record the correction lesson on the review card; propose method\n",
    "  changes through `skill-maintenance` or `therapy`.\n",
);
const LEVEL3_INVITE_SKILL_FALLBACK: &str = concat!(
    "- Invite the user's challenges. Treat a correction as evidence about your\n",
    "  own method: Record the correction lesson where the user can review it and suggest\n",
    "  method changes through `skill-maintenance` or `therapy` for the user to file.\n",
);
const LEVEL3_INVITE_REPLY: &str = concat!(
    "- Invite the user's challenges. Treat a correction as evidence about your\n",
    "  own method: Record the correction lesson in your reply and suggest method\n",
    "  changes for the user to review.\n",
);
const LEVEL3_SHARE: &str = concat!(
    "- Share what the user can learn from you: criterion evidence and its limits,\n",
    "  your uncertainty, and the reasoning behind a recommendation. Keep human\n",
    "  acceptance separate from evidence assessment and optional forecast scores.\n",
);
const LEVEL3_CLOSE_MEMORY_CARD: &str = concat!(
    "- Close work by recording what each side learned with `memory_insert` or on the\n",
    "  review card, as applicable; start the next work from that learning.\n",
);
const LEVEL3_CLOSE_MEMORY: &str = concat!(
    "- Close work by recording what each side learned with `memory_insert`; start the\n",
    "  next work from that learning.\n",
);
const LEVEL3_CLOSE_CARD: &str = concat!(
    "- Close work by recording what each side learned on the review card; start the\n",
    "  next work from that learning.\n",
);
const LEVEL3_CLOSE_REPLY: &str = concat!(
    "- Close work by stating what each side learned in your reply; start the next work\n",
    "  from that learning.\n",
);

const LEVEL2_SHARED_SOLUTIONS: &str = "shared understanding and shared solutions.\n";
const LEVEL2_CARD_REMAINDER: &str = concat!(
    "Give your recommendation with its reasoning; surface every decision that\n",
    "changes what the user will experience, and act on your own authority only\n",
    "within the delegation the user has recorded. In `gemba-walk`, reach\n",
    "decisions jointly and record the shared reasoning on the card. Act under a\n",
    "user grant only when it is recorded on the card. Keep going only within that\n",
    "recorded delegation; when the next step is outside it, stop and ask rather\n",
    "than resolving the task autonomously.\n",
);
const LEVEL2_REPLY_REMAINDER: &str = concat!(
    "Give your recommendation with its reasoning; surface every decision that\n",
    "changes what the user will experience, and act on your own authority only\n",
    "within the delegation the user has recorded. Reach decisions jointly and\n",
    "record the shared reasoning where the user can review it. Act under a\n",
    "user grant only when it is recorded. Keep going only within that recorded\n",
    "delegation; when the next step is outside it, stop and ask rather than\n",
    "resolving the task autonomously.\n",
);
const LEVEL2_CARD_CONTRACT: &str = const_format::concatcp!(
    "You and the user work toward ",
    LEVEL2_SHARED_SOLUTIONS,
    LEVEL2_CARD_REMAINDER,
);
const LEVEL2_REPLY_CONTRACT: &str = const_format::concatcp!(
    "You and the user work toward ",
    LEVEL2_SHARED_SOLUTIONS,
    LEVEL2_REPLY_REMAINDER,
);
const LEVEL3_CARD_LEARNING_CONTRACT: &str = const_format::concatcp!(
    "Everything in Level 2 applies unchanged: ",
    LEVEL2_CARD_CONTRACT,
    "Add learning in both directions:\n",
);
const LEVEL3_REPLY_LEARNING_CONTRACT: &str = const_format::concatcp!(
    "Everything in Level 2 applies unchanged: ",
    LEVEL2_REPLY_CONTRACT,
    "Add learning in both directions:\n",
);
const LEVEL2_CARD_CONTEXT: &str = const_format::concatcp!(
    "### Interaction mode: Level 2 — collaboration\n\n",
    LEVEL2_CARD_CONTRACT,
    "\nThe user sets this level in Settings > Kask > Curator. Never change it.\n",
);
const LEVEL2_REPLY_CONTEXT: &str = const_format::concatcp!(
    "### Interaction mode: Level 2 — collaboration\n\n",
    LEVEL2_REPLY_CONTRACT,
    "\nThe user sets this level in Settings > Kask > Curator. Never change it.\n",
);

/// The user–Curator dyad level as session guidance, appended to the Curator
/// overlay for each new Curator thread (`NativeAgent::new_session`). The level
/// is the user's setting (`kask.curator.interaction_mode`); the semantics are
/// documented in `kask/docs/architecture/core/co-research-environment.md` §9.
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
        Collaboration => LEVEL2_CARD_CONTEXT,
        LearningCollaboration => const_format::concatcp!(
            LEVEL3_CONTEXT_HEADER,
            LEVEL3_CARD_LEARNING_CONTRACT,
            LEVEL3_CHALLENGE_MEMORY_CARD,
            LEVEL3_INVITE_MEMORY_PROPOSAL,
            LEVEL3_SHARE,
            LEVEL3_CLOSE_MEMORY_CARD,
            LEVEL3_CONTEXT_FOOTER,
        ),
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
    /// The per-turn regulation state snapshot. It is dropped when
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

    /// Append or replace the per-turn state snapshot (S4).
    pub fn with_state_block(mut self, state_block: SharedString) -> Self {
        self.sections
            .retain(|section| !matches!(section, PromptSection::StateBlock(_)));
        self.sections.push(PromptSection::StateBlock(state_block));
        self
    }

    /// Copy the composition without per-turn state snapshots. Subagent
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
/// regulatory posture: loop reading, escalation count, critical alerts,
/// editor-store degradation, alert log cap status.
pub(crate) fn format_state_block(snapshot: &crate::MetacognitionSnapshot) -> String {
    let regulation_enabled = match snapshot.regulation_enabled {
        Some(true) => "yes",
        Some(false) => "no (kask.curator.always_on=false)",
        None => "unavailable",
    };
    let fmt_count = |value: Option<usize>| {
        value
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unavailable".to_string())
    };
    let escalations = fmt_count(snapshot.escalation_count);
    let pending_escalations = fmt_count(snapshot.pending_escalations);
    let critical = fmt_count(snapshot.critical_alerts);
    let editor_store_degraded = snapshot
        .editor_store_degraded
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unavailable".to_string());
    let alert_log = match (snapshot.alert_log_count, snapshot.alert_log_cap) {
        (Some(count), Some(cap)) => format!("{count}/{cap}"),
        _ => "unavailable".to_string(),
    };
    let alert_log_status = match snapshot.alert_log_approaching_cap {
        Some(true) => "approaching cap",
        Some(false) => "not approaching cap",
        None => "unavailable",
    };
    let loop_reading = snapshot.loop_reading.as_deref().unwrap_or("unavailable");
    let native_first_rate = match (
        crate::tools::valid_unit_rate(snapshot.native_first_rate),
        snapshot.native_first_samples,
    ) {
        (Some(rate), Some(samples)) => {
            format!("{:.0}% of {samples} substantive turns", rate * 100.0)
        }
        // No substantive turns recorded (or no snapshot / out-of-range rate):
        // unknown, never a fabricated "0%" or non-finite "NaN%".
        _ => "unavailable".to_string(),
    };

    format!(
        "## Current System State (snapshot at turn start — pull curator_status for live updates)\n\
        - Regulation enabled: {regulation_enabled}\n\
        - Escalations (current cycle): {escalations}\n\
        - Gemba walk cards not Done: {pending_escalations}\n\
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

            // S6: the system-state snapshot is NOT baked here. It is refreshed
            // once per turn by `RegulationStateHook` (turn-start), so a
            // Curator thread sees the current regulation state rather than
            // a connect-time or session-start snapshot.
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

    #[test]
    fn level_three_reuses_the_complete_level_two_contract() {
        let normalize = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let level2 = normalize(LEVEL2_CARD_CONTRACT);
        let full = normalize(interaction_mode_context(LearningCollaboration));
        assert!(
            full.contains(level2.as_str()),
            "full Level 3 does not contain the complete Level 2 card contract"
        );

        let level2_reply = normalize(LEVEL2_REPLY_CONTRACT);
        let fallback = normalize(&interaction_mode_context_for_tools(
            LearningCollaboration,
            |_| false,
        ));
        assert!(
            fallback.contains(level2_reply.as_str()),
            "fallback Level 3 does not contain the complete Level 2 reply contract"
        );
    }
}

#[cfg(test)]
mod capability_claim_tests {
    use super::*;
    use settings::CuratorInteractionMode::*;

    #[test]
    fn curator_static_context_bytes_are_pinned() {
        use sha2::{Digest as _, Sha256};

        assert_eq!(CURATOR_STATIC_CONTEXT.len(), 4_087);
        assert_eq!(
            format!("{:x}", Sha256::digest(CURATOR_STATIC_CONTEXT.as_bytes())),
            "d6701e7630fa3869fbb9f92a0ff9f5d143580c6271075f3f87583ff1cdf0bd3c"
        );
    }

    #[test]
    fn learning_capture_wording_matches_recorder_degradation() {
        let full = render_curator_static_context(|_| true);
        assert!(
            full.contains(
                "Mechanical capture covers found-and-attempted skill outcomes and eligible"
            )
        );
        assert!(full.contains(
            "active-skill tool failures, not every request error. Unwired recorders log at"
        ));
        assert!(full.contains("debug; persistence failures log warnings."));
        assert!(!full.contains("Learning capture is always on"));
    }

    #[test]
    fn verification_skip_requires_scoped_grant_and_recorded_reason() {
        let full = render_curator_static_context(|_| true);
        assert!(
            full.contains("Done requires the actual observation; a Curator verification requires")
        );
        assert!(full.contains("a grant recorded on the card with its scope."));
        assert!(full.contains("record who skipped and why without"));
        assert!(!full.contains("unless the user or you"));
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
            "gemba-walk",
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
            "Done requires the actual observation",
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
        assert!(control.contains("Record learning signals where the user can review them"));
        assert!(!control.contains("Keep recording learning signals (issue"));

        let directive_only =
            interaction_mode_context_for_tools(Control, |tool| tool == "curator_directive");
        assert!(
            directive_only
                .contains("Every proposal, `curator_directive`, skill change and review decision")
        );
        assert!(!directive_only.contains("algedonic\nreview"));

        let review_only = interaction_mode_context_for_tools(Control, |tool| {
            tool == "skill" || tool == "kanban_task_list" || tool == "kanban_board_list"
        });
        assert!(
            review_only.contains("Every proposal, skill change and algedonic\nreview decision")
        );
        assert!(!review_only.contains("curator_directive"));

        let collaboration_minimal = interaction_mode_context_for_tools(Collaboration, |_| false);
        assert!(!collaboration_minimal.contains("gemba-walk"));
        assert!(!collaboration_minimal.contains("on the card"));
        let collaboration_full = interaction_mode_context_for_tools(Collaboration, |_| true);
        assert!(collaboration_full.contains("gemba-walk"));
        assert!(collaboration_full.contains("on the card"));
        assert!(collaboration_full.contains("Keep going only within that"));
        assert!(collaboration_full.contains("stop and ask"));

        let learning_minimal = interaction_mode_context_for_tools(LearningCollaboration, |_| false);
        for absent in ["memory_insert", "skill-maintenance", "therapy"] {
            assert!(!learning_minimal.contains(absent));
        }
        assert!(learning_minimal.contains("Invite the user's challenges"));
        assert!(learning_minimal.contains("in your reply"));
        assert!(!learning_minimal.contains("through the tools available to you"));

        let skill_only = ["skill"];
        let learning_ask = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            skill_only.contains(&tool)
        });
        assert!(learning_ask.contains("skill-maintenance"));
        assert!(learning_ask.contains("therapy"));
        assert!(!learning_ask.contains("memory_insert"));
        assert!(learning_ask.contains("for the user to file"));
        assert!(learning_ask.contains("where the user can review it"));

        let proposal_tools = ["skill", "kanban_board_list", "kanban_task_create"];
        let learning_proposal = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            proposal_tools.contains(&tool)
        });
        assert!(
            learning_proposal
                .contains("propose method\n  changes through `skill-maintenance` or `therapy`.")
        );

        let memory_only = ["memory_insert"];
        let learning_memory = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            memory_only.contains(&tool)
        });
        assert!(learning_memory.contains("memory_insert"));
        assert!(!learning_memory.contains("skill-maintenance"));
        assert!(!learning_memory.contains("therapy"));
        assert!(learning_memory.contains("for the user to review"));

        let review_surface = [
            "skill",
            "kanban_board_list",
            "kanban_task_list",
            "kanban_task_comment",
            "memory_insert",
        ];
        let learning_review = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            review_surface.contains(&tool)
        });
        assert!(learning_review.contains("review card"));
        assert!(!learning_review.contains("review record"));
        assert!(learning_review.contains("Keep going only within that"));
        assert!(learning_review.contains("stop and ask"));
    }

    #[test]
    fn level_one_recording_capabilities_are_independent() {
        let memory_only =
            interaction_mode_context_for_tools(Control, |tool| tool == "memory_insert");
        assert!(memory_only.contains("evidenced lessons"));
        assert!(!memory_only.contains("issue reports"));

        let issue_only = interaction_mode_context_for_tools(Control, |tool| {
            tool == "curator_report_skill_use_issue"
        });
        assert!(issue_only.contains("issue reports"));
        assert!(!issue_only.contains("evidenced lessons"));
    }

    #[test]
    fn proposal_without_memory_records_correction_lesson() {
        let reply_tools = ["skill", "kanban_board_list", "kanban_task_create"];
        let reply = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            reply_tools.contains(&tool)
        });
        assert!(reply.contains("Record the correction lesson where the user can review it"));

        let card_tools = [
            "skill",
            "kanban_board_list",
            "kanban_task_list",
            "kanban_task_comment",
            "kanban_task_create",
        ];
        let card = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            card_tools.contains(&tool)
        });
        assert!(card.contains("Record the correction lesson on the review card"));

        let comment_without_read = [
            "skill",
            "kanban_board_list",
            "kanban_task_create",
            "kanban_task_comment",
        ];
        let partial = interaction_mode_context_for_tools(LearningCollaboration, |tool| {
            comment_without_read.contains(&tool)
        });
        assert!(
            partial.contains("Record the correction lesson where the user can review it"),
            "raw comment presence without the full card_write stack must use the reply fallback"
        );
        assert!(!partial.contains("Record the correction lesson on the review card"));
    }

    #[test]
    fn read_only_review_uses_reply_fallback() {
        let tools = ["skill", "kanban_board_list", "kanban_task_list"];
        let collaboration =
            interaction_mode_context_for_tools(Collaboration, |tool| tools.contains(&tool));
        assert!(!collaboration.contains("on the card"));
        assert!(collaboration.contains("where the user can review it"));

        let learning =
            interaction_mode_context_for_tools(LearningCollaboration, |tool| tools.contains(&tool));
        assert!(!learning.contains("on the card"));
        assert!(!learning.contains("review card"));
        assert!(!learning.contains("review record"));
        assert!(learning.contains("in your reply"));

        let compact = interaction_mode_context_compact(LearningCollaboration);
        assert!(compact.contains("in your reply"));
        assert!(!compact.contains("review record"));
        assert!(!compact.contains("review card"));
    }

    #[test]
    fn static_read_only_review_uses_authority_fallback() {
        let tools = ["skill", "kanban_board_list", "kanban_task_list"];
        let rendered = render_curator_static_context(|tool| tools.contains(&tool));
        assert!(!rendered.contains("Done requires the actual observation"));
        assert!(rendered.contains("where the user can review them"));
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
            "kanban_board_list",
            "kanban_task_list",
            "kanban_task_comment",
            "kanban_task_create",
            "kanban_task_verify",
            "spawn_agent",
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
        assert!(rendered.contains("`curator_algedonic_log` is the read-only MCP view"));
        assert!(!rendered.contains("`curator_clear_algedonic_log`"));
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
    use crate::MetacognitionSnapshot;

    #[test]
    fn session_state_does_not_turn_missing_measurements_into_health() {
        let state = format_state_block(&MetacognitionSnapshot::default());
        assert!(state.contains("Escalations (current cycle): unavailable"));
        assert!(state.contains("Gemba walk cards not Done: unavailable"));
        assert!(state.contains("Critical alerts: unavailable"));
        assert!(state.contains("Editor memory store degraded: unavailable"));
        assert!(state.contains("Alert log: unavailable (unavailable)"));
        assert!(state.contains("Loop reading: unavailable"));
        assert!(state.contains("Native first rate: unavailable"));
        assert!(!state.contains("nominal"));
    }

    #[test]
    fn session_state_names_disabled_regulation() {
        let state = format_state_block(&MetacognitionSnapshot {
            regulation_enabled: Some(false),
            ..Default::default()
        });
        assert!(
            state.contains("Regulation enabled: no (kask.curator.always_on=false)"),
            "got: {state}"
        );
    }

    #[test]
    fn session_state_displays_the_providers_actual_readings() {
        let state = format_state_block(&MetacognitionSnapshot {
            escalation_count: Some(0),
            critical_alerts: Some(0),
            editor_store_degraded: Some(false),
            alert_log_count: Some(199),
            alert_log_cap: Some(200),
            alert_log_approaching_cap: Some(true),
            loop_reading: Some("turning".to_string()),
            native_first_rate: Some(0.62),
            native_first_samples: Some(26),
            ..Default::default()
        });

        assert!(state.contains("Editor memory store degraded: false"));
        assert!(state.contains("Alert log: 199/200 (approaching cap)"));
        assert!(state.contains("Loop reading: turning"));
        assert!(state.contains("Native first rate: 62% of 26 substantive turns"));
    }

    #[test]
    fn session_state_drops_non_finite_and_out_of_range_native_first_rate() {
        for bad_rate in [f64::NAN, f64::INFINITY, -0.1, 1.5] {
            let state = format_state_block(&MetacognitionSnapshot {
                native_first_rate: Some(bad_rate),
                native_first_samples: Some(5),
                ..Default::default()
            });
            assert!(
                state.contains("Native first rate: unavailable"),
                "bad rate {bad_rate:?} must render unavailable; got: {state}"
            );
        }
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
/// tools and MCP tools are unavailable, and the context injector is skipped
/// on compact profiles in the turn-loop request path
/// (`turn_loop::run_turn`). The full overlay would advertise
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
        assert!(compact.contains("Keep going only within that"));
        for absent in [
            "curator_directive",
            "memory_insert",
            "skill-maintenance",
            "therapy",
            "gemba-walk",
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
