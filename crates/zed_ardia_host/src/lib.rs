//! Ardia engine app-library host for zed-kask (D144).
//!
//! On Linux the Ardia engine process loads `libardia_app.so`, resolves the
//! `ArdiaAppStart` ABI, and drives the app through its own loop. This crate
//! exports that ABI, starts zed-kask's GPUI application in embedded mode, and
//! hands it Ardia's engine/store-backed browser host.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
use ardia_engine::engine_api::{
    ARDIA_APP_ABI_VERSION, ARDIA_APP_START_OK, ArdiaAppStartFailureTextFn, ArdiaAppStartFn,
    ArdiaAppStopFn, ArdiaEngineApi,
};
use ardia_engine::{BrowserEngine, LaunchOptions, linux};
use ardia_state::persistence::session::LoadOptions;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, DataDir};
use ardia_ui::UiHost;
use gpui_platform::{attached_linux_application, wayland_shell_surfaces};
use zed::stop_hosted;

#[cfg(target_os = "linux")]
#[path = "../../../vendor/ardia/crates/ardia-app-host/src/host_loop.rs"]
mod host_loop;

pub const START_REFUSED: i32 = 1;
pub const START_PANICKED: i32 = 2;
pub const START_AGAIN: i32 = 3;

static STARTED: AtomicBool = AtomicBool::new(false);
static FAILURE: Mutex<Option<&'static CStr>> = Mutex::new(None);

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

#[cfg(target_os = "linux")]
thread_local! {
    static SETTINGS_POPUP: RefCell<ardia_browser::ArdiaSettingsPopup> =
        RefCell::new(ardia_browser::ArdiaSettingsPopup::default());
}

#[cfg(target_os = "linux")]
struct Running {
    engine: Arc<linux::LinuxEngine>,
    host: Rc<host_loop::TableLoop>,
    coordinator: RefCell<Option<Arc<AppCoordinator>>>,
}

#[cfg(target_os = "linux")]
fn catch_cleanup_step(step: &str, cleanup: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(cleanup)).is_err() {
        log::error!("the Ardia engine host panicked during cleanup step `{step}`");
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            let coordinator = self.coordinator.borrow_mut().take();
            if let Some(coordinator) = coordinator {
                catch_cleanup_step("coordinator.stop_control_socket", || {
                    coordinator.stop_control_socket();
                });
            }
            catch_cleanup_step("engine.stop", || self.engine.stop());
            catch_cleanup_step("cancel engine replies", || {
                let cancelled = ardia_engine::abi::cancel_host_replies()
                    + ardia_engine::abi::cancel_service_replies();
                if cancelled > 0 {
                    log::info!("{cancelled} engine calls were still waiting when the app stopped");
                }
            });
            catch_cleanup_step("host.stop", || self.host.stop());
        }
    }
}

#[cfg(not(target_os = "linux"))]
struct Running;

const _: ArdiaAppStartFn = ArdiaAppStart;
const _: ArdiaAppStopFn = ArdiaAppStop;
const _: ArdiaAppStartFailureTextFn = ArdiaAppStartFailureText;

fn remember_failure(text: &str) {
    const MAX_FAILURE_CHARS: usize = 4096;

    let clean: String = text
        .chars()
        .filter(|c| *c != '\0')
        .take(MAX_FAILURE_CHARS)
        .collect();
    log::error!("the app refused to start: {clean}");
    let Ok(mut slot) = FAILURE.lock() else {
        return;
    };
    // Repeated `START_AGAIN` calls report the same text; do not leak a fresh
    // C string for every repetition.
    if slot
        .as_ref()
        .is_some_and(|existing| existing.to_bytes() == clean.as_bytes())
    {
        return;
    }
    let narrow: &'static CStr =
        Box::leak(CString::new(clean).unwrap_or_default().into_boxed_c_str());
    *slot = Some(narrow);
}

fn refuse(code: i32, text: &str) -> i32 {
    remember_failure(text);
    code
}

