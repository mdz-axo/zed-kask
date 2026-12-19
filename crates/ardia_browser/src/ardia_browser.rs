//! Host adapter for Ardia's browser UI inside zed-kask (D144).
//!
//! The browser surface itself is Ardia's `BrowserWindowView`; this crate does
//! not reimplement the browser, toolbar, engine, or input forwarding.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

mod murmur;

use ardia_engine::{BrowserEngine, EngineTabId};
use ardia_state::WindowId;
use ardia_ui::{BrowserWindowView, UiHost};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, actions, div,
};
use workspace::{Item, Workspace};

actions!(ardia_browser, [OpenArdiaBrowser]);

struct ArdiaBrowserRegistered;
impl Global for ArdiaBrowserRegistered {}

/// The engine-backed Ardia host and the browser window it exposes to a pane.
#[derive(Clone)]
pub struct ArdiaBrowserHost {
    pub host: Arc<dyn UiHost>,
    pub window_id: WindowId,
    pub engine: Arc<dyn BrowserEngine>,
}

impl ArdiaBrowserHost {
    pub fn new(host: Arc<dyn UiHost>, window_id: WindowId, engine: Arc<dyn BrowserEngine>) -> Self {
        Self {
            host,
            window_id,
            engine,
        }
    }

    fn page_target(&self, tab_id: &str) -> Option<(String, String, EngineTabId)> {
        let state = self.host.store().snapshot();
        let tab = state.tab(tab_id)?;
        if tab.window_id != self.window_id {
            return None;
        }
        let id = tab.live.engine_tab_id.as_deref()?;
        let raw = id.strip_prefix("tab-").unwrap_or(id).parse::<u64>().ok()?;
        Some((
            tab.url.clone(),
            tab.title.clone(),
            EngineTabId::from_raw(raw)?,
        ))
    }
}

impl Global for ArdiaBrowserHost {}

/// A GPUI view that hosts Ardia's browser chrome and page content.
pub struct ArdiaBrowserView {
    browser: Entity<BrowserWindowView>,
    focus_handle: FocusHandle,
}

impl ArdiaBrowserView {
    /// Builds the Ardia browser view for `window_id` from the host's store.
    pub fn new(
        host: Arc<dyn UiHost>,
        window_id: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let browser = cx.new(|cx| BrowserWindowView::new(host, window_id, window, cx));
        Self {
            browser,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn browser(&self) -> &Entity<BrowserWindowView> {
        &self.browser
    }
}

impl EventEmitter<()> for ArdiaBrowserView {}

impl Focusable for ArdiaBrowserView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for ArdiaBrowserView {
    type Event = ();

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        "Browser".into()
    }
}

impl Render for ArdiaBrowserView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.browser.clone())
    }
}

/// Registers the center-pane browser action for every workspace. In hosted
/// mode the first window-bearing workspace also opens the browser item so the
/// engine-hosted surface is visible without a manual command.
pub fn init(cx: &mut App) {
    if cx.try_global::<ArdiaBrowserHost>().is_none()
        || cx.try_global::<ArdiaBrowserRegistered>().is_some()
    {
        return;
    }
    cx.set_global(ArdiaBrowserRegistered);
    let auto_opened = Rc::new(Cell::new(false));
    cx.observe_new(move |workspace: &mut Workspace, window, cx| {
        workspace
            .register_action(|workspace, _: &OpenArdiaBrowser, window, cx| {
                open_browser(workspace, window, cx);
            })
            .register_action(|workspace, action: &murmur::MurmurArdiaPage, window, cx| {
                let Some(host) = cx.try_global::<ArdiaBrowserHost>().cloned() else {
                    murmur::notify_error(workspace, "Murmur: the browser host is gone", cx);
                    return;
                };
                let Some((url, title, engine_tab)) = host.page_target(&action.tab_id) else {
                    murmur::notify_error(workspace, "Murmur: the page is not ready", cx);
                    return;
                };
                let Some(permit) = murmur::try_begin_capture() else {
                    murmur::notify_error(workspace, "Murmur: a capture is already running", cx);
                    return;
                };
                murmur::capture_and_insert(
                    permit,
                    host.engine.clone(),
                    engine_tab,
                    url,
                    title,
                    window,
                    cx,
                );
            });
        let Some(window) = window else {
            return;
        };
        if auto_opened.replace(true) {
            return;
        }
        open_browser(workspace, window, cx);
    })
    .detach();
    register_murmur_toolbar(cx);
}

