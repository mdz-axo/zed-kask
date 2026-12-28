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
        catalog
            .iter()
            .any(|plugin| { plugin.name == "cli" && plugin.version.as_deref() == Some("0.11.0") }),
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
        let source =
            std::env::var_os("ARDIA_TEST_CLI_PLUGIN_ARCHIVE").expect("real plugin archive path");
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
fn fingerprint_errors_are_not_collapsed_into_reconciliation_success(cx: &mut gpui::TestAppContext) {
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
    let mut places =
        ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), data_dir.join("bin"));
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
    let current_is_link =
        std::fs::symlink_metadata(&current).is_ok_and(|metadata| metadata.file_type().is_symlink());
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
    let mut places =
        ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), data_dir.join("bin"));
    places.confined = Some(data_dir.clone());
    places.shadowable = Vec::new();
    manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
    let request = data_dir.join(".zed-kask-cli-plugin-enable");
    std::fs::write(&request, format!("{}\n", entry.version)).expect("write default-enable request");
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
        if !manager.is_running("cli") && detail.is_some_and(|detail| !detail.problems.is_empty()) {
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
    let mut places =
        ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), data_dir.join("bin"));
    places.confined = Some(data_dir.clone());
    places.shadowable = Vec::new();
    manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
    let request = data_dir.join(".zed-kask-cli-plugin-enable");
    std::fs::write(&request, format!("{}\n", entry.version)).expect("write default-enable request");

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
    std::fs::set_permissions(&shadow, permissions).expect("make conflicting launcher executable");
    let mut places =
        ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), data_dir.join("bin"));
    places.confined = Some(data_dir.clone());
    places.shadowable = vec![system];
    manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
    let request = data_dir.join(".zed-kask-cli-plugin-enable");
    std::fs::write(&request, format!("{}\n", entry.version)).expect("write default-enable request");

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

    let mut places =
        ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), data_dir.join("bin"));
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
    reconcile_cli_plugin(&coordinator, &data_dir).expect("a current copy must not be reinstalled");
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
    let download: ardia_state::downloads::Download = serde_json::from_value(serde_json::json!({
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
fn quit_effect_requests_gpui_quit_without_draining_other_effects(cx: &mut gpui::TestAppContext) {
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

    let root = std::env::temp_dir().join(format!("zed-ardia-host-chain-{}", std::process::id()));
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
    let mut places = ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), bin_dir);
    places.confined = Some(data_dir.clone());
    places.shadowable = Vec::new();
    manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
    let request = data_dir.join(".zed-kask-cli-plugin-enable");
    std::fs::write(&request, format!("{}\n", entry.version)).expect("write default-enable request");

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
    std::fs::write(&request, format!("{}\n", entry.version)).expect("write default-enable request");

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
    let mut places =
        ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), data_dir.join("bin"));
    places.confined = Some(data_dir.clone());
    places.shadowable = vec![system];
    manager.set_program_places(Ok(ardia_app::plugins::v3::programs::v3_places(places)));
    let request = data_dir.join(".zed-kask-cli-plugin-enable");
    std::fs::write(&request, format!("{}\n", entry.version)).expect("write default-enable request");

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
    let mut places =
        ardia_app::plugins::programs::Places::new(data_dir.join("Programs"), data_dir.join("bin"));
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
async fn pump_wait_retry_progresses_with_continuously_ready_wakes(cx: &mut gpui::TestAppContext) {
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
