//! Host adapter for Ardia's browser UI inside zed-kask (D144).
//!
//! The browser surface itself is Ardia's `BrowserWindowView`; this crate does
//! not reimplement the browser, toolbar, engine, or input forwarding.
//!
//! ## Reference Model Boundary
//!
//! **Project-local design** (`DIAG-ARCH-GPUI-ARDIA-001` in `DIAGRAMS_INDEX.md`:
//! no published embedded-browser UI-host reference model is held in
//! `zk-ref-open`). Isolating Ardia's `UiHost` / `BrowserWindowView` seam from
//! Zed workspace items is constrained by Parnas/Ousterhout deep-module
//! information hiding (`zk-ref-open`: `ousterhout-posd-deep-modules.md`).

use std::sync::Arc;

use anyhow::{Context as _, anyhow};

mod murmur;

#[cfg(target_os = "linux")]
use ardia_app::coordinator::AppCoordinator;
use ardia_app::coordinator::SettingsOpenEffect;
use ardia_engine::{BrowserEngine, EngineTabId};
use ardia_state::{Action, WindowId, windows::WindowKind};
use ardia_ui::window::browser_window::BrowserWindowViewEvent;
use ardia_ui::{BrowserWindowView, UiHost};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Element, Entity,
    EventEmitter, FocusHandle, Focusable, Global, GlobalElementId, InspectorElementId,
    InteractiveElement as _, IntoElement, LayoutId, ParentElement as _, Pixels, Refineable as _,
    Render, SharedString, Style, StyleRefinement, Styled, Window, actions, div,
};
use ui::IconName;
use workspace::{Item, Workspace, item::ItemEvent};

actions!(
    ardia_browser,
    [
        /// Opens a browser item if none is open, else focuses the existing one.
        OpenArdiaBrowser,
        /// Focuses an existing browser item without creating one.
        ToggleFocus,
    ]
);

fn select_embedded_data_dir(
    hkask_override: Option<&std::ffi::OsStr>,
    ardia_override: Option<&std::ffi::OsStr>,
    data_root: &std::path::Path,
    default_root: &std::path::Path,
) -> std::path::PathBuf {
    let profile_override = hkask_override
        .filter(|value| !value.is_empty())
        .or_else(|| ardia_override.filter(|value| !value.is_empty()));
    match profile_override {
        Some(value) => {
            let path = std::path::PathBuf::from(value);
            if path.is_absolute() {
                path
            } else if path
                .components()
                .any(|component| component == std::path::Component::ParentDir)
            {
                log::warn!(
                    "ignoring relative Ardia profile override '{}' with parent components; using default profile under {}",
                    path.display(),
                    data_root.display()
                );
                data_root.join("ardia-browser")
            } else {
                if data_root != default_root {
                    log::warn!(
                        "relative Ardia profile override '{}' uses default data root {}; use an absolute profile with --user-data-dir",
                        path.display(),
                        default_root.display()
                    );
                }
                default_root.join(path)
            }
        }
        None => data_root.join("ardia-browser"),
    }
}

/// The persistent profile shared by the embedded host and its MCP client.
/// `HKASK_ARDIA_DATA_DIR` then `ARDIA_DATA_DIR` override the default; accepted relative
/// overrides resolve under the default zed-kask data root used by the installer. Relative
/// overrides containing parent components are ignored in favor of the default profile.
pub fn embedded_data_dir() -> std::path::PathBuf {
    select_embedded_data_dir(
        std::env::var_os("HKASK_ARDIA_DATA_DIR").as_deref(),
        std::env::var_os("ARDIA_DATA_DIR").as_deref(),
        paths::data_dir(),
        paths::default_data_dir(),
    )
}

/// Ardia's own control-socket name under the embedded profile directory.
pub fn control_socket_path(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join(ardia_app::control_protocol::SOCKET_NAME)
}

struct ArdiaBrowserRegistered;
impl Global for ArdiaBrowserRegistered {}

/// The engine-backed Ardia host and the browser window it exposes to a pane.
#[derive(Clone)]
pub struct ArdiaBrowserHost {
    pub host: Arc<dyn UiHost>,
    pub window_id: WindowId,
    pub engine: Arc<dyn BrowserEngine>,
    #[cfg(target_os = "linux")]
    coordinator: Option<Arc<AppCoordinator>>,
}

impl ArdiaBrowserHost {
    pub fn new(host: Arc<dyn UiHost>, window_id: WindowId, engine: Arc<dyn BrowserEngine>) -> Self {
        Self {
            host,
            window_id,
            engine,
            #[cfg(target_os = "linux")]
            coordinator: None,
        }
    }

    /// Supplies the concrete coordinator used for native window attachment.
    #[cfg(target_os = "linux")]
    pub fn with_coordinator(mut self, coordinator: Arc<AppCoordinator>) -> Self {
        self.coordinator = Some(coordinator);
        self
    }

    fn for_panel(&self, cx: &mut App) -> anyhow::Result<Self> {
        if self
            .host
            .store()
            .snapshot()
            .window(self.window_id.as_str())
            .is_some()
        {
            return Ok(self.clone());
        }
        let window_id = self
            .host
            .store()
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://example.com".into()),
                frame: None,
            })
            .context("opening a fresh Ardia window")?
            .window
            .ok_or_else(|| anyhow!("the fresh Ardia window had no window ID"))?;
        let fresh = Self {
            host: self.host.clone(),
            window_id,
            engine: self.engine.clone(),
            #[cfg(target_os = "linux")]
            coordinator: self.coordinator.clone(),
        };
        cx.set_global(fresh.clone());
        Ok(fresh)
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