fn register_murmur_toolbar(cx: &mut App) {
    use ardia_ui::chrome_slots::{self, Composition, SlotId};

    // The registration is intentionally app-lifetime: `SlotHandle` has no
    // Drop, and dropping it leaves the contribution in Ardia's slot table.
    let _slot = chrome_slots::register(
        chrome_slots::Contribution::new(
            "zed-kask.murmur",
            SlotId::ToolbarTrailing,
            Composition::Prepend,
            |context, _| match context.key {
                Some(tab_id) => murmur::toolbar_button(tab_id.to_owned()),
                None => div().into_any_element(),
            },
        ),
        cx,
    );
}

fn open_browser(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(host) = cx.try_global::<ArdiaBrowserHost>().cloned() else {
        return;
    };
    let view = cx.new(|cx| ArdiaBrowserView::new(host.host, host.window_id, window, cx));
    workspace.add_item_to_active_pane(Box::new(view), None, true, window, cx);
}

/// Convenience constructor for embedding Ardia's browser view in a GPUI entity.
pub fn browser_view(
    host: Arc<dyn UiHost>,
    window_id: WindowId,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ArdiaBrowserView> {
    cx.new(|cx| ArdiaBrowserView::new(host, window_id, window, cx))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;
    use ardia_state::windows::WindowKind;
    use ardia_state::{Action, BrowserStore};
    use gpui::TestAppContext;

    use super::*;

    fn test_host() -> (Arc<dyn UiHost>, WindowId, Arc<dyn BrowserEngine>) {
        let store = Arc::new(BrowserStore::in_memory(
            Default::default(),
            IdGen::with_launch("ardia-browser-test"),
        ));
        let window_id = store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://example.com".into()),
                frame: None,
            })
            .expect("open a browser window")
            .window
            .expect("the action opens a window");
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::new());
        let host: Arc<dyn UiHost> =
            AppCoordinator::new(store, engine.clone(), CoordinatorConfig::default());
        (host, window_id, engine)
    }

    #[gpui::test]
    fn ardia_browser_view_renders_in_a_test_window(cx: &mut TestAppContext) {
        let (host, window_id, _engine) = test_host();
        let (_view, cx) =
            cx.add_window_view(|window, cx| ArdiaBrowserView::new(host, window_id, window, cx));

        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
    }

    #[gpui::test]
    fn murmur_page_target_uses_the_tab_engine_id(_cx: &mut TestAppContext) {
        use ardia_state::actions::PageUpdate;

        let (host, window_id, engine) = test_host();
        let store = host.store().clone();
        let tab_id = store
            .snapshot()
            .active_tab(window_id.as_str())
            .expect("active tab")
            .id
            .clone();
        let host = ArdiaBrowserHost::new(host, window_id, engine);
        assert!(host.page_target(tab_id.as_str()).is_none());

        store
            .dispatch(Action::UpdatePage {
                tab: tab_id.clone(),
                update: PageUpdate {
                    engine_tab_id: Some(Some("tab-7".into())),
                    ..PageUpdate::default()
                },
            })
            .expect("bind the engine tab");
        let (url, _title, engine_tab) = host.page_target(tab_id.as_str()).expect("page target");
        assert_eq!(url, "https://example.com");
        assert_eq!(engine_tab.get(), 7);
    }

    #[gpui::test]
    async fn browser_auto_opens_only_in_the_first_workspace(cx: &mut TestAppContext) {
        let (host, window_id, engine) = test_host();
        cx.update(|cx| {
            let settings_store = settings::SettingsStore::test(cx);
            cx.set_global(settings_store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            cx.set_global(ArdiaBrowserHost::new(host, window_id, engine));
            init(cx);
            assert!(ardia_ui::chrome_slots::shown_for(
                ardia_ui::chrome_slots::SlotId::ToolbarTrailing,
                "ardia-browser-test",
                None
            ));
        });
        let fake_fs = fs::FakeFs::new(cx.executor());
        let first_project = project::Project::test(fake_fs.clone(), [], cx).await;
        let second_project = project::Project::test(fake_fs, [], cx).await;
        let (first, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(first_project, window, cx));
        cx.update(|_window, cx| init(cx));
        let (second, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(second_project, window, cx));
        cx.run_until_parked();

        first.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.active_pane().read(cx).items_len(), 1);
        });
        second.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.active_pane().read(cx).items_len(), 0);
        });

        cx.update(|window, cx| {
            window.dispatch_action(
                Box::new(murmur::MurmurArdiaPage {
                    tab_id: "missing-tab".into(),
                }),
                cx,
            );
        });
        cx.run_until_parked();
    }
}
