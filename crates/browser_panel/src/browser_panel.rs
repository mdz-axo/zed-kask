//! Browser Panel — the first interactive browser surface in zed-kask's
//! center pane.
//!
//! The panel is a workspace item on the Media/Nostr pattern: a serializable
//! item with a status-bar button, an app-menu entry, and the shared
//! `Toggle` / `ToggleFocus` center-pane actions. Above the page sits a small
//! GPUI toolbar (back, forward, reload, the current address, and the handback
//! to the editor). Below it, the page is the engine's latest frame, painted
//! through `ImageSource::Render`, and the page body owns the keyboard only
//! while the item is focused: a press in the body focuses it, plain keys are
//! forwarded to the engine, and platform-modified shortcuts stay the
//! editor's.
//!
//! Composition reference: Ardia at `9bba5d7d` (Apache-2.0 source per its
//! NOTICE), adapted, not imported — its toolbar composition and its focus
//! contract (inert chrome never takes the page's keyboard; focus handback is
//! explicit and predictable) are ported as local GPUI code and tests. The
//! engine binding is in [`engine`]; the bundled pages in [`fixtures`].
//!
//! Prototype scope: bundled fixture pages only. Production security
//! controls, packaging, and the Murmur share action are later increments.
//! Hover feedback is deferred with them: pointer motion reaches the page only
//! while a button is held, so a settled page is not re-captured on every
//! mouse move.

#[cfg(target_os = "linux")]
mod engine;
#[cfg(target_os = "linux")]
mod fixtures;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, EventEmitter, FocusHandle, ImageSource,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, ParentElement, Pixels, Point, Render, RenderImage, ScrollEvent,
    SharedString, Styled, StyledImage, Task, Window, actions, div, img, px, size,
};
use ui::{Icon, IconName, Label, Tooltip, prelude::*};
use workspace::{Workspace, item::ItemEvent, register_serializable_item};

actions!(
    browser_panel,
    [
        /// Deploys a new Browser panel if none is open, else focuses the existing
        /// one. Used by the View menu entry and the status-bar button.
        Toggle,
        /// Focuses an existing Browser panel (no-op if none is open).
        ToggleFocus,
        /// Hands keyboard focus from the browser page back to the item the
        /// browser was opened beside (normally the editor).
        FocusEditor,
    ]
);

/// The status bar button type that opens/focuses the Browser panel.
pub type BrowserPanelButton = hkask_panel_ui::PanelToggleButton<Toggle>;

/// Construct the Browser panel status bar button — the panel's literals over
/// the shared `PanelToggleButton` implementation.
pub fn panel_button() -> BrowserPanelButton {
    hkask_panel_ui::PanelToggleButton::new(
        "browser-panel-button",
        IconName::Public,
        "Browser",
        "Toggle Browser",
        Toggle,
    )
}