/// Returns the app-lifetime Ardia host when the embedded browser is available.
pub fn browser_host(cx: &App) -> Option<&ArdiaBrowserHost> {
    cx.try_global::<ArdiaBrowserHost>()
}

/// Owns the native Ardia settings popup associated with an embedded browser host.
#[derive(Default)]
pub struct ArdiaSettingsPopup {
    window: Option<AnyWindowHandle>,
}

impl ArdiaSettingsPopup {
    /// Opens or focuses Ardia's settings window, preserving any deep-link destination.
    ///
    /// # Errors
    ///
    /// Returns an error when Ardia cannot open the settings window.
    pub fn handle_open_effect(
        &mut self,
        destination: SettingsOpenEffect,
        host: Arc<dyn UiHost>,
        cx: &mut App,
    ) -> anyhow::Result<()> {
        if let Some(destination) = destination {
            ardia_ui::settings::request(destination, cx);
        }
        self.open_or_focus(host, cx)
    }

    fn open_or_focus(&mut self, host: Arc<dyn UiHost>, cx: &mut App) -> anyhow::Result<()> {
        if let Some(handle) = self.window.take()
            && ardia_ui::bring_forward_utility(handle, true, cx)
        {
            self.window = Some(handle);
            return Ok(());
        }
        self.window = Some(ardia_ui::open_settings_window(host, cx)?);
        Ok(())
    }
}

/// Routes queued settings-open requests to the native popup owned by `popup`.
#[cfg(target_os = "linux")]
pub fn pump_settings_open_effects(
    cx: &mut App,
    coordinator: &Arc<AppCoordinator>,
    popup: &mut ArdiaSettingsPopup,
) {
    for destination in coordinator.take_settings_open_effects() {
        if let Err(problem) = popup.handle_open_effect(destination, coordinator.clone(), cx) {
            log::error!("could not open Ardia settings: {problem:#}");
        }
    }
}

/// Status-bar button for opening or focusing the Ardia browser panel.
pub type ArdiaBrowserPanelButton = hkask_panel_ui::PanelToggleButton<OpenArdiaBrowser>;

/// Builds the status-bar launcher for the Ardia browser panel.
pub fn panel_button() -> ArdiaBrowserPanelButton {
    hkask_panel_ui::PanelToggleButton::new(
        "ardia-browser-panel-button",
        IconName::Link,
        "Browser",
        "Toggle Browser Panel",
        OpenArdiaBrowser,
    )
}

enum BrowserContent {
    Ready(Entity<BrowserWindowView>),
    Unavailable(SharedString),
}

/// A GPUI view that hosts Ardia's browser chrome and page content.
pub struct ArdiaBrowserView {
    content: BrowserContent,
    focus_handle: FocusHandle,
    window_id: WindowId,
}

impl ArdiaBrowserView {
    /// Builds the Ardia browser view for `window_id` from the host's store.
    pub fn new(
        host: Arc<dyn UiHost>,
        window_id: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Register the containing window for engine startup and refreshes, but construct
        // the view in embedded mode so Ardia leaves host window ownership (closing and title)
        // with Zed.
        host.register_gpui_window(window_id.clone(), window.window_handle());
        let browser =
            cx.new(|cx| BrowserWindowView::new_embedded(host, window_id.clone(), window, cx));
        cx.subscribe(&browser, |_, _, event, cx| match event {
            BrowserWindowViewEvent::Close => cx.emit(ItemEvent::CloseItem),
        })
        .detach();
        Self {
            content: BrowserContent::Ready(browser),
            focus_handle: cx.focus_handle(),
            window_id,
        }
    }

    fn unavailable(window_id: WindowId, message: SharedString, cx: &mut Context<Self>) -> Self {
        Self {
            content: BrowserContent::Unavailable(message),
            focus_handle: cx.focus_handle(),
            window_id,
        }
    }

    pub fn browser(&self) -> Option<&Entity<BrowserWindowView>> {
        match &self.content {
            BrowserContent::Ready(browser) => Some(browser),
            BrowserContent::Unavailable(_) => None,
        }
    }
}

// Mirrors Ardia shell's private app_window_surface for native page attachment.
#[cfg(target_os = "linux")]
fn app_window_surface(
    window: &mut Window,
) -> Option<(ardia_engine::NativeWindowHandle, ardia_engine::Rect)> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).ok()?;
    let native: u64 = match handle.as_raw() {
        RawWindowHandle::Xlib(xlib) => xlib.window,
        RawWindowHandle::Xcb(xcb) => u64::from(xcb.window.get()),
        RawWindowHandle::Wayland(wayland) => wayland.surface.as_ptr() as usize as u64,
        _ => return None,
    };
    let size = window.viewport_size();
    Some((
        ardia_engine::NativeWindowHandle(native as usize as *mut std::ffi::c_void),
        ardia_engine::Rect::new(
            0.0,
            0.0,
            f64::from(f32::from(size.width)),
            f64::from(f32::from(size.height)),
        ),
    ))
}

