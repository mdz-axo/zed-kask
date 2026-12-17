//! Browser Panel — zed-kask's browser surface in the center pane.
//!
//! The panel is a workspace item on the Media/Nostr pattern: a serializable
//! item with a status-bar button, an app-menu entry, and the shared
//! `Toggle` / `ToggleFocus` center-pane actions. Its chrome follows the Ardia
//! browser's toolbar composition (`ardia-ui/src/content/toolbar.rs`,
//! `toolbar/pane.rs`, `nav_buttons.rs`, `toolbar_menus.rs` at `9bba5d7d`):
//! one row of square navigation buttons, an address field that carries a
//! field button, and a pane menu. The panel's own control is the Murmur field
//! button — the share action the old `web_murmur` crate always meant this
//! panel to host — which puts the page into the active Curator thread as a
//! draft. Below the toolbar the page is the engine's latest frame, painted
//! through `ImageSource::Render`; the page body owns the keyboard only while
//! the item is focused.
//!
//! Reuse note: Ardia's toolbar source is Apache-2.0 (its NOTICE). Nothing is
//! copied — its state model belongs to its engine, which this panel does not
//! host — so its composition and interaction patterns are ported to this
//! tree's GPUI as local code.
//!
//! Scope: bundled fixture pages only. The engine's sandboxing is WebKitGTK's
//! own; editor-side confinement is a later increment.
//! Hover feedback is deferred with them: pointer motion reaches the page only
//! while a button is held, so a settled page is not re-captured on every
//! mouse move.

mod murmur;

