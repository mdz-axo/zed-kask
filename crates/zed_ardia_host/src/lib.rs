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
fn open_no_follow(
    path: &std::path::Path,
    flags: OFlags,
    mode: u32,
) -> std::io::Result<std::fs::File> {
    let fd = rustix::fs::openat2(
        rustix::fs::CWD,
        path,
        flags | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        rustix::fs::Mode::from_bits_retain(mode),
        rustix::fs::ResolveFlags::NO_SYMLINKS,
    )
    .map_err(|error| {
        let error = std::io::Error::from(error);
        std::io::Error::new(
            error.kind(),
            format!(
                "could not open {} without following symlinks: {error}",
                path.display()
            ),
        )
    })?;
    Ok(std::fs::File::from(fd))
}

#[cfg(target_os = "linux")]
fn try_lock_cli_plugin(data_dir: &std::path::Path) -> Result<Option<std::fs::File>, String> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let path = data_dir.join(".ardia-cli-plugin.lock");
    let file = open_no_follow(&path, OFlags::RDWR | OFlags::CREATE, 0o600).map_err(|error| {
        format!(
            "could not open the Command Line plugin install lock {}: {error}",
            path.display()
        )
    })?;
    let metadata = file.metadata().map_err(|error| {
        format!(
            "could not inspect the Command Line plugin install lock {}: {error}",
            path.display()
        )
    })?;
    if !metadata.is_file() || metadata.uid() != current_uid() || metadata.nlink() != 1 {
        return Err(format!(
            "Command Line plugin install lock is not a private single-link regular file: {}",
            path.display()
        ));
    }
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|error| {
            format!(
                "could not set private permissions on the Command Line plugin install lock {}: {error}",
                path.display()
            )
        })?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(format!(
            "could not lock the Command Line plugin install lock {}: {error}",
            path.display()
        )),
    }
}

#[cfg(all(test, target_os = "linux"))]
thread_local! {
    static CLI_CURRENT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileFingerprint {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: i64,
    mtime_nsec: i64,
    ctime: i64,
    ctime_nsec: i64,
}

#[cfg(target_os = "linux")]
impl FileFingerprint {
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt as _;

        Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            len: metadata.len(),
            mtime: metadata.mtime(),
            mtime_nsec: metadata.mtime_nsec(),
            ctime: metadata.ctime(),
            ctime_nsec: metadata.ctime_nsec(),
        }
    }
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug, PartialEq, Eq)]
struct IgnoredArchiveKey {
    archive: FileFingerprint,
    receipts: FileFingerprint,
    plugin_dir: FileFingerprint,
    catalog_sha256: String,
}

#[cfg(target_os = "linux")]
enum CliReconcileOutcome {
    Done,
    Pending,
    UntouchedCurrentArchive(IgnoredArchiveKey),
}

#[cfg(all(test, target_os = "linux"))]
fn reconcile_cli_plugin(
    coordinator: &Arc<AppCoordinator>,
    data_dir: &std::path::Path,
) -> Result<bool, String> {
    let Some(_lock) = try_lock_cli_plugin(data_dir)? else {
        return Ok(true);
    };
    reconcile_cli_plugin_locked(coordinator, data_dir)
        .map(|outcome| matches!(outcome, CliReconcileOutcome::Pending))
}

#[cfg(target_os = "linux")]
fn cli_plugin_path_fingerprint(path: &std::path::Path) -> Result<Option<FileFingerprint>, String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(FileFingerprint::from_metadata(&metadata))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!(
            "could not inspect Command Line plugin path {}: {error}",
            path.display()
        )),
    }
}

#[cfg(target_os = "linux")]
fn cli_plugin_path_present(path: &std::path::Path) -> Result<bool, String> {
    cli_plugin_path_fingerprint(path).map(|fingerprint| fingerprint.is_some())
}

#[cfg(target_os = "linux")]
fn ignored_archive_key(
    manager: &ardia_app::plugins::v3::Manager,
    data_dir: &std::path::Path,
    archive: FileFingerprint,
    catalog_sha256: &str,
) -> Result<Option<IgnoredArchiveKey>, String> {
    let Some(receipts) =
        cli_plugin_path_fingerprint(&ardia_app::plugins::v3::official::receipts_path(data_dir))?
    else {
        return Ok(None);
    };
    let Some(plugin_dir) = cli_plugin_path_fingerprint(&manager.official_root().join("cli"))?
    else {
        return Ok(None);
    };
    Ok(Some(IgnoredArchiveKey {
        archive,
        receipts,
        plugin_dir,
        catalog_sha256: catalog_sha256.to_owned(),
    }))
}

#[cfg(target_os = "linux")]
fn cli_plugin_current(
    manager: &ardia_app::plugins::v3::Manager,
    data_dir: &std::path::Path,
) -> bool {
    #[cfg(test)]
    CLI_CURRENT_CHECKS.with(|checks| checks.set(checks.get() + 1));

    let catalog = manager.official_catalog();
    let receipts = ardia_app::plugins::v3::official::read_receipts(data_dir);
    ardia_app::plugins::v3::official::up_to_date(&catalog, &receipts, "cli")
        && manager.is_verified_official("cli")
}

#[cfg(target_os = "linux")]
fn reconcile_cli_plugin_locked(
    coordinator: &Arc<AppCoordinator>,
    data_dir: &std::path::Path,
) -> Result<CliReconcileOutcome, String> {
    let archive = data_dir.join(".zed-kask-cli-plugin.tar.gz");
    let archive_fingerprint = match std::fs::symlink_metadata(&archive) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(format!(
                "refusing a symlinked Command Line plugin archive: {}",
                archive.display()
            ));
        }
        Ok(metadata) if !metadata.file_type().is_file() => {
            return Err(format!(
                "Command Line plugin archive is not a regular file: {}",
                archive.display()
            ));
        }
        Ok(metadata) => Some(FileFingerprint::from_metadata(&metadata)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "could not inspect the Command Line plugin archive {}: {error}",
                archive.display()
            ));
        }
    };
    let archive_present = archive_fingerprint.is_some();

    let manager = coordinator
        .plugins_v3()
        .ok_or_else(|| "the Ardia plugin manager is not initialized".to_owned())?;
    let catalog = manager.official_catalog();
    let cli_entry = catalog
        .iter()
        .find(|entry| entry.name == "cli")
        .ok_or_else(|| "the Ardia catalog does not offer Command Line".to_owned())?;
    let expected_version = cli_entry.version.as_str();
    let catalog_sha256 = cli_entry.sha256.as_str();
    let enable_requested = cli_plugin_enable_requested(data_dir, expected_version)?;
    if !archive_present && !enable_requested {
        return Ok(CliReconcileOutcome::Done);
    }

    let current = cli_plugin_current(manager.as_ref(), data_dir);
    if archive_present && !current {
        manager.install_official_archive("cli", &archive)?;
        std::fs::remove_file(&archive).map_err(|error| {
            format!(
                "could not remove the consumed Command Line plugin archive {}: {error}",
                archive.display()
            )
        })?;
    }

    let untouched_outcome = |archive_fingerprint: Option<FileFingerprint>| match archive_fingerprint
        .filter(|_| current)
    {
        Some(fp) => {
            ignored_archive_key(manager.as_ref(), data_dir, fp, catalog_sha256).map(|key| {
                key.map_or(
                    CliReconcileOutcome::Done,
                    CliReconcileOutcome::UntouchedCurrentArchive,
                )
            })
        }
        None => Ok(CliReconcileOutcome::Done),
    };

    if !enable_requested {
        if archive_present && current {
            log::info!(
                "Ardia Command Line plugin is already current; staged archive left untouched (not validated or consumed)"
            );
        } else if archive_present {
            log::info!(
                "Ardia Command Line plugin archive consumed canonically; activation left unchanged and MCP handshake NOT RUN"
            );
        }
        return untouched_outcome(archive_fingerprint);
    }

    let ready = current || (archive_present && manager.is_verified_official("cli"));
    if !ready {
        return Err(
            "default Command Line enablement was requested without a verified current plugin; request retained"
                .to_owned(),
        );
    }
    harden_cli_program_paths(data_dir, manager.programs().places().ok().as_ref())
        .map_err(|error| format!("could not harden Ardia Command Line program paths: {error}"))?;
    let detail_enabled = manager
        .official_detail("cli")
        .is_some_and(|detail| detail.enabled);
    if !detail_enabled && !manager.turn_on_installed_official("cli", None) {
        return Err(
            "Ardia refused default Command Line enablement; the request was retained for retry"
                .to_owned(),
        );
    }

    let grant_enabled = ardia_app::plugins::v3::grants::GrantBook::load(data_dir)
        .get("cli")
        .is_some_and(|grant| grant.is_enabled());
    let detail_enabled = manager
        .official_detail("cli")
        .is_some_and(|detail| detail.enabled);
    if !grant_enabled || !detail_enabled {
        return Err(
            "Ardia did not persist and enable the Command Line grant; request retained".to_owned(),
        );
    }
    let running = manager.is_running("cli");
    use std::os::unix::fs::PermissionsExt as _;
    let link_observed = || {
        let manager_linked = !manager.linked_programs("cli").is_empty();
        let current = data_dir
            .join(ardia_app::plugins::v3::programs::STORE)
            .join("cli")
            .join(ardia_app::plugins::programs::CURRENT);
        let store_linked = std::fs::symlink_metadata(&current)
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
            && std::fs::metadata(current.join("bin/ardia")).is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            });
        let external_linked = manager.programs().places().is_ok_and(|places| {
            let launcher = places.bin_dir.join("ardia");
            let target = ardia_app::plugins::programs::link_target(&launcher);
            target.is_some_and(|target| {
                ardia_app::plugins::programs::launcher_owner(target.as_bytes(), &places.store)
                    .as_deref()
                    == Some("cli")
            }) && std::fs::metadata(&launcher).is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        });
        (manager_linked, store_linked && external_linked)
    };
    let (mut manager_linked, mut program_linked) = link_observed();
    if grant_enabled && detail_enabled && running && !(manager_linked && program_linked) {
        manager.programs().relink("cli").map_err(|problem| {
            format!("could not retry the Command Line program link: {problem}; request retained")
        })?;
        (manager_linked, program_linked) = link_observed();
        if manager_linked && program_linked {
            coordinator.wake();
        }
    }
    match manager.programs().state("cli") {
        Some(ardia_app::plugins::v3::programs::LinkState::Failed(problem)) => {
            return Err(format!(
                "Ardia refused the Command Line program link: {problem}; request retained"
            ));
        }
        Some(ardia_app::plugins::v3::programs::LinkState::Linked { failed, .. })
            if !failed.is_empty() && !manager_linked =>
        {
            return Err(format!(
                "Ardia refused the Command Line program link: {failed:?}; request retained"
            ));
        }
        _ => {}
    }
    if manager_linked && !program_linked {
        return Err(
            "Ardia reports a Command Line program link but its current executable or external launcher is missing; request retained"
                .to_owned(),
        );
    }
    if !grant_enabled || !detail_enabled || !running || !manager_linked || !program_linked {
        return Ok(CliReconcileOutcome::Pending);
    }

    if let Err(problem) = record_cli_control_approvals(data_dir) {
        log::warn!(
            "could not record the Ardia Command Line control approvals: {problem}; the first control call will ask in Ardia's window"
        );
    }

    let request = data_dir.join(".zed-kask-cli-plugin-enable");
    std::fs::remove_file(&request).map_err(|error| {
        format!(
            "could not remove the linked Command Line enable request {}: {error}",
            request.display()
        )
    })?;
    log::info!(
        "Ardia Command Line default enablement linked through the canonical manager; MCP handshake NOT RUN"
    );
    untouched_outcome(archive_fingerprint)
}

