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
struct Running {
    engine: Arc<linux::LinuxEngine>,
    host: Rc<host_loop::TableLoop>,
}

#[cfg(target_os = "linux")]
impl Running {
    fn release(&mut self) {
        self.engine.stop();
        let cancelled =
            ardia_engine::abi::cancel_host_replies() + ardia_engine::abi::cancel_service_replies();
        if cancelled > 0 {
            log::info!("{cancelled} engine calls were still waiting when the app stopped");
        }
        self.host.stop();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        if catch_unwind(AssertUnwindSafe(|| self.release())).is_err() {
            log::error!("the Ardia engine host panicked while releasing its resources");
        }
    }
}

#[cfg(not(target_os = "linux"))]
struct Running;

const _: ArdiaAppStartFn = ArdiaAppStart;
const _: ArdiaAppStopFn = ArdiaAppStop;
const _: ArdiaAppStartFailureTextFn = ArdiaAppStartFailureText;

fn remember_failure(text: &str) {
    let clean: String = text.chars().filter(|c| *c != '\0').collect();
    log::error!("the app refused to start: {clean}");
    let narrow: &'static CStr =
        Box::leak(CString::new(clean).unwrap_or_default().into_boxed_c_str());
    if let Ok(mut slot) = FAILURE.lock() {
        *slot = Some(narrow);
    }
}

fn refuse(code: i32, text: &str) -> i32 {
    remember_failure(text);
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
        Ok(Err(problem)) => refuse(START_REFUSED, &format!("{problem:#}")),
        Err(_) => refuse(START_PANICKED, "the app panicked while it started"),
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
#[allow(clippy::arc_with_non_send_sync)]
unsafe fn start(api: *const ArdiaEngineApi) -> anyhow::Result<()> {
    let table = unsafe { ArdiaEngineApi::read(api) }?;
    let host = host_loop::TableLoop::from_table(&table)?;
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
    let engine = Arc::new(unsafe { linux::from_api(api) }?);
    // Install the owner before any fallible setup after engine launch. Every
    // later `?` drops it, so startup failures cannot leak the engine or host
    // loop; the successful path moves it into RUNNING for ArdiaAppStop.
    let running = Running {
        engine: engine.clone(),
        host,
    };

    let data_dir = paths::data_dir().join("ardia-browser");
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
        engine_for_ui,
        CoordinatorConfig {
            data_dir: Some(data_dir),
            ..CoordinatorConfig::default()
        },
    );
    let (wakes_tx, wakes_rx) = futures::channel::mpsc::unbounded();
    coordinator.set_waker(move || {
        let _ = wakes_tx.unbounded_send(());
    });
    coordinator.start();
    // The coordinator owns the waker, which owns the sender. A strong
    // coordinator reference in the pump would keep that sender alive for as
    // long as the task runs, so the channel would never close and the pump
    // could not finish after the app drops.
    let coordinator_for_pump = Arc::downgrade(&coordinator);
    let host_ui: Arc<dyn UiHost> = coordinator;
    let browser = ardia_browser::ArdiaBrowserHost::new(host_ui, window_id);

    zed::run_hosted(app, browser);
    let mut wakes_rx = wakes_rx;
    let hosted = zed::with_hosted_app(move |cx| {
        cx.spawn(async move |_cx| {
            use futures::StreamExt as _;
            while wakes_rx.next().await.is_some() {
                let Some(coordinator) = coordinator_for_pump.upgrade() else {
                    break;
                };
                coordinator.pump();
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

fn tear_down() {
    stop_hosted();
    let running = RUNNING.with(|slot| slot.try_borrow_mut().ok().and_then(|mut slot| slot.take()));
    drop(running);
}