#[cfg(target_os = "linux")]
mod engine;
#[cfg(target_os = "linux")]
mod fixtures;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, EventEmitter, FocusHandle, ImageSource,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, ParentElement, Pixels, Point, Render, RenderImage, ScrollEvent,
    SharedString, Styled, StyledImage, Task, Window, actions, div, img, px,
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
        /// Shares the page the operator is looking at to the active Curator
        /// thread as a draft: address, sanitized content, and the page image.
        Murmur,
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
    cx.observe_new(|workspace: &mut Workspace, _window, _cx| {
        workspace
            .register_action(|workspace: &mut Workspace, _: &FocusEditor, window, cx| {
                BrowserPanel::focus_editor(workspace, window, cx);
            })
            .register_action(|workspace: &mut Workspace, _: &Murmur, window, cx| {
                BrowserPanel::murmur_active(workspace, window, cx);
            });
    })
    .detach();
}

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui::{AnyWindowHandle, AsyncApp, ClipboardItem, WeakEntity};

    use super::*;
    use ui::{ContextMenu, DropdownMenu, DropdownStyle};

    use editor::{Editor, EditorEvent};
    use gpui::Subscription;

    use crate::engine::{EngineEvent, Page, Pointer};
    use crate::murmur::MurmurShare;

    /// How often the panel pumps the engine and lands a fresh frame.
    pub(super) const TICK: Duration = Duration::from_millis(16);

    /// The viewport the page is opened at, before the pane has painted once.
    const INITIAL_VIEWPORT: gpui::Size<Pixels> = gpui::size(px(1024.0), px(768.0));

    /// The toolbar's height above the page.
    const TOOLBAR_HEIGHT: Pixels = px(32.0);

    /// How long a notice stays in the toolbar after an action.
    const NOTICE: Duration = Duration::from_secs(4);

    /// The Browser panel on Linux: Ardia-shaped chrome above a live
    /// WebKitGTK page.
    pub struct BrowserPanel {
        pub(super) focus_handle: FocusHandle,
        workspace: WeakEntity<Workspace>,
        window: AnyWindowHandle,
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
        can_back: bool,
        can_forward: bool,
        /// A share the operator asked for, waiting for the engine's markup.
        share: Option<MurmurShare>,
        notice: Option<(SharedString, Instant)>,
        /// The address field: a single-line editor. Enter navigates.
        address: Entity<Editor>,
        /// True from the first keystroke in the address field until the next
        /// navigation, so the field shows what the operator typed, not the
        /// engine's current address.
        address_edited: bool,
        address_subscription: Subscription,
        /// The engine tick: pumps GTK and lands frames.
        tick: Option<Task<()>>,
    }

    impl BrowserPanel {
        pub fn new(
            workspace: &Workspace,
            window: &mut Window,
            cx: &mut Context<Workspace>,
        ) -> Entity<Self> {
            let workspace_handle = workspace.weak_handle();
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
                    workspace: workspace_handle,
                    window: window.window_handle(),
                    page,
                    failure,
                    frame: None,
                    body: Rc::new(Cell::new(Bounds::default())),
                    shown: false,
                    pressed: false,
                    url: Some(fixtures::HOME.into()),
                    loading: true,
                    can_back: false,
                    can_forward: false,
                    share: None,
                    notice: None,
                    address,
                    address_edited: false,
                    address_subscription,
                    tick: None,
                };
                let address = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    editor.set_text(fixtures::HOME, window, cx);
                    editor
                });
                let address_subscription = cx.subscribe(
                    &address,
                    |this: &mut Self, _address, event: &EditorEvent, _cx| {
                        if matches!(event, EditorEvent::BufferEdited) {
                            this.address_edited = true;
                        }
                    },
                );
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
                    pane.activate_item(target, true, true, window, cx);
                });
                return;
            }
            workspace.activate_next_pane(window, cx);
        }

        /// Run Murmur on the workspace's browser panel.
        pub fn murmur_active(
            workspace: &mut Workspace,
            window: &mut Window,
            cx: &mut Context<Workspace>,
        ) {
            if let Some(panel) = workspace.item_of_type::<Self>(cx) {
                panel.update(cx, |panel, cx| panel.murmur(window, cx));
            }
        }

        /// Start a share: the engine reads the page's markup; the draft is
        /// built when the read lands.
        fn murmur(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
            let Some(page) = self.page.as_mut() else {
                return;
            };
            let (url, title) = (page.url().unwrap_or_default(), page.title());
            page.request_html();
            self.share = Some(MurmurShare {
                url,
                title,
                html: String::new(),
                frame: self.frame.clone(),
            });
            cx.notify();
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

        fn copy_address(&mut self, cx: &mut Context<Self>) {
            let address = self.url.clone().unwrap_or_default();
            if !address.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(address.to_string()));
                self.show_notice("Address copied", cx);
            }
        }

        /// Navigate to the address the operator typed and confirmed with Enter.
        fn navigate(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
            let typed = self.address.read(cx).text(cx).trim().to_string();
            let Some(address) = normalize_address(&typed) else {
                self.show_notice("Enter a web address", cx);
                return;
            };
            let loaded = self.page.as_mut().map(|page| page.load(&address));
            match loaded {
                Some(Ok(())) => {
                    self.address_edited = false;
                    self.loading = true;
                    self.url = Some(address.into());
                }
                Some(Err(error)) => {
                    log::error!("browser panel: {error}");
                    self.show_notice("Only web addresses can be opened", cx);
                }
                None => self.show_notice("The browser engine is unavailable", cx),
            }
            cx.notify();
        }

        #[cfg(test)]
        pub(super) fn address_editor(&self) -> Entity<Editor> {
            self.address.clone()
        }

        fn show_notice(&mut self, text: &'static str, cx: &mut Context<Self>) {
            self.notice = Some((text.into(), Instant::now() + NOTICE));
            cx.notify();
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
                page.scroll(point, event.delta);
            }
            cx.notify();
        }

        fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
            if let Some(page) = self.page.as_mut()
                && page.key(&event.keystroke)
            {
                cx.notify();
            }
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
                        self.loading = false;
                        self.url = Some(url.into());
                        changed = true;
                    }
                }
            }
            match page.take_frame() {
                Some(Ok(frame)) => {
                    self.frame = Some(Arc::new(RenderImage::new(smallvec::SmallVec::from_const(
                        [frame],
                    ))));
                    page.frame_captured();
                    changed = true;
                }
                Some(Err(error)) => log::error!("browser panel frame failed: {error}"),
                None => {}
            }
            // The toolbar's address is whatever the engine is showing now,
            // unless the operator is typing one.
            if let Some(url) = page.url()
                && self.url.as_deref() != Some(url.as_str())
            {
                self.url = Some(url.clone().into());
                if !self.address_edited {
                    let address = self.address.clone();
                    let window = self.window;
                    window
                        .update(cx, |_, window, cx| {
                            address.update(cx, |editor, cx| editor.set_text(&url, window, cx))
                        })
                        .ok();
                }
                changed = true;
            }
            let (can_back, can_forward) = (page.can_go_back(), page.can_go_forward());
            if (can_back, can_forward) != (self.can_back, self.can_forward) {
                self.can_back = can_back;
                self.can_forward = can_forward;
                changed = true;
            }
            let markup = self.share.is_some().then(|| page.take_html()).flatten();
            if let Some((_, until)) = self.notice
                && Instant::now() >= until
            {
                self.notice = None;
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
            if let Some(markup) = markup {
                let share = self.share.take().expect("a pending share");
                match markup {
                    Ok(html) => self.share_page(MurmurShare { html, ..share }, cx),
                    Err(error) => log::error!("murmur: {error}"),
                }
                changed = true;
            }
            if changed {
                cx.notify();
            }
        }

        fn share_page(&mut self, share: MurmurShare, cx: &mut Context<Self>) {
            let workspace = self.workspace.clone();
            let shared = self.window.update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    crate::murmur::share(share, workspace, window, cx)
                })
            });
            let outcome = shared
                .map_err(|error| error.to_string())
                .and_then(|shared| shared.map_err(|error| error.to_string()))
                .and_then(|shared| shared.map_err(|error| error.to_string()));
            match outcome {
                Ok(()) => self.show_notice("Shared to the Curator as a draft", cx),
                Err(error) => log::error!("murmur: {error}"),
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
    }

    /// The address the operator typed, as a navigable address: a web URL as
    /// typed, or a host (or host and path) without a scheme, which becomes
    /// `https://`. Anything else is not an address.
    pub(super) fn normalize_address(typed: &str) -> Option<String> {
        let typed = typed.trim();
        if typed.is_empty() || typed.chars().any(char::is_whitespace) {
            return None;
        }
        if typed.contains("://") {
            return engine::is_navigable(typed).then(|| typed.to_string());
        }
        let host = typed.split('/').next()?;
        (host.contains('.') || host == "localhost").then(|| format!("https://{typed}"))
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
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                .child(self.render_toolbar(window, cx))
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

    impl BrowserPanel {
        fn render_toolbar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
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
                    IconButton::new("toolbar-back", IconName::ArrowLeft)
                        .icon_size(ui::IconSize::Small)
                        .disabled(!self.can_back)
                        .tooltip(Tooltip::text("Back"))
                        .on_click(cx.listener(|this, _event, _window, cx| this.go_back(cx))),
                )
                .child(
                    IconButton::new("toolbar-forward", IconName::ArrowRight)
                        .icon_size(ui::IconSize::Small)
                        .disabled(!self.can_forward)
                        .tooltip(Tooltip::text("Forward"))
                        .on_click(cx.listener(|this, _event, _window, cx| this.go_forward(cx))),
                )
                .child(
                    IconButton::new("toolbar-reload", IconName::RotateCw)
                        .icon_size(ui::IconSize::Small)
                        .tooltip(Tooltip::text("Reload"))
                        .on_click(cx.listener(|this, _e, _window, cx| this.reload(cx))),
                )
                .child(
                    // Ardia's address glass: the address, with its field button
                    // inside the field's trailing end.
                    h_flex()
                        .id("url-field")
                        .flex_1()
                        .min_w_0()
                        .h(px(24.0))
                        .px_2()
                        .items_center()
                        .gap_1()
                        .rounded_md()
                        .bg(colors.editor_background)
                        .border_1()
                        .border_color(colors.border)
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "enter" {
                                this.navigate(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(div().flex_1().min_w_0().child(self.address.clone()))
                        .child(
                            IconButton::new("url-murmur", IconName::SignalMedium)
                                .icon_size(ui::IconSize::Small)
                                .tooltip(Tooltip::text("Murmur — share this page to the Curator"))
                                .on_click(
                                    cx.listener(|this, _e, window, cx| this.murmur(window, cx)),
                                ),
                        ),
                )
                .child(if let Some((notice, _)) = &self.notice {
                    div()
                        .id("browser-notice")
                        .flex_none()
                        .px_2()
                        .text_color(colors.text_muted)
                        .child(Label::new(notice.clone()).size(LabelSize::Small))
                        .into_any_element()
                } else if self.loading {
                    div()
                        .id("browser-loading")
                        .flex_none()
                        .px_2()
                        .text_color(colors.text_muted)
                        .child(Label::new("Loading…").size(LabelSize::Small))
                        .into_any_element()
                } else {
                    div().into_any_element()
                })
                .child(render_pane_menu(cx.weak_entity(), window, cx))
                .into_any_element()
        }
    }

    /// Ardia's pane menu, as a dropdown over the panel's real actions.
    fn render_pane_menu(
        this: WeakEntity<BrowserPanel>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let menu = ContextMenu::build(window, cx, move |mut menu, _window, _cx| {
            menu = menu
                .entry("Share to Curator (Murmur)", None, {
                    let this = this.clone();
                    move |window, cx| {
                        this.update(cx, |panel, cx| panel.murmur(window, cx)).ok();
                    }
                })
                .separator()
                .entry("Reload", None, {
                    let this = this.clone();
                    move |_, cx| {
                        this.update(cx, |panel, cx| panel.reload(cx)).ok();
                    }
                })
                .entry("Copy address", None, {
                    let this = this.clone();
                    move |_, cx| {
                        this.update(cx, |panel, cx| panel.copy_address(cx)).ok();
                    }
                })
                .entry("Focus page", None, {
                    let this = this.clone();
                    move |window, cx| {
                        this.update(cx, |panel, cx| panel.focus_handle.focus(window, cx))
                            .ok();
                    }
                })
                .entry("Back to editor", None, |window, cx| {
                    window.dispatch_action(Box::new(FocusEditor), cx);
                });
            menu
        });
        DropdownMenu::new("toolbar-menu", SharedString::default(), menu)
            .style(DropdownStyle::Ghost)
            .trigger_icon(IconName::Ellipsis)
            .trigger_size(ButtonSize::Compact)
            .into_any_element()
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