fn fail_start(code: i32, text: &str) -> i32 {
    let code = refuse(code, text);
    if catch_unwind(tear_down).is_err() {
        log::error!("the app panicked while cleaning up a failed start");
    }
    code
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppAbiVersion() -> u32 {
    ARDIA_APP_ABI_VERSION
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppStart(api: *const ArdiaEngineApi) -> i32 {
    if STARTED.swap(true, Ordering::AcqRel) {
        return refuse(START_AGAIN, "the app was already started in this process");
    }
    match catch_unwind(AssertUnwindSafe(|| unsafe { start(api) })) {
        Ok(Ok(())) => ARDIA_APP_START_OK,
        Ok(Err(problem)) => fail_start(START_REFUSED, &format!("{problem:#}")),
        Err(_) => fail_start(START_PANICKED, "the app panicked while it started"),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppStop() {
    if catch_unwind(tear_down).is_err() {
        log::error!("the app panicked while it stopped");
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ArdiaAppStartFailureText() -> *const c_char {
    let failure = catch_unwind(|| FAILURE.lock().ok().and_then(|slot| *slot))
        .ok()
        .flatten();
    failure.map_or(c"".as_ptr(), CStr::as_ptr)
}

#[cfg(target_os = "linux")]
fn start_coordinator(
    cx: &mut gpui::App,
    coordinator: &Arc<AppCoordinator>,
    data_dir: std::path::PathBuf,
) {
    let executor = cx.foreground_executor().clone();
    coordinator.attach_spawner(move |task| executor.spawn(task).detach());
    coordinator.configure_control_socket(
        data_dir.clone(),
        Some(ardia_browser::control_socket_path(&data_dir)),
    );
    coordinator.show_windows_before_tabs();
    coordinator.start();
}

#[cfg(target_os = "linux")]
fn route_quit_effect(cx: &mut gpui::App, coordinator: &Arc<AppCoordinator>) -> bool {
    if coordinator.take_quit_effect() {
        // External quit shares the window-close path so core and MCP observers
        // run before the owned engine is asked to stop.
        cx.quit();
        true
    } else {
        false
    }
}

#[cfg(target_os = "linux")]
fn pump_coordinator(cx: &mut gpui::App, coordinator: &Arc<AppCoordinator>) {
    let report = coordinator.pump();
    if route_quit_effect(cx, coordinator) {
        return;
    }
    let mut settings_popup = SETTINGS_POPUP.with(|popup| std::mem::take(&mut *popup.borrow_mut()));
    ardia_browser::pump_settings_open_effects(cx, coordinator, &mut settings_popup);
    SETTINGS_POPUP.with(|popup| *popup.borrow_mut() = settings_popup);
    for window in report.refresh {
        let Some(handle) = coordinator.gpui_window(&window) else {
            continue;
        };
        if let Some(browser) = handle.downcast::<ardia_ui::BrowserWindowView>() {
            let _ = browser.update(cx, |view, window, cx| {
                view.sync_store(window, cx);
                window.refresh();
            });
        } else {
            let _ = handle.update(cx, |_, window, _| window.refresh());
        }
    }
}

#[cfg(target_os = "linux")]
fn engine_quit_callback(engine: Arc<dyn BrowserEngine>) -> impl Fn() {
    move || {
        if let Err(problem) = engine.quit() {
            log::warn!("the engine didn't take the quit: {problem}");
        }
    }
}

#[cfg(target_os = "linux")]
#[allow(clippy::arc_with_non_send_sync)]
unsafe fn start(api: *const ArdiaEngineApi) -> anyhow::Result<()> {
    let table = unsafe { ArdiaEngineApi::read(api) }?;
    let startup = zed::prepare_hosted_startup()?;
    let engine = Arc::new(unsafe { linux::from_api(api) }?);
    let engine_for_quit: Arc<dyn BrowserEngine> = engine.clone();
    let host = host_loop::TableLoop::from_table_with_request_quit(
        &table,
        engine_quit_callback(engine_for_quit),
    )?;
    ardia_engine::engine_api::set_wayland_shell_resolver(|surface| {
        wayland_shell_surfaces(surface).map(|shell| ardia_engine::engine_api::WaylandShell {
            surface: shell.surface.as_ptr(),
            shell_surface: shell.xdg_surface.as_ptr(),
            toplevel: shell
                .toplevel
                .map_or(std::ptr::null_mut(), std::ptr::NonNull::as_ptr),
        })
    });
    let app = attached_linux_application(host.clone())?;
    // Install the owner before engine.run_with_args and every later fallible
    // setup step. Earlier local owners drop normally on failure; every later `?`
    // drops this guard, so startup failures cannot leak the engine or host loop.
    // The successful path moves it into RUNNING for ArdiaAppStop.
    let running = Running {
        engine: engine.clone(),
        host,
        coordinator: RefCell::new(None),
    };

    let data_dir = ardia_browser::embedded_data_dir();
    std::fs::create_dir_all(&data_dir)?;
    if !engine.is_started() {
        engine.run_with_args(&LaunchOptions::new(&data_dir).to_args())?;
    }
    let (store, _report) = BrowserStore::open(DataDir::new(&data_dir), LoadOptions::default())?;
    let store = Arc::new(store);
    let window_id = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://example.com".into()),
            frame: None,
        })?
        .window
        .ok_or_else(|| anyhow::anyhow!("the browser opened no window"))?;
    let engine_for_ui: Arc<dyn BrowserEngine> = engine;
    let coordinator = AppCoordinator::new(
        store,
        engine_for_ui.clone(),
        CoordinatorConfig {
            data_dir: Some(data_dir.clone()),
            ..CoordinatorConfig::default()
        },
    );
    *running.coordinator.borrow_mut() = Some(coordinator.clone());
    let (wakes_tx, wakes_rx) = futures::channel::mpsc::unbounded();
    // Coalesce wake storms: one pending token is enough to make the pump
    // observe all work the coordinator has queued. The flag is cleared before
    // each pump so a wake raised during the pump still enqueues a token.
    let wake_pending = Arc::new(AtomicBool::new(false));
    let waker_pending = wake_pending.clone();
    coordinator.set_waker(move || {
        if !waker_pending.swap(true, Ordering::AcqRel) {
            let _ = wakes_tx.unbounded_send(());
        }
    });
    // The coordinator owns the waker, which owns the sender. A strong
    // coordinator reference in the pump would keep that sender alive for as
    // long as the task runs, so the channel would never close and the pump
    // could not finish after the app drops.
    let coordinator_for_pump = Arc::downgrade(&coordinator);
    let coordinator_for_start = coordinator.clone();
    let coordinator_for_browser = coordinator.clone();
    let host_ui: Arc<dyn UiHost> = coordinator;
    let browser = ardia_browser::ArdiaBrowserHost::new(host_ui, window_id, engine_for_ui)
        .with_coordinator(coordinator_for_browser);

    zed::run_hosted(app, browser, startup);
    let mut wakes_rx = wakes_rx;
    let hosted = zed::with_hosted_app(move |cx| {
        start_coordinator(cx, &coordinator_for_start, data_dir);
        cx.spawn(async move |cx| {
            use futures::StreamExt as _;
            while wakes_rx.next().await.is_some() {
                wake_pending.store(false, Ordering::Release);
                let Some(coordinator) = coordinator_for_pump.upgrade() else {
                    break;
                };
                cx.update(|app| pump_coordinator(app, &coordinator));
            }
        })
        .detach();
    });
    if !hosted {
        zed::stop_hosted();
        anyhow::bail!("the embedded GPUI application stopped before its browser pump was wired");
    }
    RUNNING.with_borrow_mut(|slot| {
        *slot = Some(running);
    });
    Ok(())
}

#[cfg(not(target_os = "linux"))]
unsafe fn start(_api: *const ArdiaEngineApi) -> anyhow::Result<()> {
    anyhow::bail!("the zed-kask browser host is Linux-only")
}

#[cfg(target_os = "linux")]
fn stop_coordinator(coordinator: &Arc<AppCoordinator>) {
    catch_cleanup_step("coordinator.drain_profile_writers", || {
        if !ardia_app::boot::drain_profile_writers(coordinator) {
            log::warn!("the Ardia profile writers weren't drained before the engine stopped");
        }
    });
    catch_cleanup_step("coordinator.detach_app_windows", || {
        coordinator.detach_app_windows();
    });
    catch_cleanup_step("coordinator.begin_shutdown", || {
        coordinator.begin_shutdown();
    });
}

fn tear_down() {
    let running = RUNNING.with(|slot| match slot.try_borrow_mut() {
        Ok(mut slot) => slot.take(),
        Err(error) => {
            log::error!(
                "the Ardia host state was borrowed during teardown; \
                 engine/host cleanup was skipped: {error}"
            );
            None
        }
    });
    #[cfg(target_os = "linux")]
    if let Some(running) = running.as_ref() {
        let coordinator = running.coordinator.borrow().clone();
        if let Some(coordinator) = coordinator {
            stop_coordinator(&coordinator);
        }
    }
    // Release the application as one owner rather than removing windows one by
    // one; both GPUI and zed treat last-window removal as another quit request.
    stop_hosted();
    drop(running);
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use ardia_engine::mock::{MockBrowserEngine, MockCall};

    fn test_coordinator(name: &str) -> (std::path::PathBuf, Arc<AppCoordinator>) {
        let data_dir =
            std::env::temp_dir().join(format!("zed-ardia-host-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        std::fs::create_dir_all(&data_dir).expect("create coordinator test profile");
        let (store, _) = BrowserStore::open(DataDir::new(&data_dir), LoadOptions::default())
            .expect("open coordinator test store");
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let coordinator = AppCoordinator::new(
            Arc::new(store),
            engine,
            CoordinatorConfig {
                data_dir: Some(data_dir.clone()),
                ..CoordinatorConfig::default()
            },
        );
        (data_dir, coordinator)
    }

    #[gpui::test]
    fn quit_effect_is_taken_without_draining_other_effects(cx: &mut gpui::TestAppContext) {
        let (data_dir, coordinator) = test_coordinator("quit-route");
        coordinator.start();
        coordinator.pump();
        drop(coordinator.take_effects());
        coordinator
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://example.com".into()),
                frame: None,
            })
            .expect("open unrelated browser effect");
        coordinator.quit_now();

        cx.update(|cx| {
            assert!(route_quit_effect(cx, &coordinator));
            assert!(!route_quit_effect(cx, &coordinator));
        });
        let remaining = coordinator.take_effects();
        assert!(!remaining.contains(&ardia_app::coordinator::ShellEffect::Quit));
        assert!(!remaining.is_empty(), "unrelated effects were drained");
        std::fs::remove_dir_all(data_dir).expect("remove coordinator test profile");
    }

    #[test]
    fn engine_quit_callback_requests_the_owned_engine_to_quit() {
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let quit = engine_quit_callback(engine);

        quit();

        assert!(mock.calls().contains(&MockCall::Quit));
    }
}
