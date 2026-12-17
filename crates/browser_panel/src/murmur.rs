//! Murmur: the browser panel's share action — the page the operator is looking
//! at, projected into the active Curator thread as a user draft.
//!
//! This is the action the panel's toolbar hosts. It moves here from the retired
//! `web_murmur` crate, whose own contract read "the future web panel hosts the
//! same action in its toolbar": the status-bar button, the clipboard capture
//! and the preview modal are gone with it. What stays is the sanitizer
//! (`html_to_markdown::murmur`), the envelope (`web_wire`) and the Curator
//! insertion. The page comes from the engine — nothing is fetched from the
//! network — so the page's own images stay on the page and are never loaded.

use std::sync::Arc;

use agent::CURATOR_AGENT_ID;
use agent_client_protocol::v2::schema as acp_v2;
use agent_ui::{Agent, AgentInitialContent, AgentPanel, AgentThreadSource, CreateThreadOptions};
use anyhow::{Context as _, Result, bail};
#[cfg(test)]
use gpui::{AppContext as _, TestAppContext};
use gpui::{Context, RenderImage, Window};
use html_to_markdown::murmur::{MurmurPolicy, escape_murmur_text, project_html};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};
use url::Url;
use web_wire::{CaptureSource, Provenance, ShareEnvelope, ShareKind, TrustTier};
use workspace::Workspace;

/// The page the operator is sharing, as the engine holds it.
pub struct MurmurShare {
    pub url: String,
    pub title: Option<String>,
    pub html: String,
    pub frame: Option<Arc<RenderImage>>,
}

/// Project the page and hand it to the Curator: active and hidden content is
/// removed and the text is escaped by the sanitizer, the result is validated
/// again before it leaves, the markdown goes into the active Curator thread's
/// composer as a draft the operator still edits, and the current frame rides
/// along as the image of the page.
pub fn share(
    share: MurmurShare,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Result<()> {
    let url = Url::parse(&share.url).context("parsing the page address")?;
    let policy = MurmurPolicy {
        base_url: Some(url.clone()),
        ..MurmurPolicy::default()
    };
    let mut projection = project_html(&share.html, &policy)?;
    for image in projection.images.clone() {
        projection
            .warnings
            .push(format!("image {} omitted: not fetched", image.source_url));
        projection.markdown = projection
            .markdown
            .replace(&image.token, &escape_murmur_text(&image.alt));
    }
    validate(&projection.markdown)?;
    let envelope = ShareEnvelope::new(
        ShareKind::Page,
        TrustTier::UntrustedExternal,
        Some(share.url.clone()),
        share.title,
        projection.markdown,
        projection.warnings,
        Provenance {
            capture: CaptureSource::Url,
            origin: origin_of(&url),
            user_gesture: true,
        },
    );
    insert_envelope(workspace, envelope, window, cx)?;
    attach_page_image(share.frame, workspace, window, cx);
    Ok(())
}

/// The projection is a sanitizer's output, not a trust boundary: refuse
/// anything that still carries raw HTML, a non-page link, or a fenced block.
fn validate(markdown: &str) -> Result<()> {
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Html(_) | Event::InlineHtml(_) => bail!("murmur output contains raw HTML"),
            Event::Start(Tag::Image { .. }) => bail!("murmur output references an image"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let url = Url::parse(&dest_url)?;
                if !matches!(url.scheme(), "http" | "https") {
                    bail!("murmur output contains an unsafe link");
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                if let CodeBlockKind::Fenced(info) = kind
                    && !info.is_empty()
                {
                    bail!("murmur output contains an unexpected fenced code block");
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn origin_of(url: &Url) -> Option<String> {
    let origin = url.origin().ascii_serialization();
    (!origin.is_empty() && origin != "null").then_some(origin)
}

/// Attach the current frame as the image of the page, the way a pasted image is
/// attached to the composer.
fn attach_page_image(
    frame: Option<Arc<RenderImage>>,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let Some(frame) = frame else {
        return;
    };
    let Some(panel) = workspace.panel::<AgentPanel>(cx) else {
        return;
    };
    let image = match frame_png(&frame)
        .map(|bytes| gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes))
    {
        Ok(image) => image,
        Err(error) => {
            log::error!("murmur: the page image was not attached: {error:#}");
            return;
        }
    };
    agent_ui::attach_images_to_active_thread(
        &panel,
        vec![(image, "Image of the shared page".into())],
        window,
        cx,
    );
}

/// Encode the engine's frame (BGRA, premultiplied) as a PNG.
fn frame_png(frame: &RenderImage) -> Result<Vec<u8>> {
    let size = frame.size(0);
    let mut bytes = frame.as_bytes(0).context("frame bytes")?.to_vec();
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, bytes)
        .context("frame buffer")?;
    let mut png = Vec::new();
    buffer.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(png)
}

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
