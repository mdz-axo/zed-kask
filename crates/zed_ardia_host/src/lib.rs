//! Ardia engine app-library host for zed-kask (D144).
//!
//! On Linux the Ardia engine process loads `libardia_app.so`, resolves the
//! `ArdiaAppStart` ABI, and drives the app through its own loop. This crate
//! exports that ABI, starts zed-kask's GPUI application in embedded mode, and
//! hands it Ardia's engine/store-backed browser host.
//!
//! ## Reference Model Boundary
//!
//! **Project-local design** (`DIAG-ARCH-GPUI-ARDIA-001` in `DIAGRAMS_INDEX.md`:
//! no published embedded-browser C-ABI host reference model is held in
//! `zk-ref-open`). Keeping the FFI entrypoint, unwind boundary, and host loop
//! behind a narrow C ABI is constrained by Parnas/Ousterhout deep-module
//! information hiding (`zk-ref-open`: `ousterhout-posd-deep-modules.md`).

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
use ardia_app::shell::DownloadsQuestion;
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
#[cfg(target_os = "linux")]
use rustix::fs::OFlags;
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
fn prepare_coordinator(
    cx: &mut gpui::App,
    coordinator: &Arc<AppCoordinator>,
    data_dir: std::path::PathBuf,
) {
    let executor = cx.foreground_executor().clone();
    coordinator.attach_spawner(move |task| executor.spawn(task).detach());
    // This custom boot path bypasses hosted_coordinator, which otherwise
    // initializes the plugin manager before the coordinator serves UI requests.
    coordinator.start_plugins(&data_dir, coordinator.config().scratch);
    coordinator.configure_control_socket(
        data_dir.clone(),
        Some(ardia_browser::control_socket_path(&data_dir)),
    );
    coordinator.show_windows_before_tabs();
}

#[cfg(target_os = "linux")]
fn cli_plugin_enable_requested(
    data_dir: &std::path::Path,
    expected_version: &str,
) -> Result<bool, String> {
    let request = data_dir.join(".zed-kask-cli-plugin-enable");
    match std::fs::symlink_metadata(&request) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(format!(
                "refusing a symlinked Command Line enable request: {}",
                request.display()
            ));
        }
        Ok(metadata) if !metadata.file_type().is_file() => {
            return Err(format!(
                "Command Line enable request is not a regular file: {}",
                request.display()
            ));
        }
        Ok(_) => {
            let version = std::fs::read_to_string(&request).map_err(|error| {
                format!(
                    "could not read the Command Line enable request {}: {error}",
                    request.display()
                )
            })?;
            if version.trim() != expected_version {
                return Err(format!(
                    "Command Line enable request is for {}, but the catalog offers {expected_version}; rerun the installer",
                    version.trim()
                ));
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!(
            "could not inspect the Command Line enable request {}: {error}",
            request.display()
        )),
    }
}

#[cfg(target_os = "linux")]
mod cli_plugin_pump;
#[cfg(all(test, target_os = "linux"))]
use cli_plugin_pump::{
    CLI_CURRENT_CHECKS, CLI_RECONCILE_INITIAL_BACKOFF, FileFingerprint, ignored_archive_key,
    reconcile_cli_plugin, record_cli_control_approvals, try_lock_cli_plugin,
};
#[cfg(target_os = "linux")]
use cli_plugin_pump::{
    CliPluginPumpState, PumpWait, cli_plugin_path_fingerprint, cli_plugin_path_present,
    open_no_follow, reconcile_cli_plugin_into_state, wait_for_pump,
};

#[cfg(target_os = "linux")]
fn start_coordinator(
    cx: &mut gpui::App,
    coordinator: &Arc<AppCoordinator>,
    data_dir: std::path::PathBuf,
) -> CliPluginPumpState {
    prepare_coordinator(cx, coordinator, data_dir.clone());
    let mut cli_state = CliPluginPumpState::default();
    reconcile_cli_plugin_into_state(
        coordinator,
        &data_dir,
        &mut cli_state,
        std::time::Instant::now(),
    );
    coordinator.start();
    cli_state
}

#[cfg(target_os = "linux")]
fn answer_quit_downloads(coordinator: &AppCoordinator, attempt: u64, choice: Option<usize>) {
    if choice == Some(0) {
        coordinator.quit_with_downloads_confirmed(attempt);
    } else {
        coordinator.quit_with_downloads_declined(attempt);
    }
}