// The surface is injectable because GPUI test windows deliberately report no raw handle.
#[cfg(target_os = "linux")]
fn install_browser_window_lifecycle(
    cx: &mut App,
    host: &ArdiaBrowserHost,
    surface: impl Fn(&mut Window) -> Option<(ardia_engine::NativeWindowHandle, ardia_engine::Rect)>
    + 'static,
) {
    let Some(coordinator) = host.coordinator.clone() else {
        return;
    };
    cx.observe_new::<ArdiaBrowserView>(move |view, window, _| {
        if !matches!(&view.content, BrowserContent::Ready(_)) {
            return;
        }
        let Some(window) = window else {
            return;
        };
        let Some((native, content)) = surface(window) else {
            return;
        };
        coordinator.attach_app_window(&view.window_id, native, content);
    })
    .detach();
}

impl EventEmitter<ItemEvent> for ArdiaBrowserView {}

impl Focusable for ArdiaBrowserView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for ArdiaBrowserView {
    type Event = ItemEvent;

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        "Browser".into()
    }

    fn to_item_events(event: &Self::Event, f: &mut dyn FnMut(ItemEvent)) {
        f(*event);
    }
}

struct BrowserElement {
    browser: Entity<BrowserWindowView>,
    style: StyleRefinement,
}

impl BrowserElement {
    fn new(browser: Entity<BrowserWindowView>) -> Self {
        Self {
            browser,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for BrowserElement {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Element for BrowserElement {
    type RequestLayoutState = Style;
    type PrepaintState = Option<AnyElement>;

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.refine(&self.style);
        let layout_id = window.request_layout(style.clone(), [], cx);
        (layout_id, style)
    }

    // Ardia computes layout while rendering, so use the final item origin and bounds here rather
    // than rendering the child during request_layout with the whole-window viewport.
    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let browser = self.browser.clone();
        Some(window.with_viewport_bounds(bounds, |window| {
            let mut element =
                browser.update(cx, |view, cx| view.render(window, cx).into_any_element());
            let _ = element.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
            element
        }))
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        style: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(element) = prepaint.as_mut() else {
            return;
        };
        style.paint(bounds, window, cx, |window, cx| {
            window.with_viewport_bounds(bounds, |window| element.paint(window, cx));
        });
    }
}

impl Render for ArdiaBrowserView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match &self.content {
            BrowserContent::Ready(browser) => div()
                .track_focus(&self.focus_handle)
                .size_full()
                .relative()
                .debug_selector(|| "ardia-browser-panel-content".into())
                .overflow_hidden()
                .child(BrowserElement::new(browser.clone()).size_full())
                .into_any_element(),
            BrowserContent::Unavailable(message) => div()
                .track_focus(&self.focus_handle)
                .size_full()
                .items_center()
                .justify_center()
                .child(message.clone())
                .into_any_element(),
        }
    }
}