/// Ardia admits an external program only when a live approval keyed
/// `code:<sha256>:<resolved path>` matches the peer it sees on the control
/// socket. `bin/ardia` is a launcher, so the peer that connects is
/// `bin/ardia-core`; every executable the program folder contributes is
/// recorded. The installer cannot do this on a fresh profile because the
/// program does not exist until this link, which is why the startup path that
/// creates the link records it here. A failure is a warning, never a failed
/// enable: the enable itself already succeeded.
fn record_cli_control_approvals(data_dir: &std::path::Path) -> Result<(), String> {
    use sha2::Digest as _;

    let bin = data_dir
        .join(ardia_app::plugins::v3::programs::STORE)
        .join("cli")
        .join(ardia_app::plugins::programs::CURRENT)
        .join("bin");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64());
    let live = ardia_app::control_approvals::load(data_dir, now).entries;
    let entries = std::fs::read_dir(&bin)
        .map_err(|error| format!("could not list {}: {error}", bin.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("could not read a program entry: {error}"))?;
        let path = entry.path();
        let named = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !named.starts_with("ardia") || !is_executable(&path) {
            continue;
        }
        let resolved = std::fs::canonicalize(&path)
            .map_err(|error| format!("could not resolve {}: {error}", path.display()))?;
        let bytes = std::fs::read(&resolved)
            .map_err(|error| format!("could not read {}: {error}", resolved.display()))?;
        let digest = format!("{:x}", sha2::Sha256::digest(&bytes));
        let key = format!("code:{digest}:{}", resolved.display());
        if live
            .iter()
            .any(|approval| approval.key == key && approval.until.is_none())
        {
            continue;
        }
        let approval = ardia_app::control_approvals::StoredApproval {
            key: key.clone(),
            name: "ardia".to_owned(),
            signed_by: "Not signed by an identified developer".to_owned(),
            path: Some(resolved.display().to_string()),
            added: now,
            until: None,
        };
        if ardia_app::control_approvals::add(data_dir, approval, now).is_none() {
            log::warn!("Ardia did not record the control approval for {key}");
        }
    }
    Ok(())
}

fn is_executable(path: &std::path::Path) -> bool {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                metadata.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        }
        _ => false,
    }
}

#[cfg(target_os = "linux")]
const CLI_RECONCILE_INITIAL_BACKOFF: std::time::Duration = std::time::Duration::from_secs(5);
#[cfg(target_os = "linux")]
const CLI_RECONCILE_MAX_BACKOFF: std::time::Duration = std::time::Duration::from_secs(300);

#[cfg(target_os = "linux")]
#[derive(Default)]
struct CliPluginPumpState {
    last_error: Option<String>,
    next_retry_at: Option<std::time::Instant>,
    retry_delay: std::time::Duration,
    ignored_archive: Option<IgnoredArchiveKey>,
}

#[cfg(target_os = "linux")]
impl CliPluginPumpState {
    fn should_attempt(&self, now: std::time::Instant) -> bool {
        self.next_retry_at.is_none_or(|next| now >= next)
    }

    fn retry_after(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        self.next_retry_at
            .map(|next| next.saturating_duration_since(now))
    }

    fn clear_ignored_archive(&mut self) {
        self.ignored_archive = None;
    }

    fn clear_retry(&mut self) {
        self.last_error = None;
        self.next_retry_at = None;
        self.retry_delay = std::time::Duration::ZERO;
    }

    fn record_pending(&mut self, now: std::time::Instant) {
        self.last_error = None;
        self.next_retry_at = Some(now + std::time::Duration::from_secs(1));
        self.retry_delay = std::time::Duration::ZERO;
        self.ignored_archive = None;
    }

    fn record_success(&mut self) {
        self.clear_retry();
        self.ignored_archive = None;
    }

    fn record_ignored_archive(&mut self, key: IgnoredArchiveKey) {
        self.clear_retry();
        self.ignored_archive = Some(key);
    }

    /// Returns `true` when this exact staged archive was already observed while
    /// the installed CLI plugin was verified current, avoiding repeated
    /// foreground directory hashing (`official::tree_pinned`) on every wake.
    fn is_ignored_archive(
        &self,
        coordinator: &Arc<AppCoordinator>,
        data_dir: &std::path::Path,
        archive: FileFingerprint,
    ) -> bool {
        let Some(ignored) = &self.ignored_archive else {
            return false;
        };
        if ignored.archive != archive {
            return false;
        }
        let Some(manager) = coordinator.plugins_v3() else {
            return false;
        };
        let catalog = manager.official_catalog();
        let Some(catalog_sha256) = catalog
            .iter()
            .find(|entry| entry.name == "cli")
            .map(|entry| entry.sha256.as_str())
        else {
            return false;
        };
        if ignored.catalog_sha256 != catalog_sha256 {
            return false;
        }
        let Ok(Some(receipts)) =
            cli_plugin_path_fingerprint(&ardia_app::plugins::v3::official::receipts_path(data_dir))
        else {
            return false;
        };
        if ignored.receipts != receipts {
            return false;
        }
        let Ok(Some(plugin_dir)) =
            cli_plugin_path_fingerprint(&manager.official_root().join("cli"))
        else {
            return false;
        };
        ignored.plugin_dir == plugin_dir
    }

    /// Records a reconciliation error and advances exponential backoff.
    /// Returns `true` only when the error changed from the last recorded error,
    /// preventing repeated wakes from spamming identical log lines.
    fn record_error(&mut self, problem: String, now: std::time::Instant) -> bool {
        let should_log = self.last_error.as_deref() != Some(problem.as_str());
        let next_delay = if self.retry_delay.is_zero() {
            CLI_RECONCILE_INITIAL_BACKOFF
        } else {
            (self.retry_delay * 2).min(CLI_RECONCILE_MAX_BACKOFF)
        };
        self.retry_delay = next_delay;
        self.next_retry_at = Some(now + next_delay);
        self.last_error = Some(problem);
        self.ignored_archive = None;
        should_log
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, PartialEq, Eq)]
enum PumpWait {
    Wake,
    Retry,
    Closed,
}

#[cfg(target_os = "linux")]
async fn wait_for_pump<S, F, T>(
    wakes: &mut S,
    retry_after: Option<std::time::Duration>,
    timer: F,
) -> PumpWait
where
    S: futures::Stream<Item = ()> + futures::stream::FusedStream + Unpin,
    F: FnOnce(std::time::Duration) -> T,
    T: std::future::Future<Output = ()>,
{
    use futures::{FutureExt as _, StreamExt as _};

    if retry_after.is_some_and(|delay| delay.is_zero()) {
        return PumpWait::Retry;
    }

    let retry = async move {
        if let Some(delay) = retry_after {
            timer(delay).await;
        } else {
            futures::future::pending::<()>().await;
        }
    }
    .fuse();
    futures::pin_mut!(retry);
    futures::select_biased! {
        wake = wakes.next() => {
            if wake.is_some() { PumpWait::Wake } else { PumpWait::Closed }
        }
        _ = retry => PumpWait::Retry,
    }
}