#[cfg(target_os = "linux")]
fn route_quit_downloads_effect(cx: &mut gpui::App, coordinator: &Arc<AppCoordinator>) {
    let Some((count, attempt)) = coordinator.take_quit_downloads_effect() else {
        return;
    };
    let question = DownloadsQuestion::new(count, true);
    let prompt = cx.active_window().and_then(|handle| {
        handle
            .update(cx, |_, window, cx| question.show(window, cx))
            .ok()
    });
    let Some(prompt) = prompt else {
        log::warn!("no window could show the download-quit confirmation; declining quit");
        answer_quit_downloads(coordinator, attempt, None);
        return;
    };
    let coordinator = coordinator.clone();
    cx.spawn(async move |_| {
        let choice = prompt.await.ok();
        answer_quit_downloads(&coordinator, attempt, choice);
    })
    .detach();
}

#[cfg(target_os = "linux")]
fn route_quit_effect(cx: &mut gpui::App, coordinator: &Arc<AppCoordinator>) {
    if coordinator.take_quit_effect() {
        // External quit shares the window-close path so core and MCP observers
        // run before the owned engine is asked to stop.
        cx.quit();
    }
}

#[cfg(all(test, target_os = "linux"))]
fn pump_coordinator(cx: &mut gpui::App, coordinator: &Arc<AppCoordinator>) -> bool {
    let mut cli_state = CliPluginPumpState::default();
    pump_coordinator_with_state(cx, coordinator, &mut cli_state, std::time::Instant::now())
}