/// Registers the shared center-pane browser actions and Murmur toolbar
/// integration for every workspace. The browser pane stays closed on startup
/// until the user explicitly opens it via `OpenArdiaBrowser` (status-bar
/// Browser button or View → Browser).
pub fn init(cx: &mut App) {
    let Some(host) = browser_host(cx).cloned() else {
        return;
    };
    if cx.try_global::<ArdiaBrowserRegistered>().is_some() {
        return;
    }
    cx.set_global(ArdiaBrowserRegistered);
    #[cfg(target_os = "linux")]
    install_browser_window_lifecycle(cx, &host, app_window_surface);
    let unavailable_window_id = host.window_id.clone();
    hkask_panel_ui::register_center_panel_actions::<ArdiaBrowserView, OpenArdiaBrowser, ToggleFocus>(
        cx,
        move |_workspace, window, cx| {
            let Some(host) = browser_host(cx).cloned() else {
                return cx.new(|cx| {
                    ArdiaBrowserView::unavailable(
                        unavailable_window_id.clone(),
                        "Browser unavailable: the browser host is gone".into(),
                        cx,
                    )
                });
            };
            build_browser_view(&host, window, cx)
        },
    );
    cx.observe_new(|workspace: &mut Workspace, _window, _cx| {
        workspace.register_action(|workspace, action: &murmur::MurmurArdiaPage, window, cx| {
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

fn build_browser_view(
    host: &ArdiaBrowserHost,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Entity<ArdiaBrowserView> {
    cx.new(|cx| match host.for_panel(cx) {
        Ok(host) => ArdiaBrowserView::new(host.host, host.window_id, window, cx),
        Err(error) => ArdiaBrowserView::unavailable(
            host.window_id.clone(),
            format!("Browser unavailable: {error:#}").into(),
            cx,
        ),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
    use ardia_engine::desktop::{DesktopEngine, DesktopTransport, Done, Sink};
    use ardia_engine::{
        BrowserEngine, EngineBackend, EngineResult, MockBrowserEngine, NativeWindowHandle,
        Rect as EngineRect,
    };
    use ardia_state::ids::IdGen;
    use ardia_state::settings::{SettingsPatch, WindowButtons};
    use ardia_state::windows::WindowKind;
    use ardia_state::{Action, BrowserStore};
    use ardia_ui::{HostCall, MockUiHost, WindowCorner};
    use gpui::{TestAppContext, VisualTestContext};
    use serde_json::{Value, json};
    use workspace::{ItemHandle as _, MultiWorkspace};

    use super::*;

    #[test]
    fn embedded_control_socket_uses_the_shared_profile_and_ardia_name() {
        let data_dir = std::path::Path::new("/tmp/zed profile");
        assert_eq!(
            control_socket_path(data_dir),
            data_dir.join(ardia_app::control_protocol::SOCKET_NAME)
        );
        assert!(
            select_embedded_data_dir(None, None, data_dir, data_dir).ends_with("ardia-browser")
        );
    }

    #[test]
    fn embedded_profile_prefers_hkask_then_ardia_overrides() {
        let root = std::path::Path::new("/tmp/zed-kask");
        assert_eq!(
            select_embedded_data_dir(
                Some(std::ffi::OsStr::new("/tmp/hkask-profile")),
                Some(std::ffi::OsStr::new("/tmp/ardia-profile")),
                root,
                root,
            ),
            std::path::PathBuf::from("/tmp/hkask-profile")
        );
        assert_eq!(
            select_embedded_data_dir(
                None,
                Some(std::ffi::OsStr::new("/tmp/ardia-profile")),
                root,
                root,
            ),
            std::path::PathBuf::from("/tmp/ardia-profile")
        );
    }

    #[test]
    fn embedded_profile_resolves_relative_overrides_under_the_default_data_root() {
        let root = std::path::Path::new("/tmp/zed-kask");
        assert_eq!(
            select_embedded_data_dir(
                None,
                Some(std::ffi::OsStr::new("relative-profile")),
                root,
                root,
            ),
            root.join("relative-profile")
        );
    }

    #[test]
    fn embedded_profile_rejects_parent_components_in_relative_overrides() {
        let root = std::path::Path::new("/tmp/zed-kask");
        assert_eq!(
            select_embedded_data_dir(None, Some(std::ffi::OsStr::new("../escape")), root, root,),
            root.join("ardia-browser")
        );
    }

    #[test]
    fn embedded_profile_relative_override_uses_default_root_with_custom_active_root() {
        let active_root = std::path::Path::new("/tmp/custom-root");
        let default_root = std::path::Path::new("/tmp/default-root");
        assert_eq!(
            select_embedded_data_dir(
                None,
                Some(std::ffi::OsStr::new("relative-profile")),
                active_root,
                default_root,
            ),
            default_root.join("relative-profile")
        );
    }

    #[test]
    fn embedded_profile_ignores_empty_overrides() {
        let root = std::path::Path::new("/tmp/zed-kask");
        assert_eq!(
            select_embedded_data_dir(Some(std::ffi::OsStr::new("")), None, root, root),
            root.join("ardia-browser")
        );
    }

    struct RecordingTransport {
        attached: Arc<Mutex<Vec<u64>>>,
    }

    impl DesktopTransport for RecordingTransport {
        fn backend(&self) -> EngineBackend {
            EngineBackend::Linux
        }

        fn has_host_calls(&self) -> bool {
            true
        }

        fn host_call(&self, _verb: &str, _args: &Value, _window: u64, done: Done) {
            done(Ok(json!({ "ok": true })));
        }

        fn install_sink(&self, _sink: Sink) -> EngineResult<()> {
            Ok(())
        }

        fn abandon_host_calls(&self) {}

        fn cancel_service_calls(&self) {}

        fn attach_surface(&self, window_handle: u64) -> EngineResult<()> {
            self.attached
                .lock()
                .expect("attach log")
                .push(window_handle);
            Ok(())
        }
    }

    fn test_store() -> (Arc<BrowserStore>, WindowId) {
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
        (store, window_id)
    }

    fn test_host() -> (Arc<dyn UiHost>, WindowId, Arc<dyn BrowserEngine>) {
        let (store, window_id) = test_store();
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::new());
        let host: Arc<dyn UiHost> =
            AppCoordinator::new(store, engine.clone(), CoordinatorConfig::default());
        (host, window_id, engine)
    }

    fn init_settings_test(cx: &mut TestAppContext) {
        cx.update(|cx| {
            ardia_ui::bind_global_keybindings(cx);
            let settings_store = settings::SettingsStore::test(cx);
            cx.set_global(settings_store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        });
    }

    fn test_slot_host() -> (Arc<MockUiHost>, WindowId, Arc<dyn BrowserEngine>) {
        let (coordinator, window_id, engine) = test_host();
        coordinator
            .store()
            .dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("windowButtons", "native"),
                from_sync: false,
            })
            .expect("use client window decorations for the native-area regression");
        assert_eq!(
            coordinator.store().snapshot().settings.window_buttons,
            WindowButtons::Native
        );
        let host = MockUiHost::new(coordinator.store().clone());
        host.enable_page_slots();
        host.set_window_corner(Some(WindowCorner::same(8.0)));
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
    fn settings_popup_reuse_close_and_reopen_preserve_the_browser_window(cx: &mut TestAppContext) {
        init_settings_test(cx);
        let (host, window_id, _engine) = test_host();
        let (browser, cx) = cx.add_window_view(|window, cx| {
            ArdiaBrowserView::new(host.clone(), window_id, window, cx)
        });
        let mut popup = ArdiaSettingsPopup::default();

        cx.update(|_, cx| popup.handle_open_effect(None, host.clone(), cx))
            .expect("open the settings popup");
        cx.run_until_parked();
        assert_eq!(cx.cx.windows().len(), 2);
        let first_popup = popup.window.expect("the first popup").window_id();

        cx.update(|_, cx| popup.handle_open_effect(None, host.clone(), cx))
            .expect("focus the existing settings popup");
        cx.run_until_parked();
        assert_eq!(cx.cx.windows().len(), 2);
        assert_eq!(
            popup.window.expect("the reused popup").window_id(),
            first_popup
        );

        cx.update(|_, cx| {
            popup
                .window
                .take()
                .expect("the popup to close")
                .update(cx, |_, window, _| window.remove_window())
        })
        .expect("close only the settings popup");
        cx.run_until_parked();
        assert_eq!(cx.cx.windows().len(), 1);
        browser.read_with(cx, |view, _| assert!(view.browser().is_some()));

        cx.update(|_, cx| popup.handle_open_effect(None, host.clone(), cx))
            .expect("reopen the settings popup");
        cx.run_until_parked();
        assert_eq!(cx.cx.windows().len(), 2);
        assert_ne!(
            popup.window.expect("the replacement popup").window_id(),
            first_popup
        );
    }

    #[gpui::test]
    fn coordinator_settings_open_effect_reaches_the_native_popup(cx: &mut TestAppContext) {
        init_settings_test(cx);
        let (store, window_id) = test_store();
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::new());
        let coordinator = AppCoordinator::new(store, engine, CoordinatorConfig::default());
        let (browser, cx) = cx.add_window_view(|window, cx| {
            ArdiaBrowserView::new(coordinator.clone(), window_id, window, cx)
        });
        let mut popup = ArdiaSettingsPopup::default();
        coordinator
            .run_command("openSettings", None)
            .expect("queue the settings-open effect");

        cx.update(|_, cx| pump_settings_open_effects(cx, &coordinator, &mut popup));
        cx.run_until_parked();

        assert_eq!(cx.cx.windows().len(), 2);
        assert!(coordinator.take_settings_open_effects().is_empty());
        browser.read_with(cx, |view, _| assert!(view.browser().is_some()));
    }

    #[gpui::test]
    fn browser_view_registers_its_containing_window_with_the_host(cx: &mut TestAppContext) {
        let (coordinator, window_id, _engine) = test_host();
        let host = MockUiHost::new(coordinator.store().clone());
        let (_view, _cx) = cx.add_window_view(|window, cx| {
            ArdiaBrowserView::new(host.clone(), window_id.clone(), window, cx)
        });
        assert!(
            host.calls().contains(&HostCall::Register(window_id)),
            "the panel must register its containing GPUI window with Ardia"
        );
    }

    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn browser_view_attaches_after_containing_window_registration(cx: &mut TestAppContext) {
        let attached = Arc::new(Mutex::new(Vec::new()));
        // DesktopEngine is thread-affine by design; this regression stays on the GPUI test thread.
        #[allow(clippy::arc_with_non_send_sync)]
        let engine: Arc<dyn BrowserEngine> = Arc::new(
            DesktopEngine::new(RecordingTransport {
                attached: attached.clone(),
            })
            .expect("recording desktop engine"),
        );
        let (store, window_id) = test_store();
        let coordinator = AppCoordinator::new(store, engine.clone(), CoordinatorConfig::default());
        let ui_host: Arc<dyn UiHost> = coordinator.clone();
        let host = ArdiaBrowserHost::new(ui_host.clone(), window_id.clone(), engine)
            .with_coordinator(coordinator.clone());
        let surface_coordinator = coordinator.clone();
        let surface_window = window_id.clone();
        cx.update(|cx| {
            install_browser_window_lifecycle(cx, &host, move |_| {
                surface_coordinator.gpui_window(&surface_window)?;
                Some((
                    NativeWindowHandle(0x5000 as *mut std::ffi::c_void),
                    EngineRect::new(0.0, 0.0, 800.0, 600.0),
                ))
            });
        });
        let (_view, _cx) = cx.add_window_view(|window, cx| {
            ArdiaBrowserView::new(ui_host, window_id.clone(), window, cx)
        });
        assert!(
            coordinator.engine_window(&window_id).is_some(),
            "the containing window must be attached after registration"
        );
        assert_eq!(
            *attached.lock().expect("attach log"),
            vec![0x5000],
            "the native containing-window handle must reach the engine"
        );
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
    fn browser_host_tracks_global_availability(cx: &mut TestAppContext) {
        cx.update(|cx| assert!(browser_host(cx).is_none()));
        let (host, window_id, engine) = test_host();
        cx.update(|cx| {
            cx.set_global(ArdiaBrowserHost::new(host, window_id, engine));
            assert!(browser_host(cx).is_some());
        });
    }

    #[gpui::test]
    async fn open_ardia_browser_activates_existing_item_across_splits(cx: &mut TestAppContext) {
        let (host, window_id, engine) = test_host();
        cx.update(|cx| {
            let settings_store = settings::SettingsStore::test(cx);
            cx.set_global(settings_store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            cx.set_global(ArdiaBrowserHost::new(host, window_id, engine));
            init(cx);
        });
        let fake_fs = fs::FakeFs::new(cx.executor());
        let project = project::Project::test(fake_fs, [], cx).await;
        // MultiWorkspace::render attaches Workspace::actions; bare Workspace::test_new does not.
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let workspace = window
            .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
            .expect("inner workspace");
        cx.run_until_parked();
        cx.refresh().expect("refresh workspace before opening");
        cx.dispatch_action(OpenArdiaBrowser);
        cx.run_until_parked();

        let (original_pane, browser_pane) = workspace.update_in(cx, |workspace, window, cx| {
            let browser = workspace
                .item_of_type::<ArdiaBrowserView>(cx)
                .expect("opened browser item");
            let original_pane = workspace.active_pane().clone();
            workspace.split_and_move(
                original_pane.clone(),
                workspace::SplitDirection::Right,
                window,
                cx,
            );
            let browser_pane = workspace
                .panes()
                .iter()
                .find(|pane| {
                    pane.read(cx)
                        .items_of_type::<ArdiaBrowserView>()
                        .next()
                        .is_some()
                })
                .expect("pane containing the browser")
                .clone();
            assert!(original_pane != browser_pane);
            assert_eq!(
                browser.item_id(),
                browser_pane
                    .read(cx)
                    .active_item()
                    .expect("active browser")
                    .item_id()
            );
            window.focus(&original_pane.focus_handle(cx), cx);
            (original_pane, browser_pane)
        });
        cx.run_until_parked();
        cx.refresh().expect("refresh workspace before dispatch");
        cx.dispatch_action(OpenArdiaBrowser);
        cx.run_until_parked();

        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.items_of_type::<ArdiaBrowserView>(cx).count(), 1);
            assert!(workspace.active_pane() != &original_pane);
            assert_eq!(workspace.active_pane(), &browser_pane);
            assert_eq!(
                workspace.active_item(cx).expect("active browser").item_id(),
                workspace
                    .item_of_type::<ArdiaBrowserView>(cx)
                    .expect("browser item")
                    .item_id()
            );
        });
    }

    #[gpui::test]
    async fn ardia_window_close_and_reopen_preserve_the_containing_window(cx: &mut TestAppContext) {
        let (host, window_id, engine) = test_host();
        let store = host.store().clone();
        cx.update(|cx| {
            let settings_store = settings::SettingsStore::test(cx);
            cx.set_global(settings_store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            cx.set_global(ArdiaBrowserHost::new(host, window_id.clone(), engine));
            init(cx);
        });
        let fake_fs = fs::FakeFs::new(cx.executor());
        let project = project::Project::test(fake_fs, [], cx).await;
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let workspace = window
            .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
            .expect("inner workspace");
        cx.run_until_parked();
        cx.refresh().expect("refresh workspace before opening");
        cx.dispatch_action(OpenArdiaBrowser);
        cx.run_until_parked();

        workspace.update_in(cx, |workspace, window, cx| {
            let welcome = cx.new(|cx| {
                workspace::welcome::WelcomePage::new(workspace.weak_handle(), false, window, cx)
            });
            workspace.add_item_to_active_pane(Box::new(welcome), None, true, window, cx);
        });
        assert_eq!(
            workspace.read_with(cx, |workspace, cx| workspace
                .items_of_type::<ArdiaBrowserView>(cx)
                .count()),
            1
        );

        store
            .dispatch(Action::CloseWindow {
                window: window_id.clone(),
            })
            .expect("close the Ardia window");
        cx.run_until_parked();

        assert_eq!(
            cx.cx.windows().len(),
            1,
            "closing the Ardia window must not close the containing Zed window"
        );
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.items_of_type::<ArdiaBrowserView>(cx).count(), 0);
        });

        cx.dispatch_action(OpenArdiaBrowser);
        cx.run_until_parked();

        assert_eq!(
            cx.cx.windows().len(),
            1,
            "reopening Browser must not close the containing Zed window"
        );
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.items_of_type::<ArdiaBrowserView>(cx).count(), 1);
        });
        let snapshot = store.snapshot();
        assert!(snapshot.window(window_id.as_str()).is_none());
        assert_eq!(snapshot.window_order.len(), 1);
        let replacement_window_id = snapshot.window_order[0].clone();
        assert_ne!(replacement_window_id, window_id);

        let close = workspace.update_in(cx, |workspace, window, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.close_active_item(&workspace::CloseActiveItem::default(), window, cx)
            })
        });
        close.await.expect("close only the browser panel item");
        cx.run_until_parked();

        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.items_of_type::<ArdiaBrowserView>(cx).count(), 0);
        });
        assert_eq!(
            store.snapshot().window_order.to_vec(),
            vec![replacement_window_id.clone()],
            "closing the panel item must not close its Ardia window"
        );

        cx.dispatch_action(OpenArdiaBrowser);
        cx.run_until_parked();

        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.items_of_type::<ArdiaBrowserView>(cx).count(), 1);
        });
        let snapshot = store.snapshot();
        assert_eq!(
            snapshot.window_order.to_vec(),
            vec![replacement_window_id.clone()],
            "reopening the panel must reuse the replacement Ardia window"
        );
        assert!(snapshot.window(replacement_window_id.as_str()).is_some());
    }

    #[gpui::test]
    async fn embedded_browser_preserves_containing_window_title(cx: &mut TestAppContext) {
        let (host, window_id, _engine) = test_host();
        let store = host.store().clone();
        let tab_id = store
            .snapshot()
            .window(window_id.as_str())
            .and_then(|window| window.active_tab().cloned())
            .expect("active tab");
        store
            .dispatch(Action::UpdatePage {
                tab: tab_id.clone(),
                update: ardia_state::PageUpdate {
                    title: Some("Example Domain".into()),
                    ..Default::default()
                },
            })
            .expect("set browser tab title");

        init_settings_test(cx);
        let window = cx.add_window(|window, cx| {
            window.set_window_title("zed-kask — workspace");
            ArdiaBrowserView::new(host, window_id, window, cx)
        });
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();

        assert_eq!(
            cx.window_title().as_deref(),
            Some("zed-kask — workspace"),
            "embedded browser must not overwrite the containing Zed window title"
        );
        let browser_title = window
            .read_with(cx, |view, cx| {
                view.browser()
                    .expect("ready browser")
                    .read(cx)
                    .title()
                    .to_string()
            })
            .expect("read browser title");
        assert_eq!(browser_title, "Example Domain");

        store
            .dispatch(Action::UpdatePage {
                tab: tab_id,
                update: ardia_state::PageUpdate {
                    title: Some("Second Page".into()),
                    ..Default::default()
                },
            })
            .expect("update browser tab title after mount");
        cx.run_until_parked();

        assert_eq!(
            cx.window_title().as_deref(),
            Some("zed-kask — workspace"),
            "live page title updates must not overwrite the containing Zed window title"
        );
        let updated_browser_title = window
            .read_with(cx, |view, cx| {
                view.browser()
                    .expect("ready browser")
                    .read(cx)
                    .title()
                    .to_string()
            })
            .expect("read updated browser title");
        assert_eq!(updated_browser_title, "Second Page");
    }

    #[gpui::test]
    async fn toggle_focus_does_not_create_browser_item(cx: &mut TestAppContext) {
        let (host, window_id, engine) = test_host();
        cx.update(|cx| {
            let settings_store = settings::SettingsStore::test(cx);
            cx.set_global(settings_store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            cx.set_global(ArdiaBrowserHost::new(host, window_id, engine));
            init(cx);
        });
        let fake_fs = fs::FakeFs::new(cx.executor());
        let project = project::Project::test(fake_fs, [], cx).await;
        let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        let workspace = window
            .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
            .expect("inner workspace");
        cx.run_until_parked();

        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.active_pane().read(cx).items_len(), 0);
        });
        cx.refresh().expect("refresh workspace before dispatch");
        cx.dispatch_action(ToggleFocus);
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.active_pane().read(cx).items_len(), 0);
        });
    }

    fn assert_browser_layout_bounds(
        cx: &mut VisualTestContext,
        workspace: &Entity<Workspace>,
        pane: &Entity<workspace::Pane>,
        host: &MockUiHost,
    ) {
        let content_bounds = cx
            .debug_bounds("ardia-browser-panel-content")
            .expect("rendered browser content bounds");
        let pane_width = workspace.read_with(cx, |workspace, _| {
            workspace
                .bounding_box_for_pane(pane)
                .expect("browser pane bounds")
                .size
                .width
        });
        assert!(
            (f32::from(content_bounds.size.width) - f32::from(pane_width)).abs() < 0.01,
            "independent width oracles disagree: content {} vs pane {}",
            f32::from(content_bounds.size.width),
            f32::from(pane_width),
        );
        let browser = workspace.read_with(cx, |workspace, cx| {
            workspace
                .item_of_type::<ArdiaBrowserView>(cx)
                .expect("browser item")
        });
        let layout = browser.read_with(cx, |view, cx| {
            view.browser()
                .expect("browser content")
                .read(cx)
                .chrome_layout()
                .expect("computed browser layout")
        });
        assert!(
            (layout.width - f32::from(pane_width)).abs() < 0.01,
            "browser layout width {} must track pane width {}",
            layout.width,
            f32::from(pane_width),
        );
        assert!(
            (layout.height - f32::from(content_bounds.size.height)).abs() < 0.01,
            "browser layout height {} must track item content height {}",
            layout.height,
            f32::from(content_bounds.size.height),
        );
        let page = layout.page();
        assert!(
            page.x >= -0.01
                && page.y >= -0.01
                && page.x + page.w <= layout.width + 0.01
                && page.y + page.h <= layout.height + 0.01,
            "page rectangle {page:?} escapes browser layout {}x{}",
            layout.width,
            layout.height,
        );
        let page_bounds = cx.debug_bounds("page").expect("rendered Ardia page bounds");
        let expected_origin =
            content_bounds.origin + gpui::point(gpui::px(page.x), gpui::px(page.y));
        assert!(
            (f32::from(page_bounds.origin.x) - f32::from(expected_origin.x)).abs() < 0.01
                && (f32::from(page_bounds.origin.y) - f32::from(expected_origin.y)).abs() < 0.01,
            "rendered page origin {:?} must be host content origin {:?} plus page offset {},{}",
            page_bounds.origin,
            content_bounds.origin,
            page.x,
            page.y,
        );
        assert!(
            (f32::from(page_bounds.size.width) - page.w).abs() < 0.01
                && (f32::from(page_bounds.size.height) - page.h).abs() < 0.01,
            "rendered page size {:?} must match laid-out page size {}x{}",
            page_bounds.size,
            page.w,
            page.h,
        );
        let frames = host.measured_page_slots();
        assert_eq!(
            frames.len(),
            1,
            "the embedded native page must produce one host-measured slot, got {frames:?}"
        );
        let (_, frame) = &frames[0];
        let scale = cx.update(|window, _| window.scale_factor());
        let expected_x = f64::from(f32::from(page_bounds.origin.x) * scale);
        let expected_y = f64::from(f32::from(page_bounds.origin.y) * scale);
        assert!(
            (frame.x - expected_x).abs() <= 1.0 && (frame.y - expected_y).abs() <= 1.0,
            "native slot origin ({},{}) must match rendered page origin ({expected_x},{expected_y}) within device-pixel rounding; page bounds {page_bounds:?}, slot {frame:?}",
            frame.x,
            frame.y,
        );
    }

    fn assert_native_page_hit_test(
        cx: &mut VisualTestContext,
        window: gpui::AnyWindowHandle,
    ) -> gpui::NativeViewId {
        let page = cx.debug_bounds("page").expect("rendered Ardia page");
        let center = page.center();
        let region_takes = cx.update(|window, _| window.native_view_input_region_takes(center));
        assert!(
            region_takes,
            "the native input region must take input at the rendered page center {center:?}"
        );

        let native_id = cx
            .cx
            .hit_test_native_view(window, center)
            .expect("the native page must receive input at its rendered center");
        let outside = gpui::point(gpui::px(1.0), gpui::px(1.0));
        assert!(
            cx.cx.hit_test_native_view(window, outside).is_none(),
            "input outside the panel must not reach the native page at {outside:?}"
        );
        native_id
    }

    #[gpui::test]
    async fn browser_layout_and_native_hit_testing_track_center_pane_bounds_across_resizes(
        cx: &mut TestAppContext,
    ) {
        let (host, window_id, engine) = test_slot_host();
        let tab = host
            .store()
            .snapshot()
            .active_tab(window_id.as_str())
            .expect("an active tab")
            .id
            .clone();
        let raw = std::ptr::NonNull::<u32>::dangling().as_ptr() as usize;
        host.set_native_views(
            tab,
            Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
            None,
        );
        cx.update(|cx| {
            let settings_store = settings::SettingsStore::test(cx);
            cx.set_global(settings_store);
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            cx.set_global(ArdiaBrowserHost::new(host.clone(), window_id, engine));
            init(cx);
        });
        let fake_fs = fs::FakeFs::new(cx.executor());
        let project = project::Project::test(fake_fs, [], cx).await;
        let window = cx.add_window(|window, cx| {
            window.request_decorations(gpui::WindowDecorations::Client);
            MultiWorkspace::test_new(project, window, cx)
        });
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(gpui::size(gpui::px(1200.0), gpui::px(800.0)));
        cx.run_until_parked();
        cx.refresh().expect("refresh workspace before opening");
        cx.dispatch_action(OpenArdiaBrowser);
        cx.run_until_parked();
        let workspace = window
            .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
            .expect("inner workspace");
        let native_id = assert_native_page_hit_test(cx, window.into());
        let page_center = cx
            .debug_bounds("page")
            .expect("rendered Ardia page")
            .center();
        cx.simulate_event(gpui::FileDropEvent::Entered {
            position: page_center,
            paths: gpui::ExternalPaths::default(),
        });
        assert!(
            cx.cx
                .hit_test_native_view(window.into(), page_center)
                .is_none(),
            "the active drop target must cover the native page during a drag"
        );
        cx.simulate_event(gpui::FileDropEvent::Exited);
        assert_eq!(assert_native_page_hit_test(cx, window.into()), native_id);

        let browser_pane = workspace.update_in(cx, |workspace, window, cx| {
            let original_pane = workspace.active_pane().clone();
            workspace.split_and_move(original_pane, workspace::SplitDirection::Right, window, cx);
            workspace
                .panes()
                .iter()
                .find(|pane| {
                    pane.read(cx)
                        .items_of_type::<ArdiaBrowserView>()
                        .next()
                        .is_some()
                })
                .expect("pane containing the browser")
                .clone()
        });
        cx.run_until_parked();
        assert_browser_layout_bounds(cx, &workspace, &browser_pane, &host);
        assert_eq!(assert_native_page_hit_test(cx, window.into()), native_id);

        cx.simulate_resize(gpui::size(gpui::px(900.0), gpui::px(700.0)));
        cx.run_until_parked();
        assert_browser_layout_bounds(cx, &workspace, &browser_pane, &host);
        assert_eq!(assert_native_page_hit_test(cx, window.into()), native_id);

        let viewport = cx.update(|window, _| window.viewport_size());
        assert_eq!(viewport, gpui::size(gpui::px(900.0), gpui::px(700.0)));
    }

    #[gpui::test]
    async fn browser_does_not_auto_open_on_startup_and_opens_on_action(cx: &mut TestAppContext) {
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
        let first_window =
            cx.add_window(|window, cx| MultiWorkspace::test_new(first_project, window, cx));
        cx.update(init);
        let second_window =
            cx.add_window(|window, cx| MultiWorkspace::test_new(second_project, window, cx));
        let cx = &mut VisualTestContext::from_window(first_window.into(), cx);
        let first = first_window
            .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
            .expect("first inner workspace");
        let second = second_window
            .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
            .expect("second inner workspace");
        cx.run_until_parked();

        first.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.active_pane().read(cx).items_len(), 0);
        });
        second.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.active_pane().read(cx).items_len(), 0);
        });

        cx.refresh().expect("refresh first workspace before open");
        cx.dispatch_action(OpenArdiaBrowser);
        cx.run_until_parked();

        first.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.items_of_type::<ArdiaBrowserView>(cx).count(), 1);
        });
        second.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.active_pane().read(cx).items_len(), 0);
        });

        cx.dispatch_action(murmur::MurmurArdiaPage {
            tab_id: "missing-tab".into(),
        });
        cx.run_until_parked();
    }
}