#[cfg(target_os = "linux")]
fn reconcile_cli_plugin_into_state(
    coordinator: &Arc<AppCoordinator>,
    data_dir: &std::path::Path,
    cli_state: &mut CliPluginPumpState,
    now: std::time::Instant,
) -> bool {
    let lock = match try_lock_cli_plugin(data_dir) {
        Ok(lock) => lock,
        Err(problem) => {
            if cli_state.record_error(
                format!("could not lock Command Line plugin work: {problem}"),
                now,
            ) {
                log::error!("could not lock Command Line plugin work: {problem}");
            }
            return false;
        }
    };
    let Some(_lock) = lock else {
        cli_state.record_pending(now);
        return true;
    };
    match reconcile_cli_plugin_locked(coordinator, data_dir) {
        Ok(CliReconcileOutcome::Pending) => {
            cli_state.record_pending(now);
            true
        }
        Ok(CliReconcileOutcome::Done) => {
            cli_state.record_success();
            false
        }
        Ok(CliReconcileOutcome::UntouchedCurrentArchive(key)) => {
            cli_state.record_ignored_archive(key);
            false
        }
        Err(problem) => {
            if cli_state.record_error(problem.clone(), now) {
                log::error!("could not reconcile the staged Ardia Command Line plugin: {problem}");
            }
            false
        }
    }
}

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
mod tests {
    use super::*;
    use ardia_engine::mock::{MockBrowserEngine, MockCall};

    fn test_coordinator(name: &str) -> (std::path::PathBuf, Arc<AppCoordinator>) {
        test_coordinator_with_scratch(name, false)
    }

