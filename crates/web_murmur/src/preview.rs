use std::path::Path;
use std::sync::Arc;

use gpui::{DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, ImageSource, Resource};
use menu;
use ui::prelude::*;
use ui::{Button, ButtonStyle, Clickable, Label, LabelSize};
use web_wire::ShareEnvelope;
use workspace::{ModalView, Workspace};

use crate::insert;

pub fn open(
    workspace: &mut Workspace,
    envelope: ShareEnvelope,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let weak = cx.weak_entity();
    workspace.toggle_modal(window, cx, |window, cx| {
        MurmurPreviewModal::new(envelope, weak, window, cx)
    });
}

pub struct MurmurPreviewModal {
    envelope: ShareEnvelope,
    workspace: gpui::WeakEntity<Workspace>,
    markdown: Entity<markdown::Markdown>,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for MurmurPreviewModal {}
impl ModalView for MurmurPreviewModal {}

impl Focusable for MurmurPreviewModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl MurmurPreviewModal {
    pub fn new(
        envelope: ShareEnvelope,
        workspace: gpui::WeakEntity<Workspace>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let markdown =
            cx.new(|cx| markdown::Markdown::new(envelope.thread_markdown().into(), None, None, cx));
        Self {
            envelope,
            workspace,
            markdown,
            focus_handle: cx.focus_handle(),
        }
    }

    fn cancel(&mut self, _: &menu::Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn confirm(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let envelope = self.envelope.clone();
        if let Some(workspace) = workspace.upgrade() {
            workspace.update(cx, |workspace, cx| {
                if let Err(error) = insert::insert_envelope(workspace, envelope, _window, cx) {
                    workspace.show_error(error, cx);
                }
            });
        }
        cx.emit(DismissEvent);
    }
}

impl Render for MurmurPreviewModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let style = markdown::MarkdownStyle::themed(markdown::MarkdownFont::Agent, window, cx);
        let source = self
            .envelope
            .source_url
            .clone()
            .unwrap_or_else(|| "clipboard".into());
        let title = self
            .envelope
            .title
            .clone()
            .unwrap_or_else(|| "Murmur to Curator".into());

        v_flex()
            .key_context("MurmurPreview")
            .on_action(cx.listener(Self::cancel))
            .elevation_3(cx)
            .w(px(720.))
            .max_h(px(640.))
            .overflow_hidden()
            .child(
                v_flex()
                    .gap_0p5()
                    .p_3()
                    .border_b_1()
                    .border_color(theme.colors().border_variant)
                    .child(Label::new(title).size(LabelSize::Large))
                    .child(
                        Label::new(source)
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
            )
            .when(!self.envelope.warnings.is_empty(), |this| {
                this.child(v_flex().gap_1().px_3().pt_2().children(
                    self.envelope.warnings.iter().map(|warning| {
                        Label::new(warning.clone())
                            .size(LabelSize::Small)
                            .color(Color::Warning)
                    }),
                ))
            })
            .child(
                div()
                    .id("murmur-preview-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_3()
                    .child(
                        markdown::MarkdownElement::new(self.markdown.clone(), style)
                            .image_resolver(|dest_url, _cx| {
                                let path = Path::new(dest_url);
                                if path.is_absolute() && path.exists() {
                                    Some(ImageSource::Resource(Resource::Path(Arc::from(path))))
                                } else {
                                    None
                                }
                            }),
                    ),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(theme.colors().border_variant)
                    .child(Button::new("murmur-cancel", "Cancel").on_click(cx.listener(
                        |this, _, _window, cx| {
                            this.cancel(&menu::Cancel, _window, cx);
                        },
                    )))
                    .child(
                        Button::new("murmur-confirm", "Murmur")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm(window, cx);
                            })),
                    ),
            )
    }
}