/// Register the panel's actions on every new `Workspace`.
pub fn init(cx: &mut App) {
    register_serializable_item::<BrowserPanel>(cx);
    hkask_panel_ui::register_center_panel_actions::<BrowserPanel, Toggle, ToggleFocus>(
        cx,
        BrowserPanel::new,
    );
    #[cfg(target_os = "linux")]
    cx.observe_new(|workspace: &mut Workspace, _window, _cx| {
        workspace.register_action(|workspace: &mut Workspace, _: &FocusEditor, window, cx| {
            BrowserPanel::focus_editor(workspace, window, cx);
        });
    })
    .detach();
}

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Duration;

    use gpui::{AsyncApp, WeakEntity};

    use super::*;

    use crate::engine::{EngineEvent, Page, Pointer};

    /// How often the panel pumps the engine and lands a fresh frame.
    pub(super) const TICK: Duration = Duration::from_millis(16);

    /// The viewport the page is opened at, before the pane has painted once.
    const INITIAL_VIEWPORT: gpui::Size<Pixels> = size(px(1024.0), px(768.0));

    /// The toolbar's height above the page.
    const TOOLBAR_HEIGHT: Pixels = px(32.0);

    /// The Browser panel on Linux: a toolbar above a live WebKitGTK page.
    pub struct BrowserPanel {
        pub(super) focus_handle: FocusHandle,
        /// The engine page; `None` when the engine could not start (see `failure`).
        page: Option<Page>,
        failure: Option<SharedString>,
        /// The latest frame the engine delivered, presented as-is.
        frame: Option<Arc<RenderImage>>,
        /// Where the page body was last painted, in window coordinates.
        body: Rc<Cell<Bounds<Pixels>>>,
        /// Set by `render`, consumed by `tick`: presentation pauses while the
        /// item is hidden (an inactive tab is not rendered).
        shown: bool,
        /// Whether the left button is held in the page body.
        pressed: bool,
        url: Option<SharedString>,
        loading: bool,
        /// The engine tick: pumps GTK and lands frames.
        tick: Option<Task<()>>,
    }

    impl BrowserPanel {
        pub fn new(
            _workspace: &Workspace,
            _window: &mut Window,
            cx: &mut Context<Workspace>,
        ) -> Entity<Self> {
            cx.new(|cx| {
                let (page, failure) = match Page::open(fixtures::HOME, INITIAL_VIEWPORT) {
                    Ok(page) => (Some(page), None),
                    Err(error) => {
                        log::error!("browser panel could not start the page: {error}");
                        (None, Some(error.to_string().into()))
                    }
                };
                let mut panel = Self {
                    focus_handle: cx.focus_handle(),
                    page,
                    failure,
                    frame: None,
                    body: Rc::new(Cell::new(Bounds::default())),
                    shown: false,
                    pressed: false,
                    url: Some(fixtures::HOME.into()),
                    loading: true,
                    tick: None,
                };
                eprintln!("BROWSER_DEMO page opened: engine unavailable={}", panel.page.is_none());
                panel.tick = Some(spawn_tick(cx));
                panel
            })
        }

        /// Hand keyboard focus from the page to the item the browser shares a
        /// pane with — the one it was opened beside — or, when the browser is
        /// alone in its pane, to the next pane.
        pub fn focus_editor(
            workspace: &mut Workspace,
            window: &mut Window,
            cx: &mut Context<Workspace>,
        ) {
            let Some(browser) = workspace.item_of_type::<Self>(cx) else {
                return;
            };
            let browser_id = browser.entity_id();
            for pane in workspace.panes() {
                let Some(index) = pane
                    .read(cx)
                    .items()
                    .position(|item| item.item_id() == browser_id)
                else {
                    continue;
                };
                let count = pane.read(cx).items().count();
                let target = if index > 0 {
                    index - 1
                } else if index + 1 < count {
                    index + 1
                } else {
                    // The browser is alone in this pane; another pane holds the editor.
                    continue;
                };
                pane.update(cx, |pane, cx| {
                eprintln!("BROWSER_DEMO handback: activating pane item {target}");
                    pane.activate_item(target, true, true, window, cx);
                });
                return;
            }
            workspace.activate_next_pane(window, cx);
        }

        fn go_back(&mut self, cx: &mut Context<Self>) {
            if let Some(page) = self.page.as_mut()
                && page.can_go_back()
            {
                page.go_back();
            }
            cx.notify();
        }

        fn go_forward(&mut self, cx: &mut Context<Self>) {
            if let Some(page) = self.page.as_mut()
                && page.can_go_forward()
            {
                page.go_forward();
            }
            cx.notify();
        }

        fn reload(&mut self, cx: &mut Context<Self>) {
            if let Some(page) = self.page.as_mut() {
                page.reload();
            }
            cx.notify();
        }

        /// Pump the engine, land any frame it delivered, follow the pane's
        /// size, and keep requesting frames while the page is changing.
        fn tick(&mut self, cx: &mut Context<Self>) {
            let shown = std::mem::take(&mut self.shown);
            let mut changed = false;
            let Some(page) = self.page.as_mut() else {
                return;
            };
            page.pump();
            for event in page.take_events() {
                match event {
                    EngineEvent::LoadStarted(url) => {
                        self.loading = true;
                        self.url = Some(url.into());
                        changed = true;
                    }
                    EngineEvent::LoadFinished(url) => {
                        eprintln!("BROWSER_DEMO load finished {url}");
                        self.loading = false;
                        self.url = Some(url.into());
                        changed = true;
                    }
                }
            }
            match page.take_frame() {
                Some(Ok(frame)) => {
                    eprintln!("BROWSER_DEMO frame {}x{}", frame.buffer().width(), frame.buffer().height());
                    self.frame = Some(Arc::new(RenderImage::new(smallvec::SmallVec::from_const(
                        [frame],
                    ))));
                    page.frame_captured();
                    changed = true;
                }
                Some(Err(error)) => log::error!("browser panel frame failed: {error}"),
                None => {}
            }
            // The toolbar's address is whatever the engine is showing now.
            if let Some(url) = page.url()
                && self.url.as_deref() != Some(url.as_str())
            {
                self.url = Some(url.into());
                changed = true;
            }
            if shown {
                let viewport = self.body.get().size;
                if viewport.width > px(0.0) && viewport.height > px(0.0) {
                    page.set_viewport(viewport);
                }
                if page.needs_frame() {
                    page.request_frame();
                }
            }
            if changed {
                cx.notify();
            }
        }

        /// A window position translated into the page's own coordinates.
        fn page_point(&self, position: Point<Pixels>) -> Point<Pixels> {
            position - self.body.get().origin
        }

        #[cfg(test)]
        pub(super) fn frame(&self) -> Option<&Arc<RenderImage>> {
            self.frame.as_ref()
        }

        #[cfg(test)]
        pub(super) fn url(&self) -> Option<String> {
            self.page.as_ref().and_then(Page::url)
        }

        #[cfg(test)]
        pub(super) fn body_bounds(&self) -> Bounds<Pixels> {
            self.body.get()
        }

        #[cfg(test)]
        pub(super) fn loading(&self) -> Option<bool> {
            self.page.as_ref().map(|_| self.loading)
        }

        #[cfg(test)]
        pub(super) fn engine_failure(&self) -> Option<String> {
            self.failure.as_ref().map(|reason| reason.to_string())
        }

        fn mouse_down(
            &mut self,
            event: &MouseDownEvent,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            if event.button != MouseButton::Left {
                return;
            }
            self.pressed = true;
            // The body owns the keyboard while this item is active; a press
            // into the page is what makes it active.
            if !self.focus_handle.is_focused(window) {
                self.focus_handle.focus(window, cx);
            }
            let point = self.page_point(event.position);
            if let Some(page) = self.page.as_mut() {
                eprintln!("BROWSER_DEMO click at {:?}", point);
                page.pointer(Pointer::Press, 1, point);
            }
        }

        fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
            if event.button != MouseButton::Left {
                return;
            }
            self.pressed = false;
            let point = self.page_point(event.position);
            if let Some(page) = self.page.as_mut() {
                page.pointer(Pointer::Release, 1, point);
            }
            cx.notify();
        }

        fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
            if !self.pressed {
                return;
            }
            let point = self.page_point(event.position);
            if let Some(page) = self.page.as_mut() {
                page.pointer(Pointer::Motion, 0, point);
            }
            cx.notify();
        }

        fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
            let point = self.page_point(event.position);
            if let Some(page) = self.page.as_mut() {
                eprintln!("BROWSER_DEMO scroll at {:?}", point);
                page.scroll(point, event.delta);
            }
            cx.notify();
        }

        fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
            if let Some(page) = self.page.as_mut() {
                eprintln!("BROWSER_DEMO key {}", event.keystroke.key);
                if page.key(&event.keystroke) {
                    cx.notify();
                }
            }
        }

        fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
            let (can_back, can_forward) = self
                .page
                .as_ref()
                .map(|page| (page.can_go_back(), page.can_go_forward()))
                .unwrap_or((false, false));
            let address = self.url.clone().unwrap_or_default();
            let status = match (&self.page, self.loading) {
                (None, _) => self.failure.clone().unwrap_or_default(),
                (Some(_), true) => SharedString::from("Loading bundled page…"),
                (Some(_), false) => SharedString::default(),
            };
            let colors = cx.theme().colors();
            h_flex()
                .id("browser-toolbar")
                .w_full()
                .h(TOOLBAR_HEIGHT)
                .flex_none()
                .items_center()
                .gap_1()
                .px_2()
                .bg(cx.theme().styles.colors.background)
                .border_b_1()
                .border_color(colors.border)
                .child(
                    IconButton::new("browser-back", IconName::ArrowLeft)
                        .icon_size(ui::IconSize::Small)
                        .disabled(!can_back)
                        .tooltip(Tooltip::text("Back"))
                        .on_click(cx.listener(|this, _event, _window, cx| this.go_back(cx))),
                )
                .child(
                    IconButton::new("browser-forward", IconName::ArrowRight)
                        .icon_size(ui::IconSize::Small)
                        .disabled(!can_forward)
                        .tooltip(Tooltip::text("Forward"))
                        .on_click(cx.listener(|this, _event, _window, cx| this.go_forward(cx))),
                )
                .child(
                    IconButton::new("browser-reload", IconName::RotateCw)
                        .icon_size(ui::IconSize::Small)
                        .tooltip(Tooltip::text("Reload"))
                        .on_click(cx.listener(|this, _event, _window, cx| this.reload(cx))),
                )
                .child(
                    div()
                        .id("browser-address")
                        .flex_1()
                        .min_w_0()
                        .px_2()
                        .truncate()
                        .text_color(colors.text_muted)
                        .child(Label::new(address).size(LabelSize::Small)),
                )
                .when(!status.is_empty(), |toolbar| {
                    toolbar.child(
                        div()
                            .id("browser-status")
                            .flex_none()
                            .px_2()
                            .text_color(colors.text_muted)
                            .child(Label::new(status).size(LabelSize::Small)),
                    )
                })
                .child(
                    Button::new("browser-focus-editor", "Back to editor")
                        .size(ButtonSize::Compact)
                        .on_click(|_event, window, cx| {
                            window.dispatch_action(Box::new(FocusEditor), cx);
                        }),
                )
                .into_any_element()
        }
    }

    fn spawn_tick(cx: &mut Context<BrowserPanel>) -> Task<()> {
        cx.spawn(
            async move |this: WeakEntity<BrowserPanel>, cx: &mut AsyncApp| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    if this.update(cx, |panel, cx| panel.tick(cx)).is_err() {
                        break;
                    }
                }
            },
        )
    }

    impl Render for BrowserPanel {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.shown = true;
            let focus_handle = self.focus_handle.clone();
            let body = self.body.clone();
            let theme = cx.theme();

            let page_view = match (&self.frame, &self.failure) {
                (Some(frame), _) => div()
                    .size_full()
                    .child(
                        img(ImageSource::Render(frame.clone()))
                            .absolute()
                            .inset_0()
                            .object_fit(ObjectFit::Contain),
                    )
                    .into_any_element(),
                (None, Some(reason)) => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Label::new(reason.clone()).color(Color::Error))
                    .into_any_element(),
                (None, None) => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Label::new("Waiting for the first page frame…"))
                    .into_any_element(),
            };

            v_flex()
                .size_full()
                .bg(theme.styles.colors.background)
                .child(self.render_toolbar(cx))
                .child(
                    div()
                        .on_children_prepainted(move |children, _window, _cx| {
                            if let Some(bounds) = children.first() {
                                body.set(*bounds);
                            }
                        })
                        .id("browser-page")
                        .debug_selector(|| "browser-page".into())
                        .key_context("BrowserPage")
                        .track_focus(&focus_handle)
                        .flex_1()
                        .relative()
                        .overflow_hidden()
                        .bg(gpui::white())
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                            this.key_down(event, cx)
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                this.mouse_down(event, window, cx)
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseUpEvent, _window, cx| {
                                this.mouse_up(event, cx)
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                            this.mouse_move(event, cx)
                        }))
                        .on_scroll(cx.listener(|this, event: &ScrollEvent, _window, cx| {
                            this.scroll(event, cx)
                        }))
                        .occlude()
                        .child(page_view),
                )
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::BrowserPanel;

/// Put the engine's environment requirement in place before the first page opens.
#[cfg(target_os = "linux")]
pub use engine::prepare_environment;

/// The Browser panel where no browser engine is compiled in: the item still
/// opens and keeps its place in the workspace, and says why it has no page.
#[cfg(not(target_os = "linux"))]
pub struct BrowserPanel {
    focus_handle: FocusHandle,
}

#[cfg(not(target_os = "linux"))]
impl BrowserPanel {
    pub fn new(
        _workspace: &Workspace,
        _window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        cx.new(|cx| Self {
            focus_handle: cx.focus_handle(),
        })
    }
}

#[cfg(not(target_os = "linux"))]
impl Render for BrowserPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .bg(cx.theme().styles.colors.background)
            .child(Label::new(
                "The Browser panel has no browser engine on this platform.",
            ))
    }
}

impl EventEmitter<ItemEvent> for BrowserPanel {}

hkask_steer::center_pane_panel_impls! {
    panel = BrowserPanel,
    serialized_kind = "BrowserPanel",
    tab_title = |_this: &BrowserPanel| -> gpui::SharedString { "Browser".into() },
    tab_icon = Icon::new(IconName::Public).color(Color::Muted),
    telemetry = None,
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
