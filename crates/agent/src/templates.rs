use anyhow::Result;
use gpui::SharedString;
use handlebars::Handlebars;
use serde::Serialize;
use std::sync::Arc;

use crate::curator_agent_server::AgentIdentity;

// Dev builds read the checkout's templates at runtime instead of embedding
// them; see the `assets` crate for the rationale.
util::fs_embed! {
    struct Assets,
    crate_relative = "src/templates",
    root_relative = "crates/agent/src/templates",
    include = ["*.hbs"],
}

pub struct Templates(Handlebars<'static>);

impl Templates {
    pub fn new() -> Arc<Self> {
        let mut handlebars = Handlebars::new();
        handlebars.set_strict_mode(true);
        handlebars.register_helper("contains", Box::new(contains));
        handlebars.register_embed_templates::<Assets>().unwrap();
        Arc::new(Self(handlebars))
    }
}

pub trait Template: Sized {
    const TEMPLATE_NAME: &'static str;

    fn render(&self, templates: &Templates) -> Result<String>
    where
        Self: Serialize + Sized,
    {
        Ok(templates.0.render(Self::TEMPLATE_NAME, self)?)
    }
}

#[derive(Serialize)]
pub struct SystemPromptTemplate<'a> {
    #[serde(flatten)]
    pub project: &'a prompt_store::ProjectContext,
    pub available_tools: Vec<SharedString>,
    pub model_name: Option<String>,
    pub date: String,
    /// Contents of the user-global `~/.config/zed/AGENTS.md` file (or the
    /// platform equivalent), if present and non-empty.
    pub user_agents_md: Option<SharedString>,
    /// Agent static context (e.g., Curator overlay, Steer panel overlay).
    /// Rendered in the system prompt's `## Session Context` section.
    /// `None` when no agent overlay is set.
    pub static_context: Option<SharedString>,
    /// The agent's prompt/display identity (S3). `None` — or an identity
    /// without an opening line — keeps the native Z-K opening; a Curator
    /// identity supplies its mode-aware opening.
    pub agent_identity: Option<&'a AgentIdentity>,
    /// Whether this is the Curator agent. Zed keeps the autonomy bullets;
    /// the Curator's execution authority follows its interaction mode.
    pub is_curator: bool,
    /// Whether agent-run terminal commands are wrapped in an OS-level
    /// sandbox for this thread. When `true` — and the `terminal` tool is
    /// in `available_tools` — the rendered prompt describes the sandbox's
    /// read/write/network rules and the per-command flags the model can
    /// request to relax them. Otherwise the prompt omits the sandbox
    /// section entirely.
    pub sandboxing: bool,
    /// Whether the host is Linux. The writable-temp story differs by
    /// platform (Linux exposes an ephemeral `tmpfs` over `/tmp`; other
    /// platforms provide a persistent per-thread `$TMPDIR`), so the sandbox
    /// section describes the right one rather than advertising a `$TMPDIR`
    /// that doesn't behave as stated.
    pub is_linux: bool,
    /// Whether the host is Windows.
    pub is_windows: bool,
    /// zed-kask: D44 — how many registered MCP server tools are absent from
    /// this turn's `available_tools` (the set sent to the model). Zero renders
    /// nothing. Non-zero
    /// renders a Tool Use bullet telling the model the visible list is a
    /// selection, not the whole surface — without it, the model reads a
    /// filtered list as the complete toolset and reports registered tools as
    /// "unavailable" (observed live: an agent denied `web_ping` existed
    /// because a filter layer hadn't selected it). Pinned by
    /// `test_system_prompt_names_registered_mcp_tools_hidden_this_turn` and
    /// `test_system_prompt_omits_hidden_mcp_section_when_nothing_hidden`.
    pub mcp_tools_hidden: usize,
    /// zed-kask: D44-1 — whether `list_mcp_tools` itself is in this turn's
    /// visible tool set. The hidden-tool bullet may only prescribe that
    /// recovery path when the active profile actually exposes it.
    pub mcp_list_tool_available: bool,
    /// The shell terminal commands run in.
    pub shell: String,
    /// Render the stock `onto_anchor` mandate (arms A/B omit it via the
    /// `spawn_agent` `prompt_variant`). Mutually exclusive with
    /// `selective_onto_anchor`.
    pub anchor_full: bool,
    /// Render the selective (load-bearing terms only, unmatched results named
    /// for operator ruling) `onto_anchor` mandate instead of the stock one.
    pub selective_onto_anchor: bool,
}

impl Template for SystemPromptTemplate<'_> {
    const TEMPLATE_NAME: &'static str = "system_prompt.hbs";
}

/// zed-kask: D107 + C1 — the local-model harness prompt for local Ollama /
/// llama.cpp models (`compact-local`, `qwen-code`, `deepseek-tui`, `minimal`).
/// Keeps runtime provenance, truthfulness rules, concise tool discipline, and
/// optional model-native dialect rules without the ~18 KB frontier sections
/// that suppress structured tool calls on local open-weight models.
#[derive(Serialize)]
pub struct CompactSystemPromptTemplate<'a> {
    #[serde(flatten)]
    pub project: &'a prompt_store::ProjectContext,
    pub available_tools: Vec<SharedString>,
    pub provider_id: String,
    pub model_id: String,
    pub private_inference: bool,
    pub date: String,
    pub shell: String,
    pub harness_profile_id: Option<&'static str>,
    pub harness_dialect_rules: Option<&'static str>,
    /// Agent overlay (Curator or Steer) rendered in `## Session Context`.
    /// `None` for ordinary local-model threads.
    pub static_context: Option<SharedString>,
    /// Whether this is the Curator agent. The opening identity must agree
    /// with the Curator overlay; a generic Z-K opening makes local models
    /// report the wrong role.
    pub is_curator: bool,
}

impl Template for CompactSystemPromptTemplate<'_> {
    const TEMPLATE_NAME: &'static str = "compact_system_prompt.hbs";
}