#[cfg(target_os = "linux")]
fn pump_coordinator_with_state(
    cx: &mut gpui::App,
    coordinator: &Arc<AppCoordinator>,
    cli_state: &mut CliPluginPumpState,
    now: std::time::Instant,
) -> bool {
    let report = coordinator.pump();
    route_quit_effect(cx, coordinator);
    route_quit_downloads_effect(cx, coordinator);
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
    let Some(data_dir) = coordinator.config().data_dir.clone() else {
        cli_state.record_success();
        return false;
    };
    let archive_fingerprint =
        match cli_plugin_path_fingerprint(&data_dir.join(".zed-kask-cli-plugin.tar.gz")) {
            Ok(fingerprint) => fingerprint,
            Err(problem) => {
                if cli_state.record_error(problem.clone(), now) {
                    log::error!("{problem}");
                }
                return false;
            }
        };
    if archive_fingerprint.is_none() {
        cli_state.clear_ignored_archive();
    }
    let enable_present =
        match cli_plugin_path_present(&data_dir.join(".zed-kask-cli-plugin-enable")) {
            Ok(present) => present,
            Err(problem) => {
                if cli_state.record_error(problem.clone(), now) {
                    log::error!("{problem}");
                }
                return false;
            }
        };
    let archive_needs_work = archive_fingerprint
        .is_some_and(|fp| !cli_state.is_ignored_archive(coordinator, &data_dir, fp));
    let work_present = enable_present || archive_needs_work;
    if !work_present {
        cli_state.clear_retry();
        return false;
    }
    if !cli_state.should_attempt(now) {
        return false;
    }
    reconcile_cli_plugin_into_state(coordinator, &data_dir, cli_state, now)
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
fn current_uid() -> u32 {
    unsafe { libc::geteuid() }
}

#[cfg(target_os = "linux")]
fn remove_group_other_write(data_dir: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let file = open_no_follow(data_dir, OFlags::RDONLY | OFlags::DIRECTORY, 0)?;
    let metadata = file.metadata()?;
    if !metadata.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "Ardia control-socket path is not a real directory: {}",
                data_dir.display()
            ),
        ));
    }
    if metadata.uid() != current_uid() {
        return Ok(());
    }
    let mut permissions = metadata.permissions();
    let mode = permissions.mode();
    if mode & 0o022 != 0 {
        permissions.set_mode(mode & !0o022);
        file.set_permissions(permissions)?;
        log::info!(
            "removed group/other write bits from Ardia directory {}",
            data_dir.display()
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn harden_directory_chain(
    dir: &std::path::Path,
    confined: Option<&std::path::Path>,
) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    remove_group_other_write(dir)?;
    let me = current_uid();
    for ancestor in dir.ancestors().skip(1) {
        if let Some(bound) = confined
            && !ancestor.starts_with(bound)
        {
            break;
        }
        let file = open_no_follow(ancestor, OFlags::RDONLY | OFlags::DIRECTORY, 0)?;
        let metadata = file.metadata()?;
        if !metadata.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "Ardia ancestor path is not a real directory: {}",
                    ancestor.display()
                ),
            ));
        }
        if metadata.uid() != me {
            break;
        }
        let mode = metadata.permissions().mode();
        if mode & 0o1000 != 0 {
            continue;
        }
        if mode & 0o022 != 0 {
            let mut permissions = metadata.permissions();
            permissions.set_mode(mode & !0o022);
            file.set_permissions(permissions)?;
            log::info!(
                "removed group/other write bits from Ardia ancestor directory {}",
                ancestor.display()
            );
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn harden_private_file_if_present(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let file = match open_no_follow(path, OFlags::RDONLY, 0) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "Ardia private file path is not a regular file: {}",
                path.display()
            ),
        ));
    }
    if metadata.uid() != current_uid() {
        return Ok(());
    }
    let mut permissions = metadata.permissions();
    let mode = permissions.mode();
    if mode & 0o077 != 0 {
        permissions.set_mode(mode & !0o077);
        file.set_permissions(permissions)?;
        log::info!(
            "removed group/other permission bits from Ardia private file {}",
            path.display()
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn harden_existing_or_ancestor_dir_chain(
    path: &std::path::Path,
    confined: Option<&std::path::Path>,
) -> std::io::Result<()> {
    let mut candidate = Some(path);
    while let Some(dir) = candidate {
        if let Some(bound) = confined
            && !dir.starts_with(bound)
        {
            return Ok(());
        }
        match std::fs::symlink_metadata(dir) {
            Ok(_) => return harden_directory_chain(dir, confined),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                candidate = dir.parent();
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn harden_cli_program_paths(
    data_dir: &std::path::Path,
    places: Option<&ardia_app::plugins::programs::Places>,
) -> std::io::Result<()> {
    let confined = places.and_then(|places| places.confined.as_deref());
    harden_directory_chain(data_dir, confined)?;
    let store = places.map_or_else(
        || data_dir.join(ardia_app::plugins::v3::programs::STORE),
        |places| places.store.clone(),
    );
    for dir in [store.clone(), store.join("cli")] {
        match std::fs::symlink_metadata(&dir) {
            Ok(_) => harden_directory_chain(&dir, confined)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    for lock in [store.join(".cli.lock"), store.join("cli/.lock")] {
        harden_private_file_if_present(&lock)?;
    }
    let bin_dir = places.map(|places| places.bin_dir.clone()).or_else(|| {
        std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| std::path::PathBuf::from(home).join(".local/bin"))
    });
    if let Some(bin_dir) = bin_dir {
        harden_existing_or_ancestor_dir_chain(&bin_dir, confined)?;
    }
    Ok(())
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
    harden_cli_program_paths(&data_dir, None)?;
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
    // each wait so a wake raised during the pump still enqueues a token.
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
        let mut cli_state = start_coordinator(cx, &coordinator_for_start, data_dir);
        let executor = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            // The CLI state owns pending retries and error backoff. Wakes always
            // pump the coordinator, but cannot reset that schedule.
            'pump: loop {
                wake_pending.store(false, Ordering::Release);
                let retry_after = cli_state.retry_after(std::time::Instant::now());
                match wait_for_pump(&mut wakes_rx, retry_after, |delay| executor.timer(delay)).await
                {
                    PumpWait::Closed => break 'pump,
                    PumpWait::Wake | PumpWait::Retry => {}
                }
                let Some(coordinator) = coordinator_for_pump.upgrade() else {
                    break;
                };
                cx.update(|app| {
                    pump_coordinator_with_state(
                        app,
                        &coordinator,
                        &mut cli_state,
                        std::time::Instant::now(),
                    )
                });
            }
        })
        .detach();
    });
    if !hosted {
        if !zed::stop_hosted() {
            log::error!(
                "the embedded GPUI application had not completed shutdown during startup cleanup"
            );
        }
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
    #[cfg(target_os = "linux")]
    let coordinator = RUNNING.with(|slot| {
        slot.try_borrow().map(|slot| {
            slot.as_ref()
                .and_then(|running| running.coordinator.borrow().clone())
        })
    });
    #[cfg(target_os = "linux")]
    let coordinator = match coordinator {
        Ok(coordinator) => coordinator,
        Err(error) => {
            log::error!("the Ardia host state was borrowed during teardown: {error}");
            return;
        }
    };
    // External stop shares the native quit observer path before any Ardia
    // coordinator or engine teardown. Borrowed or pending shutdown stays
    // owned so a later stop can retry without partially tearing down the
    // coordinator first or blocking the external run loop.
    if !stop_hosted() {
        log::error!(
            "the Ardia application shutdown is still pending; ArdiaAppStop must be called again after the event loop resumes"
        );
        return;
    }
    #[cfg(target_os = "linux")]
    if let Some(coordinator) = coordinator {
        stop_coordinator(&coordinator);
    }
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
    drop(running);
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
