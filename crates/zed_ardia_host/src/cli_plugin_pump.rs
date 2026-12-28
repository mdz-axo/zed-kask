//! CLI plugin reconciliation, archive fingerprinting, and backoff pump state
//! for the Linux Ardia host (`zed_ardia_host`).

use std::sync::Arc;

use ardia_app::coordinator::AppCoordinator;
use rustix::fs::OFlags;

use super::{cli_plugin_enable_requested, current_uid, harden_cli_program_paths};

#[cfg(target_os = "linux")]
pub(super) fn open_no_follow(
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
pub(super) fn try_lock_cli_plugin(
    data_dir: &std::path::Path,
) -> Result<Option<std::fs::File>, String> {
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
    pub(super) static CLI_CURRENT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FileFingerprint {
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
    pub(super) fn from_metadata(metadata: &std::fs::Metadata) -> Self {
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
pub(super) struct IgnoredArchiveKey {
    archive: FileFingerprint,
    receipts: FileFingerprint,
    plugin_dir: FileFingerprint,
    catalog_sha256: String,
}

#[cfg(target_os = "linux")]
pub(super) enum CliReconcileOutcome {
    Done,
    Pending,
    UntouchedCurrentArchive(IgnoredArchiveKey),
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn reconcile_cli_plugin(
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
pub(super) fn cli_plugin_path_fingerprint(
    path: &std::path::Path,
) -> Result<Option<FileFingerprint>, String> {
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
pub(super) fn cli_plugin_path_present(path: &std::path::Path) -> Result<bool, String> {
    cli_plugin_path_fingerprint(path).map(|fingerprint| fingerprint.is_some())
}

#[cfg(target_os = "linux")]
pub(super) fn ignored_archive_key(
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
pub(super) fn record_cli_control_approvals(data_dir: &std::path::Path) -> Result<(), String> {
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
pub(super) const CLI_RECONCILE_INITIAL_BACKOFF: std::time::Duration =
    std::time::Duration::from_secs(5);
#[cfg(target_os = "linux")]
pub(super) const CLI_RECONCILE_MAX_BACKOFF: std::time::Duration =
    std::time::Duration::from_secs(300);

#[cfg(target_os = "linux")]
#[derive(Default)]
pub(super) struct CliPluginPumpState {
    pub(super) last_error: Option<String>,
    pub(super) next_retry_at: Option<std::time::Instant>,
    pub(super) retry_delay: std::time::Duration,
    pub(super) ignored_archive: Option<IgnoredArchiveKey>,
}

#[cfg(target_os = "linux")]
impl CliPluginPumpState {
    pub(super) fn should_attempt(&self, now: std::time::Instant) -> bool {
        self.next_retry_at.is_none_or(|next| now >= next)
    }

    pub(super) fn retry_after(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        self.next_retry_at
            .map(|next| next.saturating_duration_since(now))
    }

    pub(super) fn clear_ignored_archive(&mut self) {
        self.ignored_archive = None;
    }

    pub(super) fn clear_retry(&mut self) {
        self.last_error = None;
        self.next_retry_at = None;
        self.retry_delay = std::time::Duration::ZERO;
    }

    pub(super) fn record_pending(&mut self, now: std::time::Instant) {
        self.last_error = None;
        self.next_retry_at = Some(now + std::time::Duration::from_secs(1));
        self.retry_delay = std::time::Duration::ZERO;
        self.ignored_archive = None;
    }

    pub(super) fn record_success(&mut self) {
        self.clear_retry();
        self.ignored_archive = None;
    }

    pub(super) fn record_ignored_archive(&mut self, key: IgnoredArchiveKey) {
        self.clear_retry();
        self.ignored_archive = Some(key);
    }

    /// Returns `true` when this exact staged archive was already observed while
    /// the installed CLI plugin was verified current, avoiding repeated
    /// foreground directory hashing (`official::tree_pinned`) on every wake.
    pub(super) fn is_ignored_archive(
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
    pub(super) fn record_error(&mut self, problem: String, now: std::time::Instant) -> bool {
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
pub(super) enum PumpWait {
    Wake,
    Retry,
    Closed,
}

#[cfg(target_os = "linux")]
pub(super) async fn wait_for_pump<S, F, T>(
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
pub(super) fn reconcile_cli_plugin_into_state(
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