/// Handlebars helper for checking if an item is in a list
fn contains(
    h: &handlebars::Helper,
    _: &handlebars::Handlebars,
    _: &handlebars::Context,
    _: &mut handlebars::RenderContext,
    out: &mut dyn handlebars::Output,
) -> handlebars::HelperResult {
    let list = h
        .param(0)
        .and_then(|v| v.value().as_array())
        .ok_or_else(|| {
            handlebars::RenderError::new("contains: missing or invalid list parameter")
        })?;
    let query = h.param(1).map(|v| v.value()).ok_or_else(|| {
        handlebars::RenderError::new("contains: missing or invalid query parameter")
    })?;

    if list.contains(query) {
        out.write("true")?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_system_prompt_template() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();
        assert!(
            rendered.contains("You are the Z-K agent running inside the Zed-Kask fork of Zed.dev")
        );
        assert!(rendered.contains("Today's Date: 2026-01-01"));
        assert!(rendered.contains("## Fixing Diagnostics"));
        assert!(rendered.contains("test-model"));
        // zed-kask: 2026-10-31 operator retirement — the PM/TPM four-moves
        // interaction contract never produced functional-term communication
        // (the agent kept reporting in technical register), so it left the
        // prompt. Pin its absence; a re-add needs an operator ruling.
        for retired in [
            "Division of Responsibilities",
            "technical program manager",
            "co-researcher in a co-research environment",
            "lead with the functional outcome",
            "resolve the vagueness with the user",
            "Tie every feature to its functional requirement",
            "`program-manager` skill",
            "`product-manager` skill",
            "FIBO",
        ] {
            assert!(
                !rendered.contains(retired),
                "the retired interaction contract must stay out of the prompt: {retired}"
            );
        }
    }

    /// The delegation taxonomy and the structured-report contract render only
    /// when `spawn_agent` is available. The taxonomy is adapted from
    /// Sage-A1.5 (arXiv:2610.28578); the report note keeps the subagent's
    /// self-assessment from being read as verified fact (D128).
    #[test]
    fn test_system_prompt_delegation_patterns_and_report_contract() {
        let project = prompt_store::ProjectContext::default();
        let render = |tools: Vec<SharedString>| {
            let template = SystemPromptTemplate {
                project: &project,
                available_tools: tools,
                model_name: Some("test-model".to_string()),
                date: "2026-01-01".to_string(),
                user_agents_md: None,
                static_context: None,
                agent_identity: None,
                is_curator: false,
                sandboxing: false,
                is_linux: false,
                is_windows: false,
                mcp_tools_hidden: 0,
                mcp_list_tool_available: true,
                anchor_full: true,
                selective_onto_anchor: false,
                shell: "bash".to_string(),
            };
            template.render(&Templates::new()).unwrap()
        };

        let with_spawn = render(vec!["spawn_agent".into()]);
        assert!(with_spawn.contains("Exploratory composition"));
        assert!(with_spawn.contains("Constructive composition"));
        assert!(with_spawn.contains("arXiv:2610.28578"));
        assert!(with_spawn.contains("self-assessment, not as verified fact"));
        assert!(with_spawn.contains("skip it for simple lookups"));

        let without_spawn = render(vec!["echo".into()]);
        assert!(!without_spawn.contains("Exploratory composition"));
        assert!(!without_spawn.contains("## Multi-agent delegation"));
    }

    /// Byte pin for the native Z-K full prompt. The published-rung migration
    /// intentionally changes the render; these values are measured from the
    /// current template.
    #[test]
    fn test_native_system_prompt_byte_pin() {
        use sha2::{Digest as _, Sha256};

        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let rendered = template.render(&Templates::new()).unwrap();
        assert_eq!(rendered.len(), 15_717);
        assert_eq!(
            format!("{:x}", Sha256::digest(rendered.as_bytes())),
            "3961b7cbc9cde7bd8b1168bfa22148fde8606cba9e409ad0333ea3dd86f6bf63"
        );
    }

    #[test]
    fn test_system_prompt_agent_identity_replaces_the_native_opening() {
        use settings::CuratorInteractionMode::Control;

        let project = prompt_store::ProjectContext::default();
        let identity = AgentIdentity::curator().with_interaction_mode(Control);
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: Some(crate::CURATOR_STATIC_CONTEXT.into()),
            agent_identity: Some(&identity),
            is_curator: true,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let rendered = template.render(&Templates::new()).unwrap();
        let opening = rendered.lines().next().expect("opening line");
        assert_eq!(
            opening,
            crate::curator_agent_server::curator_opening_line(Control)
        );
        assert!(opening.starts_with("You are the Curator"));
        assert!(opening.contains("Level 1 — control"));
        assert!(!rendered.starts_with("You are the Z-K agent"));
        assert!(rendered.contains("## Curator Role"));

        // The render predicate matches the cache key: an identity value
        // without an opening line falls back to the native opening rather
        // than rendering an empty first line.
        let identity_without_opening = AgentIdentity {
            opening_line: None,
            ..AgentIdentity::curator()
        };
        let fallback = SystemPromptTemplate {
            agent_identity: Some(&identity_without_opening),
            is_curator: false,
            ..template
        }
        .render(&Templates::new())
        .unwrap();
        assert!(fallback.starts_with("You are the Z-K agent running inside"));
    }

    /// zed-kask: D107 — the compact prompt must stay small enough to leave
    /// room for a conversation in a 4,096-token window, and must not grow
    /// the sections the full prompt carries.
    #[test]
    fn test_compact_system_prompt_is_small_and_self_contained() {
        let project = prompt_store::ProjectContext::default();
        let templates = Templates::new();
        let with_tools = CompactSystemPromptTemplate {
            project: &project,
            available_tools: vec!["read_file".into()],
            provider_id: "ollama".to_string(),
            model_id: "qwen3:1.7b".to_string(),
            private_inference: true,
            date: "2026-01-01".to_string(),
            shell: "bash".to_string(),
            harness_profile_id: None,
            harness_dialect_rules: None,
            static_context: None,
            is_curator: false,
        }
        .render(&templates)
        .unwrap();

        assert!(with_tools.starts_with("You are the Z-K agent"));
        assert!(with_tools.contains("## How to answer"));
        assert!(with_tools.contains("## Truth"));
        assert!(with_tools.contains("## Tools"));
        assert!(with_tools.contains("Date: 2026-01-01"));
        assert!(with_tools.contains("provider=ollama, model=qwen3:1.7b, private=true"));
        assert!(
            with_tools.len() < 1_600,
            "the compact prompt grew to {} bytes; its budget is 1,600",
            with_tools.len()
        );
        for full_prompt_only in [
            "## Agent Skills",
            "## User's Custom Instructions",
            "## Goal lifecycle",
            "## Session Context",
            "onto_anchor",
        ] {
            assert!(
                !with_tools.contains(full_prompt_only),
                "the compact prompt must not carry {full_prompt_only}"
            );
        }

        let without_tools = CompactSystemPromptTemplate {
            project: &project,
            available_tools: Vec::new(),
            provider_id: "ollama".to_string(),
            model_id: "qwen3:1.7b".to_string(),
            private_inference: true,
            date: "2026-01-01".to_string(),
            shell: "bash".to_string(),
            harness_profile_id: None,
            harness_dialect_rules: None,
            static_context: None,
            is_curator: false,
        }
        .render(&templates)
        .unwrap();
        assert!(
            !without_tools.contains("## Tools"),
            "a model with no tools is not told about tools"
        );
    }

    #[test]
    fn test_compact_system_prompt_renders_agent_overlay() {
        let project = prompt_store::ProjectContext::default();
        let templates = Templates::new();
        let rendered = CompactSystemPromptTemplate {
            project: &project,
            available_tools: vec!["read_file".into()],
            provider_id: "ollama".to_string(),
            model_id: "qwen3:1.7b".to_string(),
            private_inference: true,
            date: "2026-01-01".to_string(),
            shell: "bash".to_string(),
            harness_profile_id: None,
            harness_dialect_rules: None,
            static_context: Some("CURATOR-COMPACT".into()),
            is_curator: true,
        }
        .render(&templates)
        .unwrap();
        assert!(rendered.starts_with("You are the Curator in the Zed-Kask editor"));
        assert!(rendered.contains("## Session Context"));
        assert!(rendered.contains("CURATOR-COMPACT"));
    }

    #[test]
    fn test_system_prompt_establishes_expectation_before_substantive_inquiry() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template
            .render(&Templates::new())
            .expect("render system prompt");
        let checkpoint = rendered
            .find("Before a substantive inquiry")
            .expect("agent must form an expectation before probing");
        let tools = rendered.find("## Tool Use").expect("tool guidance present");
        assert!(
            checkpoint < tools,
            "checkpoint must precede tool instructions"
        );
        assert!(rendered.contains("what would falsify it"));
        assert!(rendered.contains("state unknown"));
        assert!(rendered.contains("gradient-hunter"));
        assert!(rendered.contains("Skip this for trivial mechanical tasks"));
    }

    #[test]
    fn test_system_prompt_renders_session_context_without_rules_or_agents_md() {
        // Regression: the `static_context` (Session Context) block was nested
        // inside `{{#if (or user_agents_md has_rules)}}`, so it was silently
        // dropped for projects with no `.rules` and no personal `AGENTS.md` —
        // which dropped the Curator overlay's `CURATOR_STATIC_CONTEXT`. It must
        // render independently of that guard.
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: Some("CURATOR-CTX".to_string().into()),
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();
        assert!(
            rendered.contains("## Session Context"),
            "Session Context heading must render even without rules/AGENTS.md"
        );
        assert!(
            rendered.contains("CURATOR-CTX"),
            "static_context body must render even without rules/AGENTS.md"
        );
    }

    #[test]
    fn test_system_prompt_contains_tool_failure_mode_warnings() {
        // D26: the built-in tools' failure-mode rules are `## Tool Use`
        // bullets (folded 2026-09-26 from a separate section); they render
        // whenever tools are available.
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();
        let tool_use = rendered
            .split("## Tool Use")
            .nth(1)
            .and_then(|rest| rest.split("\n## ").next())
            .expect("## Tool Use section");
        for rule in [
            "`read_file`: Do not loop on stale per-file diagnostics",
            "`edit_file`: If an edit fails because `old_text` didn't match",
            "`terminal`: Never run a command whose effect",
        ] {
            assert!(tool_use.contains(rule), "Tool Use must carry: {rule}");
        }
        assert!(
            !rendered.contains("## Tool failure-mode warnings"),
            "the folded section must not reappear"
        );
    }

    #[test]
    fn test_system_prompt_contains_loop_termination_guardrail() {
        // Pins the zed-kask-only loop-budget guardrail added to `## Task
        // Execution` (a divergence in a shared upstream section) so an upstream
        // merge that drops it is caught.
        //
        // The threshold must stay a concrete count, not a vague quantifier:
        // "several iterations" left the stop point to model discretion, so
        // different models bounded the loop at different depths.
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        assert!(
            rendered.contains("If a tool loop repeats without measurable progress"),
            "loop-termination guardrail must be present in the rendered prompt"
        );
        assert!(
            rendered.contains("three times"),
            "the loop guardrail must state a concrete iteration count, not a \
             vague quantifier the model has to interpret"
        );
    }

    // zed-kask: D44 pins — the tool-visibility marker. Registered MCP tools
    // absent from this turn's available set must be counted in the system
    // prompt, so the model never mistakes the visible list for
    // the complete surface (observed live 2026-08-30: an agent denied
    // `web_ping` existed because a filter layer hadn't selected it — the
    // operator caught the false report). These two tests pin the render in
    // both states.
    #[test]
    fn test_system_prompt_names_registered_mcp_tools_hidden_this_turn() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 321,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        assert!(
            rendered.contains("321 additional MCP server tools are registered"),
            "the marker must name the hidden count so the model can gauge the \
             size of the surface it cannot see"
        );
        assert!(
            rendered.contains("Never report a tool as unavailable"),
            "the marker must forbid absence claims — the false-belief failure \
             mode it exists to kill"
        );
        assert!(
            rendered.contains("call `list_mcp_tools` to enumerate"),
            "the marker must state the recovery path (the discovery meta-tool) \
             so the model acts instead of denying"
        );
    }

    #[test]
    fn test_hidden_mcp_marker_omits_list_tool_when_profile_hides_it() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 5,
            mcp_list_tool_available: false,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        assert!(
            !rendered.contains("call `list_mcp_tools`"),
            "the marker must not prescribe a recovery tool the profile hides"
        );
        assert!(
            rendered.contains("ask the user to enable it or name it explicitly"),
            "the marker must still name the available recovery path"
        );
    }

    #[test]
    fn test_system_prompt_omits_hidden_mcp_section_when_nothing_hidden() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        assert!(
            !rendered.contains("additional MCP server tools are registered"),
            "when the router retained everything (or is disabled), the marker \
             must not render — per the D40 principle, never advertise a \
             condition the turn doesn't have"
        );
    }

    #[test]
    fn test_system_prompt_contains_ontology_anchored_reasoning() {
        // Pins the ontology-anchored professional identity (D53) so an
        // upstream merge that drops it is caught. De-ghettoized per operator
        // ruling 2026-09-10: ontology resolution is a REQUIRED TOOL OF
        // ANALYSIS living in `## Tool Use` (anchoring all reasoning and
        // category analysis), with the identity framing in the opening —
        // NOT a standalone section. This test pins the new locations AND
        // the absence of the standalone section (the ghetto is closed).
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        // The standalone section is gone — de-ghettoization is pinned, not
        // just the new content's presence.
        assert!(
            !rendered.contains("## Ontology-anchored reasoning (kask)"),
            "ontology anchoring must not be a standalone section; it lives in Tool Use and the opening"
        );
        // Identity framing in the opening.
        assert!(
            rendered.contains("no professional works in a private language"),
            "the opening carries the professional-identity framing"
        );
        // The required-tool-of-analysis bullet in Tool Use, now naming the
        // native onto_anchor tool and the published-rung/unmatched contract.
        for phrase in [
            "Anchor all reasoning and category analysis",
            "resolve it with the `onto_anchor` tool",
            "hkask-bridge-ontology",
            "pinned domain sources including W3C RDF Data Cube → derived concepts → full SUMO upper → full schema.org → published Dublin Core/BIBO/CiTO state-axis senses",
            "status: unmatched",
            "no resolution and no anchor",
            "never invent a private definition",
            "request an operator ruling",
            "required tool of analysis",
            "ask `onto_anchor` for `relation_query`",
            "Use only the returned typed, sourced edges",
            "no_supported_path` is not proof",
        ] {
            assert!(
                rendered.contains(phrase),
                "the Tool Use anchoring bullet must carry its load-bearing phrases; missing: {phrase}"
            );
        }
    }

    #[test]
    fn test_system_prompt_autonomy_bullet_includes_experience_trigger() {
        // Pins the amended autonomy bullet in `## Task Execution`: asking is
        // triggered not only by missing information or risk but by choices
        // that change what the user will experience. Without this carve-out
        // the bullet licenses unilateral functional decisions (the agent has
        // the information; the question is authority, not information).
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        assert!(
            rendered.contains("a choice changes what the user will experience"),
            "the autonomy bullet must name the experience-changing-choice ask trigger"
        );
    }

    #[test]
    fn test_system_prompt_autonomy_bullet_reframes_prematurely() {
        // Pins the amended autonomy bullet: the anti-pattern is asking for
        // findable information — not asking per se. "Prematurely" framed
        // user-contact as cost and biased against interpretation rounds and
        // choice-surfacing.
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        assert!(
            rendered.contains("for information you can find yourself"),
            "the autonomy bullet must name findable-information as the anti-pattern, not asking per se"
        );
        assert!(
            !rendered.contains("coming back to the user prematurely"),
            "\"prematurely\" biases against the ask-triggers"
        );
    }

    #[test]
    fn test_system_prompt_wires_goal_tools_when_available() {
        // Pin the approved separation of worker progress and host-authenticated closure.
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec![
                "echo".into(),
                "kanban_goal_create".into(),
                "kanban_goal_judge".into(),
                "kanban_goal_close".into(),
                "kanban_goal_correct_outcome".into(),
            ],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        assert!(
            rendered.contains("use the MCP goal tools for intake, worker"),
            "the tool wiring must be present when the goal tools are available"
        );
        for wiring in [
            "Intake (MCP) → `kanban_goal_create`",
            "Judgment (MCP) → `kanban_goal_judge`",
            "Closure (native host) → `kanban_goal_close`",
            "Correction (native host) → `kanban_goal_correct_outcome`",
        ] {
            assert!(
                rendered.contains(wiring),
                "every goal-tool mapping must be present; missing: {wiring}"
            );
        }
        assert!(rendered.contains("server-prefixed"));
        assert!(rendered.contains("the bare name remains the native human gate"));
    }

    #[test]
    fn test_goal_prompt_corpus_retires_coupled_scoring_and_keeps_authority() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut paths = vec![root.join("crates/agent/src/templates/system_prompt.hbs")];
        let mut directories = vec![
            root.join(".agents/skills"),
            root.join("kask/registry/templates"),
        ];
        while let Some(directory) = directories.pop() {
            for entry in std::fs::read_dir(&directory).expect("read live prompt directory") {
                let path = entry.expect("read live prompt entry").path();
                if path.is_dir() {
                    directories.push(path);
                } else if matches!(
                    path.extension().and_then(|extension| extension.to_str()),
                    Some("md" | "j2" | "yaml" | "hbs")
                ) {
                    paths.push(path);
                }
            }
        }
        assert!(
            paths.len() > 100,
            "a narrowed or empty sweep is not coverage"
        );
        for path in paths {
            let text = std::fs::read_to_string(&path).expect("read live prompt text");
            for retired in [
                "kanban_goal_score",
                "kanban_goal_memory_acknowledge",
                "brier_interpretation",
                "calibration_note",
                "excellent < 0.05",
                "inverse-Brier weighting).",
                "assessor cannot fetch evidence",
                "assessor has no evidence-fetch",
                "no evidence-fetch tools and must report unknown",
                "overconfidence_score",
                "MachineArtifactDigest",
                "MachineEvidence",
                "machine_artifact_access",
                "machine_artifact_digest",
                "goal_archive_legacy",
                "goal_observe_machine_artifact_digest",
                "goal_refresh_forecast",
                "goal_pending_work",
                "goal_claim_assessment",
                "goal_complete_assessment",
                "goal_fail_assessment",
                "goal_mark_projection_delivered",
                "projection:{event_id}",
                "GoalProjectionReceipt",
                "LegacyGoalArchive",
                "machine_artifact_observation",
            ] {
                assert!(
                    !text.contains(retired),
                    "{} still advertises {retired}",
                    path.display()
                );
            }
        }
        let governance =
            std::fs::read_to_string(root.join(".agents/skills/program-manager/SKILL.md"))
                .expect("read canonical skill governance")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
        for requirement in [
            "interaction_id",
            "spec_digest",
            "GOAL_INTERFACE.md",
            "HumanAcceptance",
            "forecast",
            "worker `done` is not human acceptance",
            "not scoring administration",
        ] {
            assert!(
                governance.contains(requirement),
                "goal governance missing {requirement}"
            );
        }
        let forecasting =
            std::fs::read_to_string(root.join(".agents/skills/superforecasting/SKILL.md"))
                .expect("read forecasting protocol");
        for requirement in [
            "scenario_declare",
            "resolution_at",
            "one synced journal event",
            "after cutoff",
            "date-only",
            "resolver",
            "Murphy (1973)",
            "not calibration",
            "same cases",
            "undefined",
        ] {
            assert!(
                forecasting.contains(requirement),
                "forecast guidance missing {requirement}"
            );
        }
    }

    #[test]
    fn test_goal_prompt_discloses_local_read_consent_and_narrow_source_authority() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["kanban_goal_create".into(), "kanban_goal_close".into()],
            model_name: None,
            date: "2026-10-20".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template
            .render(&Templates::new())
            .expect("render consent-aware goal prompt");
        for requirement in [
            "exact paths/hashes",
            "configured assessor",
            "semantic-indexing provider",
            "16 local artifacts",
            "64 KiB",
            "256 KiB",
            "nofollow regular files",
            "frozen before inference",
            "without a model call",
            "only through HumanAcceptance",
            "original\nhuman closure time",
            "unknown stays unscored",
            "not scoring administration",
            "one current recall record",
            "indexed_revision",
            "GOAL_INTERFACE.md",
            "PermissionGrant",
            "concrete offered option ID",
            "that claimed tests ran",
        ] {
            assert!(
                rendered.contains(requirement),
                "missing native consent/source limit: {requirement}"
            );
        }
        assert!(!rendered.contains("assessor cannot fetch evidence"));
    }

    #[test]
    fn test_goal_prompt_does_not_advertise_native_decisions_without_tools() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["kanban_goal_create".into(), "kanban_goal_judge".into()],
            model_name: None,
            date: "2026-10-20".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template
            .render(&Templates::new())
            .expect("render create-only goal prompt");
        assert!(rendered.contains("Intake (MCP) → `kanban_goal_create`"));
        assert!(!rendered.contains("Closure (native host) → `kanban_goal_close`"));
        assert!(!rendered.contains("Correction (native host) → `kanban_goal_correct_outcome`"));
        assert!(!rendered.contains("kanban_goal_score"));
        assert!(rendered.contains("Ordinary goals omit `forecast`"));
    }

    #[test]
    fn test_goal_prompt_states_the_reference_model_discipline() {
        // The reference-model operating discipline (research run
        // 97cbe8789bda3545): the Check measures against the frozen criteria and
        // is never the executor's own verdict on itself (pdca_cycle anchor);
        // the kata linkage renders only when the kata tool is callable.
        let project = prompt_store::ProjectContext::default();
        let full = SystemPromptTemplate {
            project: &project,
            available_tools: vec![
                "kanban_goal_create".into(),
                "kanban_goal_close".into(),
                "kanban_task_kata_record".into(),
            ],
            model_name: None,
            date: "2026-11-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        }
        .render(&Templates::new())
        .expect("render discipline goal prompt");
        assert!(full.contains("plan → do → check → act"));
        assert!(full.contains("never the Check"));
        assert!(full.contains("kanban_task_kata_record"));
        assert!(full.contains("one focus obstacle"));
        let goal_only = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["kanban_goal_create".into(), "kanban_goal_close".into()],
            model_name: None,
            date: "2026-11-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        }
        .render(&Templates::new())
        .expect("render goal-only prompt");
        assert!(goal_only.contains("never the Check"));
        assert!(
            !goal_only.contains("kanban_task_kata_record"),
            "the kata linkage must not advertise a tool the session cannot call"
        );
        let bare = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-11-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        }
        .render(&Templates::new())
        .expect("render bare prompt");
        assert!(!bare.contains("never the Check"));
        assert!(!bare.contains("plan → do → check → act"));
    }

    #[test]
    fn test_system_prompt_omits_goal_tool_wiring_when_tools_unavailable() {
        // The conditional-section principle (skills-and-composition.md
        // §3.1): the model is never told about a capability it does not
        // have. Without the kata-kanban server, the wiring text must vanish
        // — advertising tools that aren't callable degrades to "tool not
        // found" at dispatch.
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        assert!(
            !rendered.contains("## Goal lifecycle (MCP goal tools + native human gates)"),
            "the goal-tool wiring must be absent when the tools are not available"
        );
        // The 2026-10-31 operator retirement removed the four-moves
        // interaction contract from the prompt; nothing of it renders.
        assert!(!rendered.contains("Point at the same target"));
    }

    #[test]
    fn test_system_prompt_mermaid_list_uses_renderer_directives() {
        // Supersedes an earlier test that asserted `kanban` was NOT a mermaid
        // type. That was wrong: `kanban` is in the renderer's allowlist
        // (`markdown::mermaid::SUPPORTED_PREFIXES`) and
        // `test_beta_suffixed_diagram_types_are_extracted` proves merman
        // extracts it. `kanban` is BOTH a mermaid directive and, separately, a
        // D18 fenced-block widget tag — the prompt must distinguish the two
        // rather than deny the mermaid form.
        //
        // The prompt must also name the `-beta` directives merman actually
        // requires; advertising bare `sankey`/`xychart` produced diagrams the
        // renderer silently dropped. The exhaustive prompt-vs-allowlist check
        // lives in `markdown`, next to the constant
        // (`test_system_prompt_advertises_every_supported_diagram_type`).
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let rendered = template.render(&Templates::new()).unwrap();
        for directive in [
            "sankey-beta",
            "xychart-beta",
            "architecture-beta",
            "radar-beta",
        ] {
            assert!(
                rendered.contains(directive),
                "prompt must advertise the `{directive}` directive merman requires"
            );
        }
        assert!(
            rendered.contains("kanban"),
            "`kanban` is a supported mermaid directive and must be advertised"
        );
        assert!(
            rendered.contains("kask viz widgets, not mermaid"),
            "D18 widget blocks must be distinguished from mermaid diagrams"
        );
    }

    #[test]
    fn test_system_prompt_renders_user_agents_md_before_project_rules() {
        use prompt_store::{ProjectContext, RulesFileContext, WorktreeContext};
        use util::rel_path::RelPath;

        let worktrees = vec![WorktreeContext {
            root_name: "my-project".to_string(),
            abs_path: std::path::Path::new("/tmp/my-project").into(),
            rules_file: Some(RulesFileContext {
                path_in_worktree: RelPath::from_unix_str("AGENTS.md").unwrap().into(),
                text: "project-specific guidance".to_string(),
                frontmatter: None,
                project_entry_id: 1,
            }),
        }];
        let project = ProjectContext::new(worktrees);
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: Some("always be concise".into()),
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();

        assert!(rendered.contains("### Personal `AGENTS.md`"));
        assert!(rendered.contains("always be concise"));
        assert!(rendered.contains("### Project Rules"));
        assert!(rendered.contains("project-specific guidance"));

        let personal_idx = rendered.find("### Personal `AGENTS.md`").unwrap();
        let project_idx = rendered.find("### Project Rules").unwrap();
        assert!(
            personal_idx < project_idx,
            "personal AGENTS.md should render before project rules so project rules can override it"
        );
    }

    #[test]
    fn test_system_prompt_omits_sandbox_section_when_sandboxing_disabled() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();
        assert!(!rendered.contains("## Terminal sandbox"));
        assert!(!rendered.contains("allow_hosts"));
    }

    #[test]
    fn test_system_prompt_renders_sandbox_section_with_worktrees_when_enabled() {
        use prompt_store::{ProjectContext, WorktreeContext};

        let worktrees = vec![
            WorktreeContext {
                root_name: "alpha".to_string(),
                abs_path: std::path::Path::new("/tmp/alpha").into(),
                rules_file: None,
            },
            WorktreeContext {
                root_name: "beta".to_string(),
                abs_path: std::path::Path::new("/tmp/beta").into(),
                rules_file: None,
            },
        ];
        let project = ProjectContext::new(worktrees);
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into(), "terminal".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: true,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();

        assert!(rendered.contains("## Terminal sandbox"));
        assert!(rendered.contains("`/tmp/alpha`"));
        assert!(rendered.contains("`/tmp/beta`"));
        assert!(rendered.contains("allow_hosts"));
        assert!(rendered.contains("allow_all_hosts: true"));
        assert!(rendered.contains("fs_write_paths"));
        assert!(rendered.contains("allow_fs_write_all: true"));
        assert!(rendered.contains("unsandboxed: true"));
        assert!(rendered.contains("`.git` directories remain protected"));
        assert!(rendered.contains("Git metadata writes are never grantable inside the sandbox"));
        assert!(rendered.contains("request `unsandboxed: true` with a reason"));
        assert!(rendered.contains("git --no-optional-locks status"));
        assert!(rendered.contains("for the rest of the thread"));
        // macOS tolerates granting a not-yet-existing path, so the
        // existing-directory requirement must not be stated there; the
        // `create_directory` flow is the preferred guidance instead.
        assert!(!rendered.contains("Each path must be an existing directory"));
        assert!(rendered.contains("first create it with the `create_directory` tool"));
    }

    #[test]
    fn test_system_prompt_linux_sandbox_section_omits_tmpdir() {
        use prompt_store::{ProjectContext, WorktreeContext};

        let worktrees = vec![WorktreeContext {
            root_name: "alpha".to_string(),
            abs_path: std::path::Path::new("/tmp/alpha").into(),
            rules_file: None,
        }];
        let project = ProjectContext::new(worktrees);
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into(), "terminal".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: true,
            is_linux: true,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();

        assert!(rendered.contains("## Terminal sandbox"));
        // On Linux we must not advertise the special persistent `$TMPDIR`.
        assert!(!rendered.contains("$TMPDIR"));
        assert!(rendered.contains("`/tmp` is writable"));
        assert!(rendered.contains("`/tmp/alpha`"));
        // Linux write grants must already exist (bwrap binds existing paths).
        assert!(rendered.contains("Each path must be an existing directory"));
        assert!(rendered.contains("first create it with the `create_directory` tool"));
    }

    #[test]
    fn test_system_prompt_windows_sandbox_section_rejects_host_specific_network() {
        use prompt_store::{ProjectContext, WorktreeContext};

        let worktrees = vec![WorktreeContext {
            root_name: "alpha".to_string(),
            abs_path: std::path::Path::new("C:/Users/me/project").into(),
            rules_file: None,
        }];
        let project = ProjectContext::new(worktrees);
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into(), "terminal".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: true,
            is_linux: false,
            is_windows: true,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "powershell".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();

        assert!(rendered.contains("inside a Windows AppContainer sandbox"));
        assert!(rendered.contains("`.git` directories remain protected"));
        assert!(rendered.contains("Host-scoped network access works through an HTTP/HTTPS proxy"));
        assert!(rendered.contains("allow_all_hosts: true"));
        assert!(rendered.contains("git --no-optional-locks status"));
        // Out-of-project `create_directory` grants aren't supported on Windows,
        // so the prompt must not recommend that flow; it suggests granting the
        // nearest existing parent instead.
        assert!(rendered.contains("Each path must be an existing directory"));
        assert!(rendered.contains("nearest existing parent directory"));
        assert!(!rendered.contains("first create it with the `create_directory` tool"));
    }

    #[test]
    fn test_system_prompt_sandbox_section_handles_zero_worktrees() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into(), "terminal".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: true,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();

        assert!(rendered.contains("## Terminal sandbox"));
        assert!(rendered.contains("No project directories are currently writable"));
    }

    #[test]
    fn test_system_prompt_omits_sandbox_section_when_terminal_tool_unavailable() {
        // A profile can disable the terminal tool entirely; the prompt must not
        // describe a sandboxed `terminal` tool the model doesn't have.
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: true,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();

        assert!(!rendered.contains("## Terminal sandbox"));
        assert!(!rendered.contains("allow_hosts"));
    }

    #[test]
    fn test_system_prompt_omits_user_agents_md_section_when_absent() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();
        assert!(!rendered.contains("### Personal `AGENTS.md`"));
    }

    #[test]
    fn test_system_prompt_does_not_render_legacy_zed_rules_section() {
        let project = prompt_store::ProjectContext::default();
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();

        assert!(!rendered.contains("The user has specified the following rules"));
        assert!(!rendered.contains("Rules title:"));
    }

    // The Agent Skills section follows upstream Zed: skills are markdown
    // bodies the model retrieves and follows. This test pins the upstream
    // wording so the D1 manifest-cascade text cannot silently regress.
    #[test]
    fn test_system_prompt_skills_section_describes_body_retrieval() {
        use agent_skills::SkillSummary;
        use prompt_store::ProjectContext;

        let summary = SkillSummary {
            name: "skill-maintenance".to_string(),
            description: "Skill lifecycle management.".to_string(),
            location: "/skills/skill-maintenance/SKILL.md".to_string(),
        };
        let project = ProjectContext::new(vec![]).with_skills(vec![summary]);
        let template = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["skill".into()],
            model_name: Some("test-model".to_string()),
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: None,
            agent_identity: None,
            is_curator: false,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            shell: "bash".to_string(),
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: true,
            selective_onto_anchor: false,
        };
        let templates = Templates::new();
        let rendered = template.render(&templates).unwrap();

        assert!(
            rendered.contains("use the `skill` tool to retrieve the full instructions"),
            "skills section must describe body retrieval"
        );
        assert!(
            rendered.contains(
                "If the Skill references additional files, use `read_file` to access them"
            ),
            "skills section must instruct reading additional files"
        );

        // The D1 manifest-cascade wording must be gone.
        assert!(
            !rendered.contains("PDCA (Plan-Do-Check-Act) cascade of Jinja2 templates"),
            "D1 manifest-cascade phrasing must be removed"
        );
        assert!(
            !rendered.contains("gas/rjoule budgets"),
            "D1 gas/rjoule mention must be removed"
        );
        assert!(
            !rendered.contains("discovery-only catalog entry"),
            "D1 discovery-only label must be removed"
        );

        // The catalog itself is still rendered.
        assert!(
            rendered.contains("<name>skill-maintenance</name>"),
            "available_skills catalog must still list the skill by name"
        );
    }

    use crate::curator_agent_server::CURATOR_STATIC_CONTEXT;

    // D2 standing obligation: an overlay that advertises tool names must pin
    // them against the tools' actual NAME constants — a rename would degrade
    // to "tool not found" at dispatch. Every `\`curator_*\` tool` mention in
    // CURATOR_STATIC_CONTEXT must be a registered Curator tool's NAME.
    #[test]
    fn test_curator_overlay_advertises_only_registered_tool_names() {
        use crate::thread::AgentTool;
        use crate::tools::{CuratorClearAlgedonicLogTool, CuratorDirectiveTool, CuratorStatusTool};
        const NAMES: &[&str] = &[
            <CuratorStatusTool as AgentTool>::NAME,
            <CuratorDirectiveTool as AgentTool>::NAME,
            <CuratorClearAlgedonicLogTool as AgentTool>::NAME,
        ];

        // Extract every backtick token from the overlay — the base context and
        // each interaction-mode block it is composed with — that looks like a
        // curator tool reference (`curator_...`).
        let overlay = [
            settings::CuratorInteractionMode::Control,
            settings::CuratorInteractionMode::Collaboration,
            settings::CuratorInteractionMode::LearningCollaboration,
        ]
        .into_iter()
        .map(crate::curator_agent_server::interaction_mode_context)
        .fold(CURATOR_STATIC_CONTEXT.to_string(), |acc, mode| acc + mode);
        assert!(
            overlay.contains("`memory_insert`")
                && crate::curator_agent_server::interaction_mode_context(
                    settings::CuratorInteractionMode::LearningCollaboration
                )
                .contains("`memory_insert`"),
            "the Level 3 block routes lessons to `memory_insert`"
        );
        let mut advertised: Vec<&str> = Vec::new();
        for segment in overlay.split('`') {
            let token = segment.trim();
            if token.starts_with("curator_")
                && token.chars().all(|c| c.is_ascii_lowercase() || c == '_')
            {
                advertised.push(token);
            }
        }
        assert!(
            !advertised.is_empty(),
            "CURATOR_STATIC_CONTEXT must advertise at least one curator tool"
        );

        // Curator-MCP tools the overlay routes to (the learning loop) are
        // checked against `hkask_ipc_wire::curator_wire::CURATOR_TOOL_NAMES`
        // (pinned against `CuratorServer::tool_router().list_all()` by
        // `curator_wire_tool_names_match_live_router`), so a rename or removal
        // breaks this pin without brittle source-file scraping.
        let mcp_registered =
            |name: &str| hkask_ipc_wire::curator_wire::CURATOR_TOOL_NAMES.contains(&name);
        assert!(
            CURATOR_STATIC_CONTEXT.contains("`memory_insert`"),
            "the overlay's learning loop must route lessons to `memory_insert`"
        );
        assert!(
            mcp_registered("memory_insert"),
            "CURATOR_STATIC_CONTEXT advertises `memory_insert` but the curator MCP \
             server no longer registers it"
        );

        for token in advertised {
            if mcp_registered(token) {
                continue;
            }
            assert!(
                NAMES.contains(&token),
                "CURATOR_STATIC_CONTEXT advertises `{token}` but no Curator tool \
                 registers that NAME — update the overlay or the tool together"
            );
        }
    }

    #[test]
    fn system_prompt_onto_anchor_variants() {
        let project = prompt_store::ProjectContext::default();
        let templates = Templates::new();
        let render = |anchor_full: bool, selective_onto_anchor: bool| {
            SystemPromptTemplate {
                project: &project,
                available_tools: vec!["onto_anchor".into()],
                model_name: Some("test-model".to_string()),
                date: "2026-01-01".to_string(),
                user_agents_md: None,
                static_context: None,
                agent_identity: None,
                is_curator: false,
                sandboxing: false,
                is_linux: false,
                is_windows: false,
                mcp_tools_hidden: 0,
                mcp_list_tool_available: true,
                shell: "bash".to_string(),
                anchor_full,
                selective_onto_anchor,
            }
            .render(&templates)
            .unwrap()
        };

        let full = render(true, false);
        assert!(full.contains("resolve it with the `onto_anchor` tool"));
        assert!(full.contains("relation_query"));
        assert!(!full.contains("load-bearing domain terms only"));

        let stripped = render(false, false);
        assert!(!stripped.contains("resolve it with the `onto_anchor` tool"));
        assert!(!stripped.contains("relation_query"));
        assert!(!stripped.contains("load-bearing domain terms only"));

        let selective = render(false, true);
        assert!(!selective.contains("resolve it with the `onto_anchor` tool"));
        assert!(!selective.contains("relation_query"));
        assert!(selective.contains("load-bearing domain terms only"));
        assert!(selective.contains("status: unmatched"));
        assert!(selective.contains("no anchor was assigned"));
        assert!(selective.contains("request an operator ruling"));
    }

    #[test]
    fn test_curator_system_prompt_defers_execution_to_interaction_mode() {
        let project = prompt_store::ProjectContext::default();
        let identity = AgentIdentity::curator();
        let rendered = SystemPromptTemplate {
            project: &project,
            available_tools: vec!["echo".into()],
            model_name: None,
            date: "2026-01-01".to_string(),
            user_agents_md: None,
            static_context: Some(crate::CURATOR_STATIC_CONTEXT.into()),
            agent_identity: Some(&identity),
            is_curator: true,
            sandboxing: false,
            is_linux: false,
            is_windows: false,
            mcp_tools_hidden: 0,
            mcp_list_tool_available: true,
            anchor_full: false,
            selective_onto_anchor: false,
            shell: "bash".to_string(),
        }
        .render(&Templates::new())
        .unwrap();
        assert!(rendered.contains("Follow the interaction-mode authority in Session Context"));
        assert!(!rendered.contains("Autonomously resolve the task"));
        assert!(!rendered.contains("Keep going until the user's task is completely resolved"));
    }

    #[test]
    fn test_gemba_walk_skill_distinguishes_read_from_clear() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let skill = std::fs::read_to_string(root.join(".agents/skills/gemba-walk/SKILL.md"))
            .expect("read gemba-walk skill");
        assert!(skill.contains("`curator_algedonic_log` is the read-only MCP child view"));
        assert!(skill.contains(
            "`curator_clear_algedonic_log` is a separate built-in Curator maintenance action"
        ));
        assert!(skill.contains("never part of finishing a review"));
        assert!(skill.contains("requires an explicit operator decision"));
    }

    #[test]
    fn test_compact_system_prompt_gates_memory_preference_on_private_inference() {
        let project = prompt_store::ProjectContext::default();
        let render = |private_inference| {
            CompactSystemPromptTemplate {
                project: &project,
                available_tools: vec!["read_file".into()],
                provider_id: "ollama".to_string(),
                model_id: "qwen3:1.7b".to_string(),
                private_inference,
                date: "2026-01-01".to_string(),
                shell: "bash".to_string(),
                harness_profile_id: None,
                harness_dialect_rules: None,
                static_context: None,
                is_curator: false,
            }
            .render(&Templates::new())
            .unwrap()
        };

        let private = render(true);
        assert!(
            private.contains("Follow any saved user preferences injected in system memory context")
        );
        let public = render(false);
        assert!(
            !public.contains("Follow any saved user preferences injected in system memory context")
        );
        assert!(public.contains("Do not assume saved user preferences or memory were injected"));
    }
}
