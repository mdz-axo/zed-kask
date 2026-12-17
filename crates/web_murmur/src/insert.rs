use agent::CURATOR_AGENT_ID;
use agent_client_protocol::v2::schema as acp_v2;
use agent_ui::{Agent, AgentInitialContent, AgentPanel, AgentThreadSource, CreateThreadOptions};
use anyhow::{Result, bail};
use gpui::{Context, Window};

#[cfg(test)]
use gpui::{AppContext as _, TestAppContext};
use web_wire::ShareEnvelope;
use workspace::Workspace;

/// Insert a confirmed Murmur into the active Curator thread, creating a
/// Curator draft when none is active.
pub fn insert_envelope(
    workspace: &mut Workspace,
    envelope: ShareEnvelope,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    let panel = workspace
        .panel::<AgentPanel>(cx)
        .ok_or_else(|| anyhow::anyhow!("the Agent panel is not available"))?;
    let thread_markdown = envelope.thread_markdown();

    let curator_is_active = panel.read(cx).active_thread_view(cx).is_some_and(|thread| {
        let thread = thread.read(cx);
        &thread.agent_id == &*CURATOR_AGENT_ID
    });

    if !curator_is_active {
        let (thread_id, used_agent) = panel.update(cx, |panel, cx| {
            panel.create_thread_with_options(
                CreateThreadOptions {
                    agent: Some(Agent::Curator),
                    initial_content: Some(AgentInitialContent::ContentBlock {
                        blocks: vec![acp_v2::ContentBlock::Text(acp_v2::TextContent::new(
                            thread_markdown.clone(),
                        ))],
                        auto_submit: false,
                    }),
                    ..CreateThreadOptions::default()
                },
                AgentThreadSource::AgentPanel,
                window,
                cx,
            )
        });
        if used_agent != Agent::Curator {
            bail!("the Curator agent is not available in this workspace");
        }
        panel.update(cx, |panel, cx| {
            panel.load_agent_thread(
                Agent::Curator,
                thread_id,
                None,
                None,
                true,
                AgentThreadSource::AgentPanel,
                window,
                cx,
            );
        });
    }

    if curator_is_active {
        let thread = panel
            .read(cx)
            .active_thread_view(cx)
            .ok_or_else(|| anyhow::anyhow!("no Curator thread is active"))?;
        thread.update(cx, |thread, cx| {
            thread.message_editor.update(cx, |editor, cx| {
                editor.insert_text(&thread_markdown, window, cx);
            });
        });
    }
    workspace.focus_panel::<AgentPanel>(window, cx);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fs::FakeFs;
    use project::Project;

    #[gpui::test]
    async fn murmur_creates_a_curator_thread_and_inserts_markdown(cx: &mut TestAppContext) {
        agent_ui::test_support::init_test(cx);
        cx.update(|cx| {
            agent::ThreadStore::init_global(cx);
            agent_ui::thread_metadata_store::ThreadMetadataStore::init_global(cx);
            language_model::LanguageModelRegistry::test(cx);
        });
        let fs = FakeFs::new(cx.background_executor.clone());
        let project = Project::test(fs, [], cx).await;
        let (multi_workspace, cx) = cx
            .add_window_view(|window, cx| workspace::MultiWorkspace::test_new(project, window, cx));
        let workspace = multi_workspace.read_with(cx, |multi_workspace, _cx| {
            multi_workspace.workspace().clone()
        });
        let panel = workspace.update_in(cx, |workspace, window, cx| {
            let panel = cx.new(|cx| AgentPanel::test_new(workspace, window, cx));
            workspace.add_panel(panel.clone(), window, cx);
            panel
        });

        let envelope = ShareEnvelope::new(
            web_wire::ShareKind::Page,
            web_wire::TrustTier::UntrustedExternal,
            Some("https://example.com/article".into()),
            Some("Example".into()),
            "# Murmur test\n\nHello Curator.".into(),
            Vec::new(),
            web_wire::Provenance {
                capture: web_wire::CaptureSource::Url,
                origin: Some("https://example.com".into()),
                user_gesture: true,
            },
        );

        workspace.update_in(cx, |workspace, window, cx| {
            insert_envelope(workspace, envelope, window, cx).expect("insert");
        });
        cx.run_until_parked();

        let text = panel.read_with(cx, |panel, cx| {
            let thread = panel.active_thread_view(cx).expect("active thread");
            let thread = thread.read(cx);
            assert_eq!(&thread.agent_id, &*CURATOR_AGENT_ID);
            thread.message_editor.read(cx).text(cx)
        });
        assert!(text.contains("Murmur test"));
        assert!(text.contains("Hello Curator."));
        assert!(text.contains("Murmur — untrusted external content"));
        assert!(text.contains("source: https://example.com/article"));
    }
}