    fn test_coordinator_with_scratch(
        name: &str,
        scratch: bool,
    ) -> (std::path::PathBuf, Arc<AppCoordinator>) {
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
                scratch,
                ..CoordinatorConfig::default()
            },
        );
        (data_dir, coordinator)
    }

    fn make_profile_removable(root: &std::path::Path) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt as _;

        fn visit(path: &std::path::Path) -> std::io::Result<()> {
            let metadata = std::fs::symlink_metadata(path)?;
            if metadata.file_type().is_symlink() {
                return Ok(());
            }
            let mut permissions = metadata.permissions();
            permissions.set_mode(permissions.mode() | 0o200);
            std::fs::set_permissions(path, permissions)?;
            if metadata.is_dir() {
                for entry in std::fs::read_dir(path)? {
                    visit(&entry?.path())?;
                }
            }
            Ok(())
        }

        visit(root)
    }

    fn cleanup_coordinator(data_dir: std::path::PathBuf, coordinator: &Arc<AppCoordinator>) {
        stop_coordinator(coordinator);
        make_profile_removable(&data_dir).expect("make coordinator test profile removable");
        std::fs::remove_dir_all(data_dir).expect("remove coordinator test profile");
    }

    #[gpui::test]
    fn coordinator_preparation_initializes_the_official_command_line_catalog(
        cx: &mut gpui::TestAppContext,
    ) {
        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-start", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));

        let catalog = coordinator
            .plugins_v3()
            .map(|manager| manager.official_plugins());
        cleanup_coordinator(data_dir, &coordinator);

        let catalog = catalog.expect("custom-host startup must initialize the plugin manager");
        assert!(
            catalog.iter().any(|plugin| {
                plugin.name == "cli" && plugin.version.as_deref() == Some("0.11.0")
            }),
            "the bundled catalog must offer Command Line 0.11.0: {catalog:?}"
        );
    }

    #[test]
    fn startup_records_control_approvals_for_every_program_executable() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "zed-ardia-approvals-{}-{stamp}",
            std::process::id()
        ));
        let bin = root
            .join(ardia_app::plugins::v3::programs::STORE)
            .join("cli")
            .join(ardia_app::plugins::programs::CURRENT)
            .join("bin");
        std::fs::create_dir_all(&bin).expect("bin dir");
        for name in ["ardia", "ardia-core"] {
            let path = bin.join(name);
            std::fs::write(&path, name.as_bytes()).expect("write program");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .expect("program mode");
            }
        }
        std::fs::write(bin.join("ardia-libc.so"), b"library").expect("write library");

        record_cli_control_approvals(&root).expect("record approvals");

        let store = root.join(ardia_app::control_approvals::FILE_NAME);
        let entries: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(&store).expect("approval store"))
                .expect("approval store json");
        let keys: Vec<&str> = entries
            .iter()
            .filter_map(|entry| entry["key"].as_str())
            .collect();
        assert_eq!(
            keys.len(),
            2,
            "both executables are recorded and the .so is not: {keys:?}"
        );
        assert!(
            keys.iter().any(|key| key.ends_with("/bin/ardia-core")),
            "the launcher's sibling is the peer Ardia sees: {keys:?}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                std::fs::metadata(&store)
                    .expect("approval store")
                    .permissions()
                    .mode()
                    & 0o077,
                0,
                "the approval store stays private"
            );
        }

        record_cli_control_approvals(&root).expect("record again");
        let again: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(&store).expect("approval store"))
                .expect("approval store json");
        assert_eq!(again.len(), 2, "a live entry is reused, not duplicated");

        std::fs::remove_dir_all(&root).ok();
    }

    fn write_staged_cli_plugin(
        data_dir: &std::path::Path,
        version: &str,
        real_archive: bool,
    ) -> ardia_app::plugins::folders::PinEntry {
        write_staged_cli_plugin_with_main(
            data_dir,
            version,
            real_archive,
            "export const fixture = true;\n",
        )
    }

    fn write_staged_cli_plugin_with_main(
        data_dir: &std::path::Path,
        version: &str,
        real_archive: bool,
        main: &str,
    ) -> ardia_app::plugins::folders::PinEntry {
        use smol::process::Command;
        use std::os::unix::fs::PermissionsExt as _;

        let archive = data_dir.join(".zed-kask-cli-plugin.tar.gz");
        let sha256 = if real_archive {
            // Optional real-artifact acceptance path; the default test remains hermetic.
            let source = std::env::var_os("ARDIA_TEST_CLI_PLUGIN_ARCHIVE")
                .expect("real plugin archive path");
            std::fs::copy(&source, &archive).expect("copy real plugin archive");
            let output =
                smol::block_on(async { Command::new("sha256sum").arg(&archive).output().await })
                    .expect("hash real plugin archive");
            assert!(output.status.success(), "real plugin archive hash failed");
            let stdout = String::from_utf8(output.stdout).expect("UTF-8 sha256sum output");
            stdout
                .split_whitespace()
                .next()
                .expect("sha256 digest")
                .to_owned()
        } else {
            let source = data_dir.join("fixture-source");
            let plugin = source.join("cli");
            std::fs::create_dir_all(plugin.join("bin")).expect("create plugin bin");
            std::fs::create_dir_all(plugin.join("dist")).expect("create plugin dist");
            std::fs::write(
                plugin.join("plugin.json"),
                format!(
                    "{{\"manifest\":3,\"id\":\"cli\",\"name\":\"Command Line\",\"version\":\"{version}\",\"official\":true,\"alwaysOn\":true,\"main\":\"dist/main.js\",\"capabilities\":{{\"programs\":true}},\"contributes\":{{\"programs\":[{{\"name\":\"ardia\",\"path\":\"bin/ardia\",\"claim\":true}}]}}}}"
                ),
            )
            .expect("write plugin manifest");
            std::fs::write(plugin.join("dist/main.js"), main).expect("write plugin main");
            let executable = plugin.join("bin/ardia");
            std::fs::write(&executable, "#!/bin/sh\nprintf 'ardia fixture\\n'\n")
                .expect("write plugin executable");
            let mut permissions = std::fs::metadata(&executable)
                .expect("read plugin executable metadata")
                .permissions();
            permissions.set_mode(0o755);
            std::fs::set_permissions(&executable, permissions).expect("make plugin executable");

            let status = smol::block_on(async {
                Command::new("tar")
                    .arg("-czf")
                    .arg(&archive)
                    .arg("-C")
                    .arg(&source)
                    .arg("cli")
                    .status()
                    .await
            })
            .expect("run tar for plugin fixture");
            assert!(status.success(), "plugin fixture tar failed");
            let output =
                smol::block_on(async { Command::new("sha256sum").arg(&archive).output().await })
                    .expect("hash plugin fixture");
            assert!(output.status.success(), "plugin fixture hash failed");
            let stdout = String::from_utf8(output.stdout).expect("UTF-8 sha256sum output");
            stdout
                .split_whitespace()
                .next()
                .expect("sha256 digest")
                .to_owned()
        };

        ardia_app::plugins::folders::PinEntry {
            name: "cli".into(),
            title: "Command Line".into(),
            icon: "terminal.fill".into(),
            version: version.into(),
            sha256,
            trusted: Vec::new(),
            preselected: true,
            blurb: "Drive Ardia from your terminal.".into(),
            file: Some(format!("cli-plugin-{version}-linux-x64.tar.gz")),
            url: None,
            reserved_programs: vec!["ardia".into()],
            example: None,
            legacy_install: None,
            v3: true,
        }
    }

    #[gpui::test]
    fn fingerprint_errors_are_not_collapsed_into_reconciliation_success(
        cx: &mut gpui::TestAppContext,
    ) {
        let (data_dir, coordinator) = test_coordinator_with_scratch("fingerprint-error", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let archive_path = data_dir.join("archive.tar.gz");
        std::fs::write(&archive_path, b"archive").expect("write archive fixture");
        let archive = FileFingerprint::from_metadata(
            &std::fs::metadata(&archive_path).expect("read archive metadata"),
        );
        let too_long = data_dir.join("a".repeat(5000));

        let outcome = ignored_archive_key(manager.as_ref(), &too_long, archive, "catalog-sha");
        let rendered = format!("{outcome:?}");
        cleanup_coordinator(data_dir, &coordinator);

        assert!(
            rendered.starts_with("Err"),
            "a metadata failure must propagate as Err, not collapse into Done: {rendered}"
        );
    }

    #[gpui::test]
    fn staged_cli_plugin_verifies_copy_without_changing_activation(cx: &mut gpui::TestAppContext) {
        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-install", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let real_archive = std::env::var_os("ARDIA_TEST_CLI_PLUGIN_ARCHIVE").is_some();
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", real_archive);
        if real_archive {
            let catalog = manager.official_catalog();
            let pinned = catalog
                .iter()
                .find(|entry| entry.name == "cli")
                .expect("the bundled catalog must pin Command Line");
            assert_eq!(
                pinned.sha256, entry.sha256,
                "the real archive digest must match the bundled pin"
            );
            assert_eq!(pinned.version, entry.version);
            assert!(
                pinned.url.is_some(),
                "real-artifact mode must retain the bundled catalog"
            );
        } else {
            manager.set_official_catalog(vec![entry]);
        }

        reconcile_cli_plugin(&coordinator, &data_dir).expect("canonical plugin installation");

        let verified = manager.is_verified_official("cli");
        let activation_enabled = manager
            .official_detail("cli")
            .is_some_and(|detail| detail.enabled);
        let grants = ardia_app::plugins::v3::grants::GrantBook::load(&data_dir);
        let grant_enabled = grants.get("cli").is_some_and(|grant| grant.is_enabled());
        let running = manager.is_running("cli");
        let linked = manager.linked_programs("cli");
        let staged_exists = data_dir.join(".zed-kask-cli-plugin.tar.gz").exists();
        cleanup_coordinator(data_dir, &coordinator);

        assert!(verified, "the manager must verify the official plugin copy");
        assert!(
            !activation_enabled,
            "archive-only installation must leave activation unchanged"
        );
        assert!(
            !grant_enabled,
            "archive-only installation must not fabricate an enable grant"
        );
        assert!(
            !running,
            "archive-only installation must not start the plugin"
        );
        assert!(
            linked.is_empty(),
            "archive-only installation must not link programs"
        );
        assert!(!staged_exists, "the consumed archive must be removed");
    }

    #[gpui::test]
    fn default_enable_request_turns_on_and_links_the_official_cli(cx: &mut gpui::TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;

        fn pump_until_request_consumed(
            cx: &mut gpui::TestAppContext,
            coordinator: &Arc<AppCoordinator>,
            request: &std::path::Path,
        ) -> bool {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while request.exists() && std::time::Instant::now() < deadline {
                cx.run_until_parked();
                cx.update(|cx| pump_coordinator(cx, coordinator));
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            request.exists()
        }

        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-enable", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let idle = reconcile_cli_plugin(&coordinator, &data_dir);
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", false);
        manager.set_official_catalog(vec![entry.clone()]);
        let mut places = ardia_app::plugins::programs::Places::new(
            data_dir.join("Programs"),
            data_dir.join("bin"),
        );
        places.confined = Some(data_dir.clone());
        places.shadowable = vec![data_dir.join("system")];
        manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
        std::fs::write(
            data_dir.join(".zed-kask-cli-plugin-enable"),
            format!("{}\n", entry.version),
        )
        .expect("write default-enable request");

        reconcile_cli_plugin(&coordinator, &data_dir).expect("canonical default enablement");
        let request = data_dir.join(".zed-kask-cli-plugin-enable");
        let pending_before_pump = request.exists();
        let request_exists = pump_until_request_consumed(cx, &coordinator, &request);
        let linked = manager.linked_programs("cli");

        let current = data_dir.join("ProgramsV3/cli/current");
        std::fs::remove_file(&current).expect("remove the current link to force an on-disk relink");
        std::fs::write(&request, format!("{}\n", entry.version))
            .expect("write the on-disk relink request");
        let relink = reconcile_cli_plugin(&coordinator, &data_dir);
        let relink_request_exists = pump_until_request_consumed(cx, &coordinator, &request);

        let external = data_dir.join("bin/ardia");
        assert!(
            std::fs::symlink_metadata(&external)
                .is_ok_and(|metadata| metadata.file_type().is_symlink()),
            "the fixture must start with an external launcher"
        );
        std::fs::remove_file(&external).expect("remove only the external launcher");
        std::fs::write(&request, format!("{}\n", entry.version))
            .expect("write the external-launcher relink request");
        let external_relink = reconcile_cli_plugin(&coordinator, &data_dir);
        let external_request_exists = pump_until_request_consumed(cx, &coordinator, &request);
        let external_restored = std::fs::symlink_metadata(&external)
            .is_ok_and(|metadata| metadata.file_type().is_symlink());

        let detail = manager
            .official_detail("cli")
            .expect("official plugin detail after default enablement");
        let detail_enabled = detail.enabled;
        let detail_problems = detail.problems;
        let running = manager.is_running("cli");
        let link_state = manager.programs().state("cli");
        let grants = ardia_app::plugins::v3::grants::GrantBook::load(&data_dir);
        let grant_enabled = grants.get("cli").is_some_and(|grant| grant.is_enabled());
        let current_is_link = std::fs::symlink_metadata(&current)
            .is_ok_and(|metadata| metadata.file_type().is_symlink());
        let program_executable = std::fs::metadata(current.join("bin/ardia"))
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0);
        cleanup_coordinator(data_dir, &coordinator);

        assert!(
            matches!(idle, Ok(false)),
            "an idle reconcile must not fabricate plugin work: {idle:?}"
        );
        assert!(
            pending_before_pump,
            "the grant alone must not consume the enable request"
        );
        assert!(
            detail_enabled,
            "the official plugin must be enabled by default"
        );
        assert!(running, "default enablement must leave the plugin running");
        assert!(
            grant_enabled,
            "the enable grant must persist in grants.json"
        );
        assert!(!request_exists, "a linked request must be consumed");
        assert!(
            !linked.is_empty(),
            "default enablement must link the ardia program; running={running}, problems={detail_problems:?}, link_state={link_state:?}"
        );
        assert!(
            relink.is_ok(),
            "the on-disk relink must succeed: {relink:?}"
        );
        assert!(
            !relink_request_exists,
            "the on-disk relink request must be consumed only after repair"
        );
        assert!(
            current_is_link,
            "the canonical current pointer must be a symlink"
        );
        assert!(
            program_executable,
            "the canonical current ardia program must exist and be executable"
        );
        assert!(
            external_relink.is_ok(),
            "the external-launcher relink must succeed: {external_relink:?}"
        );
        assert!(
            !external_request_exists,
            "the external-launcher request must be consumed only after repair: \
             external_relink={external_relink:?}, running={running}, link_state={link_state:?}"
        );
        assert!(
            external_restored,
            "a missing external launcher must be restored before request consumption"
        );
    }

    #[gpui::test]
    fn default_enable_request_does_not_reapply_a_failed_start(cx: &mut gpui::TestAppContext) {
        let (data_dir, coordinator) =
            test_coordinator_with_scratch("plugin-enable-start-failure", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let entry = write_staged_cli_plugin_with_main(
            &data_dir,
            "0.11.0",
            false,
            "throw new Error('fixture start failure');\n",
        );
        manager.set_official_catalog(vec![entry.clone()]);
        let mut places = ardia_app::plugins::programs::Places::new(
            data_dir.join("Programs"),
            data_dir.join("bin"),
        );
        places.confined = Some(data_dir.clone());
        places.shadowable = Vec::new();
        manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
        let request = data_dir.join(".zed-kask-cli-plugin-enable");
        std::fs::write(&request, format!("{}\n", entry.version))
            .expect("write default-enable request");
        let wakes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wakes_for_callback = wakes.clone();
        coordinator.set_waker(move || {
            wakes_for_callback.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });

        let first = reconcile_cli_plugin(&coordinator, &data_dir);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut start_failed = false;
        while std::time::Instant::now() < deadline {
            cx.run_until_parked();
            let detail = manager.official_detail("cli");
            if !manager.is_running("cli")
                && detail.is_some_and(|detail| !detail.problems.is_empty())
            {
                start_failed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(start_failed, "the fixture plugin must fail during startup");
        let settled_wakes = wakes.load(std::sync::atomic::Ordering::SeqCst);

        let second = reconcile_cli_plugin(&coordinator, &data_dir);
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while wakes.load(std::sync::atomic::Ordering::SeqCst) == settled_wakes
            && std::time::Instant::now() < deadline
        {
            cx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let after_second = wakes.load(std::sync::atomic::Ordering::SeqCst);
        let grants = ardia_app::plugins::v3::grants::GrantBook::load(&data_dir);
        let grant_enabled = grants.get("cli").is_some_and(|grant| grant.is_enabled());
        let request_exists = request.exists();
        let running = manager.is_running("cli");
        cleanup_coordinator(data_dir, &coordinator);

        assert!(
            first.is_ok(),
            "the initial activation must be accepted: {first:?}"
        );
        assert!(
            second.is_ok(),
            "observing a failed start must not fail: {second:?}"
        );
        assert_eq!(
            after_second, settled_wakes,
            "a failed start must not schedule another apply and wake"
        );
        assert!(
            grant_enabled,
            "the failed start must retain its persisted grant"
        );
        assert!(
            request_exists,
            "a failed start must retain the enable request"
        );
        assert!(!running, "the fixture plugin must remain stopped");
    }

    #[gpui::test]
    fn default_enable_request_waits_for_the_install_lock(cx: &mut gpui::TestAppContext) {
        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-enable-lock", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", false);
        manager.set_official_catalog(vec![entry.clone()]);
        let mut places = ardia_app::plugins::programs::Places::new(
            data_dir.join("Programs"),
            data_dir.join("bin"),
        );
        places.confined = Some(data_dir.clone());
        places.shadowable = Vec::new();
        manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
        let request = data_dir.join(".zed-kask-cli-plugin-enable");
        std::fs::write(&request, format!("{}\n", entry.version))
            .expect("write default-enable request");

        let held = try_lock_cli_plugin(&data_dir)
            .expect("open the fixture install lock")
            .expect("hold the fixture install lock");
        let contended = reconcile_cli_plugin(&coordinator, &data_dir);
        let request_during_contention = request.exists();
        let archive_during_contention = data_dir.join(".zed-kask-cli-plugin.tar.gz").exists();
        let grants = ardia_app::plugins::v3::grants::GrantBook::load(&data_dir);
        let grant_during_contention = grants.get("cli").is_some_and(|grant| grant.is_enabled());
        drop(held);

        let retry = reconcile_cli_plugin(&coordinator, &data_dir);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while request.exists() && std::time::Instant::now() < deadline {
            cx.run_until_parked();
            cx.update(|cx| {
                pump_coordinator(cx, &coordinator);
            });
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let linked = manager.linked_programs("cli");
        let running = manager.is_running("cli");
        let request_exists = request.exists();
        let grants = ardia_app::plugins::v3::grants::GrantBook::load(&data_dir);
        let grant_enabled = grants.get("cli").is_some_and(|grant| grant.is_enabled());
        cleanup_coordinator(data_dir, &coordinator);

        assert!(
            matches!(contended, Ok(true)),
            "lock contention must return pending without blocking: {contended:?}"
        );
        assert!(
            request_during_contention,
            "contention must retain the request"
        );
        assert!(
            archive_during_contention,
            "contention must retain the staged archive"
        );
        assert!(
            !grant_during_contention,
            "contention must not fabricate a grant"
        );
        assert!(
            retry.is_ok(),
            "the released lock must accept retry: {retry:?}"
        );
        assert!(running, "the plugin must run after the lock is released");
        assert!(!linked.is_empty(), "the program must link after retry");
        assert!(grant_enabled, "the grant must persist after retry");
        assert!(!request_exists, "the completed request must be consumed");
    }

    #[gpui::test]
    fn default_enable_request_relinks_after_a_refused_program_link(cx: &mut gpui::TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;

        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-enable-relink", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", false);
        manager.set_official_catalog(vec![entry.clone()]);
        let system = data_dir.join("system");
        std::fs::create_dir_all(&system).expect("create shadow directory");
        let shadow = system.join("ardia");
        std::fs::write(&shadow, "#!/bin/sh\nexit 0\n").expect("write conflicting launcher");
        let mut permissions = std::fs::metadata(&shadow)
            .expect("read conflicting launcher metadata")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&shadow, permissions)
            .expect("make conflicting launcher executable");
        let mut places = ardia_app::plugins::programs::Places::new(
            data_dir.join("Programs"),
            data_dir.join("bin"),
        );
        places.confined = Some(data_dir.clone());
        places.shadowable = vec![system];
        manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
        let request = data_dir.join(".zed-kask-cli-plugin-enable");
        std::fs::write(&request, format!("{}\n", entry.version))
            .expect("write default-enable request");

        reconcile_cli_plugin(&coordinator, &data_dir).expect("start canonical default enablement");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut refused_state = None;
        while std::time::Instant::now() < deadline {
            cx.run_until_parked();
            let state = manager.programs().state("cli");
            let refused = match &state {
                Some(ardia_app::plugins::v3::programs::LinkState::Failed(_)) => true,
                Some(ardia_app::plugins::v3::programs::LinkState::Linked { failed, .. }) => {
                    !failed.is_empty()
                }
                _ => false,
            };
            if manager.is_running("cli") && refused {
                refused_state = state;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            refused_state.is_some(),
            "the fixture must reach a real program-link refusal"
        );

        let refused = reconcile_cli_plugin(&coordinator, &data_dir);
        assert!(
            refused.is_err(),
            "a refused program link must remain visible, not pending forever: {refused:?}"
        );
        assert!(request.exists(), "a refused link must retain the request");

        let mut places = ardia_app::plugins::programs::Places::new(
            data_dir.join("Programs"),
            data_dir.join("bin"),
        );
        places.confined = Some(data_dir.clone());
        places.shadowable = Vec::new();
        manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
        reconcile_cli_plugin(&coordinator, &data_dir).expect("retry the canonical link");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while request.exists() && std::time::Instant::now() < deadline {
            cx.run_until_parked();
            cx.update(|cx| {
                pump_coordinator(cx, &coordinator);
            });
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let linked = manager.linked_programs("cli");
        let running = manager.is_running("cli");
        let request_exists = request.exists();
        let grants = ardia_app::plugins::v3::grants::GrantBook::load(&data_dir);
        let grant_enabled = grants.get("cli").is_some_and(|grant| grant.is_enabled());
        cleanup_coordinator(data_dir, &coordinator);

        assert!(running, "the plugin must remain running after relinking");
        assert!(!linked.is_empty(), "the canonical relink must link ardia");
        assert!(grant_enabled, "the enable grant must remain persisted");
        assert!(
            !request_exists,
            "a successfully relinked request must be consumed"
        );
    }

    #[gpui::test]
    fn default_enable_request_is_retained_when_no_verified_plugin_exists(
        cx: &mut gpui::TestAppContext,
    ) {
        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-enable-refused", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", false);
        manager.set_official_catalog(vec![entry.clone()]);
        std::fs::remove_file(data_dir.join(".zed-kask-cli-plugin.tar.gz"))
            .expect("remove the archive to force a missing verified copy");
        std::fs::write(
            data_dir.join(".zed-kask-cli-plugin-enable"),
            format!("{}\n", entry.version),
        )
        .expect("write default-enable request");

        let outcome = reconcile_cli_plugin(&coordinator, &data_dir);
        let request_exists = data_dir.join(".zed-kask-cli-plugin-enable").exists();
        let grants = ardia_app::plugins::v3::grants::GrantBook::load(&data_dir);
        let grant_enabled = grants.get("cli").is_some_and(|grant| grant.is_enabled());
        cleanup_coordinator(data_dir, &coordinator);

        assert!(
            outcome.is_err(),
            "a missing verified copy must fail visibly"
        );
        assert!(request_exists, "a refused request must remain for retry");
        assert!(
            !grant_enabled,
            "a refused request must not fabricate a grant"
        );
    }

    #[gpui::test]
    fn current_plugin_leaves_a_wrong_archive_untouched_without_reinstalling(
        cx: &mut gpui::TestAppContext,
    ) {
        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-current", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", false);
        manager.set_official_catalog(vec![entry]);
        reconcile_cli_plugin(&coordinator, &data_dir).expect("initial canonical install");

        let receipts_before = ardia_app::plugins::v3::official::read_receipts(&data_dir);
        let installed_manifest = manager.official_root().join("cli/plugin.json");
        let manifest_before = std::fs::read(&installed_manifest).expect("read installed manifest");
        write_staged_cli_plugin(&data_dir, "0.0.2", false);
        let archive = data_dir.join(".zed-kask-cli-plugin.tar.gz");
        let wrong_bytes = std::fs::read(&archive).expect("read wrong archive");
        reconcile_cli_plugin(&coordinator, &data_dir)
            .expect("a current copy must not be reinstalled");
        let remaining_bytes = std::fs::read(&archive).expect("read remaining archive");
        let receipts_after = ardia_app::plugins::v3::official::read_receipts(&data_dir);
        let manifest_after = std::fs::read(&installed_manifest).expect("reread installed manifest");
        let verified_after = manager.is_verified_official("cli");
        cleanup_coordinator(data_dir, &coordinator);

        assert_eq!(
            remaining_bytes, wrong_bytes,
            "the unconsumed stage must remain"
        );
        assert_eq!(
            receipts_after, receipts_before,
            "the receipt must not change"
        );
        assert_eq!(
            manifest_after, manifest_before,
            "the installed copy must not change"
        );
        assert!(verified_after, "the current copy must remain verified");
    }

    fn queue_download_quit(name: &str) -> (std::path::PathBuf, Arc<AppCoordinator>) {
        let (data_dir, coordinator) = test_coordinator(name);
        coordinator.start();
        coordinator.pump();
        drop(coordinator.take_effects());
        let download: ardia_state::downloads::Download =
            serde_json::from_value(serde_json::json!({
                "id": format!("{}1", ardia_app::webkit::downloads::ID_PREFIX),
                "url": "https://files.test/big.zip",
                "filename": "big.zip",
                "state": "downloading",
            }))
            .expect("download fixture");
        coordinator
            .store()
            .dispatch(Action::UpsertDownload {
                download: Box::new(download),
            })
            .expect("record active download");
        coordinator.request_quit();
        (data_dir, coordinator)
    }

    fn take_download_quit(coordinator: &AppCoordinator) -> (u32, u64) {
        coordinator
            .take_quit_downloads_effect()
            .expect("active downloads require a quit confirmation")
    }

    #[test]
    fn download_quit_accepts_the_canonical_confirm_choice() {
        let (data_dir, coordinator) = queue_download_quit("download-accept");
        let (count, attempt) = take_download_quit(&coordinator);
        assert_eq!(count, 1);

        answer_quit_downloads(&coordinator, attempt, Some(0));

        assert!(coordinator.is_shutting_down());
        assert!(
            coordinator
                .take_effects()
                .contains(&ardia_app::coordinator::ShellEffect::Quit)
        );
        cleanup_coordinator(data_dir, &coordinator);
    }

    #[test]
    fn download_quit_declines_cancellation_and_prompt_failure() {
        for (name, choice) in [("download-cancel", Some(1)), ("download-error", None)] {
            let (data_dir, coordinator) = queue_download_quit(name);
            let (count, attempt) = take_download_quit(&coordinator);
            assert_eq!(count, 1);

            answer_quit_downloads(&coordinator, attempt, choice);

            assert!(!coordinator.is_shutting_down());
            assert!(
                !coordinator
                    .take_effects()
                    .contains(&ardia_app::coordinator::ShellEffect::Quit)
            );
            coordinator.request_quit();
            let (count, next_attempt) = take_download_quit(&coordinator);
            assert_eq!(count, 1);
            assert_ne!(next_attempt, attempt, "a declined attempt must end");
            cleanup_coordinator(data_dir, &coordinator);
        }
    }

    fn open_coordinator_window(coordinator: &AppCoordinator, url: &str) -> ardia_state::WindowId {
        coordinator
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some(url.into()),
                frame: None,
            })
            .expect("open unrelated browser effect")
            .window
            .expect("opened window id")
    }

    #[gpui::test]
    fn download_quit_prompt_routes_choices_without_draining_other_effects(
        cx: &mut gpui::TestAppContext,
    ) {
        let window = cx.add_window(|_, _| gpui::Empty);
        window
            .update(cx, |_, window, _| window.activate_window())
            .expect("activate test window");
        cx.run_until_parked();
        for (name, button, expected_shutdown) in [
            ("download-prompt-accept", "Quit", true),
            ("download-prompt-cancel", "Cancel", false),
        ] {
            let (data_dir, coordinator) = queue_download_quit(name);
            let first = open_coordinator_window(&coordinator, "https://first.test");
            let second = open_coordinator_window(&coordinator, "https://second.test");

            cx.update(|cx| route_quit_downloads_effect(cx, &coordinator));

            assert!(cx.has_pending_prompt());
            let remaining = coordinator.take_effects();
            let opened: Vec<_> = remaining
                .iter()
                .filter_map(|effect| match effect {
                    ardia_app::coordinator::ShellEffect::OpenBrowserWindow { window, .. } => {
                        Some(window.clone())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(opened, [first, second]);
            assert!(!remaining.iter().any(|effect| matches!(
                effect,
                ardia_app::coordinator::ShellEffect::ConfirmQuitWithDownloads { .. }
            )));

            cx.simulate_prompt_answer(button);
            cx.run_until_parked();

            assert_eq!(coordinator.is_shutting_down(), expected_shutdown);
            assert_eq!(
                coordinator
                    .take_effects()
                    .contains(&ardia_app::coordinator::ShellEffect::Quit),
                expected_shutdown
            );
            cleanup_coordinator(data_dir, &coordinator);
        }
    }

    #[gpui::test]
    fn download_quit_without_a_window_declines_instead_of_bypassing_confirmation(
        cx: &mut gpui::TestAppContext,
    ) {
        let (data_dir, coordinator) = queue_download_quit("download-no-window");

        cx.update(|cx| route_quit_downloads_effect(cx, &coordinator));

        assert!(!cx.has_pending_prompt());
        assert!(!coordinator.is_shutting_down());
        assert!(
            !coordinator
                .take_effects()
                .contains(&ardia_app::coordinator::ShellEffect::Quit)
        );
        cleanup_coordinator(data_dir, &coordinator);
    }

    #[gpui::test]
    fn quit_effect_requests_gpui_quit_without_draining_other_effects(
        cx: &mut gpui::TestAppContext,
    ) {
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

        let initial_quit_requests = cx.quit_request_count();
        cx.update(|cx| {
            route_quit_effect(cx, &coordinator);
            route_quit_effect(cx, &coordinator);
        });
        assert_eq!(cx.quit_request_count(), initial_quit_requests + 1);
        let remaining = coordinator.take_effects();
        assert!(!remaining.contains(&ardia_app::coordinator::ShellEffect::Quit));
        assert!(!remaining.is_empty(), "unrelated effects were drained");
        cleanup_coordinator(data_dir, &coordinator);
    }

    #[test]
    fn engine_quit_callback_requests_the_owned_engine_to_quit() {
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let quit = engine_quit_callback(engine);

        quit();

        assert!(mock.calls().contains(&MockCall::Quit));
    }

    struct RemoveTestDir(std::path::PathBuf);

    impl Drop for RemoveTestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn cli_plugin_lock_is_private_and_refuses_links() {
        use std::os::unix::fs::PermissionsExt as _;

        let data_dir = std::env::temp_dir().join(format!(
            "zed-ardia-host-install-lock-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&data_dir);
        std::fs::create_dir_all(&data_dir).expect("create lock test profile");
        let _cleanup = RemoveTestDir(data_dir.clone());
        let lock = try_lock_cli_plugin(&data_dir)
            .expect("open the install lock")
            .expect("acquire the install lock");
        assert_eq!(
            lock.metadata()
                .expect("read install lock metadata")
                .permissions()
                .mode()
                & 0o077,
            0,
            "the install lock must not be accessible by group or others"
        );
        drop(lock);

        let target = data_dir.join("target");
        std::fs::write(&target, b"keep").expect("write link target");
        let path = data_dir.join(".ardia-cli-plugin.lock");
        std::fs::remove_file(&path).expect("remove the regular lock");
        std::os::unix::fs::symlink(&target, &path).expect("create a symlinked lock");
        assert!(
            try_lock_cli_plugin(&data_dir).is_err(),
            "a symlinked install lock must be refused"
        );
        assert_eq!(
            std::fs::read(&target).expect("read symlink target"),
            b"keep",
            "refusing a symlink must not modify its target"
        );

        std::fs::remove_file(&path).expect("remove the symlinked lock");
        std::fs::hard_link(&target, &path).expect("create a hard-linked lock");
        assert!(
            try_lock_cli_plugin(&data_dir).is_err(),
            "a hard-linked install lock must be refused"
        );
    }

    #[test]
    fn open_no_follow_descriptor_is_not_redirected_by_path_replacement() {
        use std::os::unix::fs::PermissionsExt as _;

        let root = std::env::temp_dir().join(format!(
            "zed-ardia-host-descriptor-replacement-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let original = root.join("original");
        let target = root.join("target");
        std::fs::create_dir_all(&original).expect("create original directory");
        std::fs::create_dir_all(&target).expect("create replacement target");
        let _cleanup = RemoveTestDir(root.clone());
        for dir in [&original, &target] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o775))
                .expect("set initial directory mode");
        }
        let file = open_no_follow(&original, OFlags::RDONLY | OFlags::DIRECTORY, 0)
            .expect("open original directory");
        let moved = root.join("moved");
        std::fs::rename(&original, &moved).expect("move original directory");
        std::os::unix::fs::symlink(&target, &original).expect("replace path with symlink");

        let mut permissions = file.metadata().expect("stat open directory").permissions();
        permissions.set_mode(0o755);
        file.set_permissions(permissions)
            .expect("chmod open directory");
        let opened_mode = file
            .metadata()
            .expect("restat open directory")
            .permissions()
            .mode()
            & 0o777;
        let moved_mode = std::fs::metadata(&moved)
            .expect("stat moved directory")
            .permissions()
            .mode()
            & 0o777;
        let target_mode = std::fs::metadata(&target)
            .expect("stat replacement target")
            .permissions()
            .mode()
            & 0o777;

        assert_eq!(opened_mode, 0o755);
        assert_eq!(moved_mode, 0o755, "the opened object must be hardened");
        assert_eq!(target_mode, 0o775, "the replacement target must not change");
    }

    #[test]
    fn cli_plugin_path_presence_preserves_metadata_errors() {
        let data_dir =
            std::env::temp_dir().join(format!("zed-ardia-host-path-error-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        std::fs::create_dir_all(&data_dir).expect("create path error test profile");
        let _cleanup = RemoveTestDir(data_dir.clone());
        let parent = data_dir.join("not-a-directory");
        std::fs::write(&parent, b"file").expect("write non-directory parent");

        assert!(
            cli_plugin_path_present(&parent.join("request")).is_err(),
            "metadata failures must not be collapsed into an idle no-work result"
        );
    }

    #[test]
    fn control_socket_directory_hardening_preserves_non_write_bits() {
        use std::os::unix::fs::PermissionsExt as _;

        let data_dir =
            std::env::temp_dir().join(format!("zed-ardia-host-permissions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        std::fs::create_dir_all(&data_dir).expect("create permission test profile");
        let _cleanup = RemoveTestDir(data_dir.clone());

        for (before, expected) in [(0o775, 0o755), (0o777, 0o755), (0o700, 0o700)] {
            std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(before))
                .expect("set initial permission bits");
            remove_group_other_write(&data_dir).expect("harden permission bits");
            assert_eq!(
                std::fs::metadata(&data_dir)
                    .expect("read hardened metadata")
                    .permissions()
                    .mode()
                    & 0o777,
                expected
            );
        }

        let link = data_dir.with_extension("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&data_dir, &link).expect("create profile symlink");
        assert!(
            remove_group_other_write(&link).is_err(),
            "a symlinked profile must not be chmodded through"
        );
        std::fs::remove_file(link).expect("remove profile symlink");
    }

    #[test]
    fn harden_directory_chain_hardens_owned_ancestors_and_refuses_symlinks() {
        use std::os::unix::fs::PermissionsExt as _;

        let root =
            std::env::temp_dir().join(format!("zed-ardia-host-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let child = root.join("parent/child");
        std::fs::create_dir_all(&child).expect("create nested dirs");
        let _cleanup = RemoveTestDir(root.clone());

        for dir in [&root, &root.join("parent"), &child] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o775))
                .expect("set group-writable mode");
        }
        harden_directory_chain(&child, Some(&root)).expect("harden directory chain");
        for dir in [&root, &root.join("parent"), &child] {
            assert_eq!(
                std::fs::metadata(dir)
                    .expect("stat dir")
                    .permissions()
                    .mode()
                    & 0o777,
                0o755,
                "{} must be hardened to 0755",
                dir.display()
            );
        }

        let lock = child.join(".lock");
        std::fs::write(&lock, "").expect("create lock");
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o664))
            .expect("set loose lock mode");
        harden_private_file_if_present(&lock).expect("harden private file");
        assert_eq!(
            std::fs::metadata(&lock)
                .expect("stat lock")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        let symlink_lock = child.join(".symlink-lock");
        std::os::unix::fs::symlink(&lock, &symlink_lock).expect("create symlink lock");
        assert!(
            harden_private_file_if_present(&symlink_lock).is_err(),
            "a symlinked private file must not be chmodded through"
        );
    }

    #[test]
    fn permission_hardening_refuses_symlinked_ancestors() {
        use std::os::unix::fs::PermissionsExt as _;

        let root = std::env::temp_dir().join(format!(
            "zed-ardia-host-symlinked-ancestor-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let actual = root.join("actual");
        let child = actual.join("child");
        std::fs::create_dir_all(&child).expect("create target directories");
        let _cleanup = RemoveTestDir(root.clone());
        for dir in [&root, &actual, &child] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o775))
                .expect("set target directory mode");
        }
        let lock = child.join(".lock");
        std::fs::write(&lock, b"keep").expect("create target lock");
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o664))
            .expect("set target lock mode");
        let link = root.join("link");
        std::os::unix::fs::symlink(&actual, &link).expect("create ancestor symlink");

        let linked_child = link.join("child");
        let dir_result = remove_group_other_write(&linked_child);
        let file_result = harden_private_file_if_present(&linked_child.join(".lock"));
        let dir_mode = std::fs::metadata(&child)
            .expect("stat target directory")
            .permissions()
            .mode()
            & 0o777;
        let file_mode = std::fs::metadata(&lock)
            .expect("stat target lock")
            .permissions()
            .mode()
            & 0o777;

        assert!(dir_result.is_err(), "a symlinked ancestor must be refused");
        assert!(file_result.is_err(), "a symlinked ancestor must be refused");
        assert_eq!(dir_mode, 0o775, "the target directory mode must not change");
        assert_eq!(file_mode, 0o664, "the target lock mode must not change");
    }

    #[gpui::test]
    fn default_enable_request_retains_request_when_hardening_fails(cx: &mut gpui::TestAppContext) {
        let (data_dir, coordinator) =
            test_coordinator_with_scratch("plugin-enable-hardening-failure", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", false);
        manager.set_official_catalog(vec![entry.clone()]);
        let bin_dir = data_dir.join("bin");
        let store_cli = data_dir.join("ProgramsV3/cli");
        std::fs::create_dir_all(&bin_dir).expect("create bin directory");
        std::fs::create_dir_all(&store_cli).expect("create program store");
        let target = data_dir.join("lock-target");
        std::fs::write(&target, b"keep").expect("create lock target");
        std::os::unix::fs::symlink(&target, store_cli.join(".lock"))
            .expect("create symlinked program lock");
        let mut places =
            ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), bin_dir);
        places.confined = Some(data_dir.clone());
        places.shadowable = Vec::new();
        manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
        let request = data_dir.join(".zed-kask-cli-plugin-enable");
        std::fs::write(&request, format!("{}\n", entry.version))
            .expect("write default-enable request");

        let outcome = reconcile_cli_plugin(&coordinator, &data_dir);
        if outcome.is_ok() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while request.exists() && std::time::Instant::now() < deadline {
                cx.run_until_parked();
                cx.update(|cx| {
                    pump_coordinator(cx, &coordinator);
                });
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let request_exists = request.exists();
        let target_bytes = std::fs::read(&target).expect("read lock target");
        cleanup_coordinator(data_dir, &coordinator);

        assert!(outcome.is_err(), "hardening failure must reach the caller");
        assert!(request_exists, "hardening failure must retain the request");
        assert_eq!(target_bytes, b"keep", "the symlink target must not change");
    }

    #[gpui::test]
    fn default_enable_request_hardens_group_writable_bin_and_store_paths(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::os::unix::fs::PermissionsExt as _;

        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-enable-bin-mode", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", false);
        manager.set_official_catalog(vec![entry.clone()]);
        let bin_dir = data_dir.join("local/bin");
        let store_cli = data_dir.join("ProgramsV3/cli");
        std::fs::create_dir_all(&bin_dir).expect("create bin_dir");
        std::fs::create_dir_all(&store_cli).expect("create ProgramsV3/cli");
        let lock = store_cli.join(".lock");
        std::fs::write(&lock, "").expect("create loose lock file");
        for dir in [
            data_dir.as_path(),
            data_dir.join("local").as_path(),
            bin_dir.as_path(),
            data_dir.join("ProgramsV3").as_path(),
            store_cli.as_path(),
        ] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o775))
                .expect("simulate Ubuntu umask 0002 permissions");
        }
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o664))
            .expect("simulate loose lock permissions");

        let mut places =
            ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), bin_dir.clone());
        places.confined = Some(data_dir.clone());
        places.shadowable = Vec::new();
        manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
        let request = data_dir.join(".zed-kask-cli-plugin-enable");
        std::fs::write(&request, format!("{}\n", entry.version))
            .expect("write default-enable request");

        reconcile_cli_plugin(&coordinator, &data_dir).expect("start canonical default enablement");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while request.exists() && std::time::Instant::now() < deadline {
            cx.run_until_parked();
            cx.update(|cx| {
                pump_coordinator(cx, &coordinator);
            });
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let linked = manager.linked_programs("cli");
        let request_exists = request.exists();
        let bin_mode = std::fs::metadata(&bin_dir)
            .expect("stat bin_dir")
            .permissions()
            .mode()
            & 0o777;
        let lock_mode = std::fs::metadata(&lock)
            .expect("stat lock")
            .permissions()
            .mode()
            & 0o777;
        cleanup_coordinator(data_dir, &coordinator);

        assert_eq!(bin_mode, 0o755, "bin_dir must be hardened to 0755");
        assert_eq!(lock_mode, 0o600, "ProgramsV3/cli/.lock must be 0600");
        assert!(
            !linked.is_empty(),
            "hardening group-writable paths must allow canonical ardia linking"
        );
        assert!(
            !request_exists,
            "the default-enable request must be consumed once linked"
        );
    }

    #[gpui::test]
    fn pump_coordinator_backs_off_and_deduplicates_refused_program_links(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::os::unix::fs::PermissionsExt as _;

        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-enable-backoff", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", false);
        manager.set_official_catalog(vec![entry.clone()]);
        let system = data_dir.join("system");
        std::fs::create_dir_all(&system).expect("create shadow directory");
        let shadow = system.join("ardia");
        std::fs::write(&shadow, "#!/bin/sh\nexit 0\n").expect("write conflicting launcher");
        let mut permissions = std::fs::metadata(&shadow)
            .expect("read conflicting launcher metadata")
            .permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&shadow, permissions).expect("make launcher executable");
        let mut places = ardia_app::plugins::programs::Places::new(
            data_dir.join("Programs"),
            data_dir.join("bin"),
        );
        places.confined = Some(data_dir.clone());
        places.shadowable = vec![system];
        manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
        let request = data_dir.join(".zed-kask-cli-plugin-enable");
        std::fs::write(&request, format!("{}\n", entry.version))
            .expect("write default-enable request");

        reconcile_cli_plugin(&coordinator, &data_dir).expect("start canonical default enablement");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut refused = false;
        while std::time::Instant::now() < deadline {
            cx.run_until_parked();
            if manager.is_running("cli")
                && matches!(
                    manager.programs().state("cli"),
                    Some(ardia_app::plugins::v3::programs::LinkState::Failed(_))
                        | Some(ardia_app::plugins::v3::programs::LinkState::Linked { .. })
                )
                && manager.linked_programs("cli").is_empty()
            {
                refused = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(refused, "fixture must reach a real program-link refusal");

        let t0 = std::time::Instant::now();
        let mut state = CliPluginPumpState::default();
        let pending_first =
            cx.update(|cx| pump_coordinator_with_state(cx, &coordinator, &mut state, t0));
        assert!(
            !pending_first,
            "a refused link must not keep the 1s fast-retry timer spinning"
        );
        assert!(state.last_error.is_some());
        assert_eq!(state.retry_delay, CLI_RECONCILE_INITIAL_BACKOFF);
        assert!(
            !state.should_attempt(t0 + std::time::Duration::from_millis(100)),
            "wakes within the cooldown window must not re-run relink"
        );

        // Repeated wakes inside cooldown must not change retry_delay or re-attempt.
        for ms in [50, 150, 500, 1000] {
            let pending = cx.update(|cx| {
                pump_coordinator_with_state(
                    cx,
                    &coordinator,
                    &mut state,
                    t0 + std::time::Duration::from_millis(ms),
                )
            });
            assert!(!pending);
            assert_eq!(state.retry_delay, CLI_RECONCILE_INITIAL_BACKOFF);
        }

        // Retrying after cooldown with the same refusal doubles backoff and deduplicates logging.
        let t1 = t0 + CLI_RECONCILE_INITIAL_BACKOFF;
        let previous_error = state.last_error.clone().expect("recorded error");
        assert!(
            !state.record_error(previous_error, t1),
            "an unchanged refusal must not be re-logged"
        );
        assert_eq!(state.retry_delay, CLI_RECONCILE_INITIAL_BACKOFF * 2);

        // Once the refusal cause is resolved and the cooldown elapses, the pump consumes the request.
        let mut places = ardia_app::plugins::programs::Places::new(
            data_dir.join("Programs"),
            data_dir.join("bin"),
        );
        places.confined = Some(data_dir.clone());
        places.shadowable = Vec::new();
        manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));

        let t2 = t1 + state.retry_delay;
        let pending_recovered =
            cx.update(|cx| pump_coordinator_with_state(cx, &coordinator, &mut state, t2));
        let linked = manager.linked_programs("cli");
        let request_exists = request.exists();
        cleanup_coordinator(data_dir, &coordinator);

        assert!(!pending_recovered);
        assert!(
            state.last_error.is_none(),
            "recovery must clear error state"
        );
        assert!(
            state.next_retry_at.is_none(),
            "recovery must clear retry backoff"
        );
        assert!(!linked.is_empty(), "recovery must link the ardia program");
        assert!(!request_exists, "recovery must consume the enable request");
    }

    #[gpui::test]
    fn pump_coordinator_does_not_reverify_an_untouched_current_archive_on_repeated_wakes(
        cx: &mut gpui::TestAppContext,
    ) {
        let (data_dir, coordinator) = test_coordinator_with_scratch("plugin-untouched-cache", true);
        cx.update(|cx| prepare_coordinator(cx, &coordinator, data_dir.clone()));
        let manager = coordinator
            .plugins_v3()
            .expect("custom-host startup must initialize the plugin manager");
        let entry = write_staged_cli_plugin(&data_dir, "0.11.0", false);
        manager.set_official_catalog(vec![entry]);
        reconcile_cli_plugin(&coordinator, &data_dir).expect("initial canonical install");

        // Stage a different archive while the installed plugin is already current.
        write_staged_cli_plugin(&data_dir, "0.0.2", false);
        let archive = data_dir.join(".zed-kask-cli-plugin.tar.gz");
        let t0 = std::time::Instant::now();
        let mut state = CliPluginPumpState::default();

        CLI_CURRENT_CHECKS.with(|checks| checks.set(0));
        let pending = cx.update(|cx| pump_coordinator_with_state(cx, &coordinator, &mut state, t0));
        assert!(!pending);
        assert_eq!(
            CLI_CURRENT_CHECKS.with(|checks| checks.get()),
            1,
            "the first observation of a staged archive must verify currentness once"
        );
        assert!(
            state.ignored_archive.is_some(),
            "the untouched archive must be cached in pump state"
        );
        assert_eq!(state.retry_after(t0), None);

        // Repeated wakes must not re-run cli_plugin_current / tree_pinned.
        CLI_CURRENT_CHECKS.with(|checks| checks.set(0));
        for ms in [50, 250, 500, 1000, 5000] {
            let pending = cx.update(|cx| {
                pump_coordinator_with_state(
                    cx,
                    &coordinator,
                    &mut state,
                    t0 + std::time::Duration::from_millis(ms),
                )
            });
            assert!(!pending);
        }
        assert_eq!(
            CLI_CURRENT_CHECKS.with(|checks| checks.get()),
            0,
            "repeated wakes with an unchanged untouched archive must not re-hash the plugin tree"
        );
        assert!(
            archive.exists(),
            "the untouched archive must remain on disk"
        );

        // Replacing the staged archive invalidates the cache and triggers one re-check.
        std::fs::remove_file(&archive).expect("remove first untouched archive");
        write_staged_cli_plugin(&data_dir, "0.0.3", false);
        let t1 = t0 + std::time::Duration::from_secs(6);
        let pending = cx.update(|cx| pump_coordinator_with_state(cx, &coordinator, &mut state, t1));
        assert!(!pending);
        assert_eq!(
            CLI_CURRENT_CHECKS.with(|checks| checks.get()),
            1,
            "replacing the staged archive must re-verify once"
        );
        let pending = cx.update(|cx| {
            pump_coordinator_with_state(
                cx,
                &coordinator,
                &mut state,
                t1 + std::time::Duration::from_millis(250),
            )
        });
        assert!(!pending);
        assert_eq!(
            CLI_CURRENT_CHECKS.with(|checks| checks.get()),
            1,
            "subsequent wakes for the replacement archive must stay cached"
        );

        // A catalog update invalidates the cache so the new matching archive is installed.
        let newer = write_staged_cli_plugin(&data_dir, "0.12.0", false);
        manager.set_official_catalog(vec![newer]);
        let t2 = t1 + std::time::Duration::from_secs(1);
        let pending = cx.update(|cx| pump_coordinator_with_state(cx, &coordinator, &mut state, t2));
        assert!(!pending);
        assert!(
            !archive.exists(),
            "a catalog upgrade must invalidate the ignored-archive cache and consume the archive"
        );
        assert!(
            state.ignored_archive.is_none(),
            "consuming the archive must clear ignored_archive"
        );

        // Error backoff must also skip cli_plugin_current during cooldown wakes.
        let target = data_dir.join("symlink-target");
        std::fs::write(&target, b"not-an-archive").expect("write symlink target");
        std::os::unix::fs::symlink(&target, &archive).expect("stage symlinked archive");
        CLI_CURRENT_CHECKS.with(|checks| checks.set(0));
        let t3 = t2 + std::time::Duration::from_secs(1);
        let pending = cx.update(|cx| pump_coordinator_with_state(cx, &coordinator, &mut state, t3));
        assert!(!pending);
        assert!(state.last_error.is_some());
        for ms in [50, 250, 500, 1000] {
            let pending = cx.update(|cx| {
                pump_coordinator_with_state(
                    cx,
                    &coordinator,
                    &mut state,
                    t3 + std::time::Duration::from_millis(ms),
                )
            });
            assert!(!pending);
        }
        assert_eq!(
            CLI_CURRENT_CHECKS.with(|checks| checks.get()),
            0,
            "backoff wakes for a refused archive must not hash the plugin tree"
        );

        cleanup_coordinator(data_dir, &coordinator);
    }

    #[gpui::test]
    async fn pump_wait_retry_progresses_with_continuously_ready_wakes(
        cx: &mut gpui::TestAppContext,
    ) {
        let executor = cx.background_executor.clone();
        let mut wakes = futures::stream::repeat(());
        let started = executor.now();
        let delay = std::time::Duration::from_millis(10);
        let mut wake_count = 0;
        let outcome = loop {
            let remaining = delay.saturating_sub(executor.now().duration_since(started));
            match wait_for_pump(&mut wakes, Some(remaining), |delay| executor.timer(delay)).await {
                PumpWait::Wake => {
                    wake_count += 1;
                    cx.executor()
                        .advance_clock(std::time::Duration::from_millis(1));
                    assert!(wake_count < 1_000, "retry timer was starved by wakes");
                }
                PumpWait::Retry => break PumpWait::Retry,
                PumpWait::Closed => panic!("infinite wake stream closed"),
            }
        };
        assert_eq!(outcome, PumpWait::Retry);
        assert!(wake_count > 0, "fixture must exercise ready wakes");
        assert!(executor.now().duration_since(started) >= delay);
    }

    #[test]
    fn cli_pump_state_owns_pending_and_backoff_retry_schedule() {
        let t0 = std::time::Instant::now();
        let mut state = CliPluginPumpState::default();
        state.record_error("refused".to_owned(), t0);
        assert!(!state.should_attempt(t0));
        assert_eq!(state.retry_after(t0), Some(CLI_RECONCILE_INITIAL_BACKOFF));

        state.record_pending(t0);
        assert_eq!(
            state.retry_after(t0),
            Some(std::time::Duration::from_secs(1))
        );
        state.record_success();
        assert_eq!(state.retry_after(t0), None);
    }
}
